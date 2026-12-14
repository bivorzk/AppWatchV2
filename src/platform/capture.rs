use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::mpsc::{self, Receiver, RecvTimeoutError, TrySendError},
    thread,
    time::{Duration, Instant},
};

use etherparse::{InternetSlice, SlicedPacket, TransportSlice};
use windivert::prelude::{WinDivert, WinDivertError, WinDivertFlags, WinDivertOpenError};

use crate::{
    common::clock::SystemClock,
    common::config::CONNECTION_INACTIVITY,
    common::error::{Error, Result},
    traffic::network::{Direction, FlowKey, Packet, Protocol},
    common::ports::{Clock, PacketSource},
};

const CAPTURE_FILTER: &str = "(tcp or udp)";
const CAPTURE_PRIORITY: i16 = 0;
const MAX_PACKET_SIZE: usize = u16::MAX as usize;
/// QUIC long headers set both the header-form and the fixed bit.
const QUIC_LONG_HEADER_MASK: u8 = 0b1100_0000;
const MAX_QUIC_FLOWS: usize = 4096;
/// Packets buffered between the capture thread and the traffic worker.
const QUEUE_CAPACITY: usize = 65_536;

/// Sniffs TCP and UDP packets with WinDivert. Requires administrator rights.
pub struct WinDivertCapture {
    receiver: Receiver<Packet>,
}

impl WinDivertCapture {
    pub fn start() -> Result<Self> {
        let handle = WinDivert::network(
            CAPTURE_FILTER,
            CAPTURE_PRIORITY,
            WinDivertFlags::new().set_sniff(),
        )
        .map_err(|error| Error::Capture(describe_open_error(error)))?;

        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        thread::spawn(move || {
            let mut buffer = vec![0_u8; MAX_PACKET_SIZE];
            let mut quic_flows = QuicFlows::default();
            loop {
                let packet = match handle.recv(Some(&mut buffer)) {
                    Ok(packet) => packet,
                    Err(error) => {
                        eprintln!("WinDivert capture stopped: {error}");
                        break;
                    }
                };
                let outbound = packet.address.outbound();
                if let Some(mut packet) = parse_packet(packet.data.as_ref(), outbound) {
                    quic_flows.classify(&mut packet);
                    // A full queue means the worker is behind: drop the packet instead of growing memory.
                    if let Err(TrySendError::Disconnected(_)) = sender.try_send(packet) {
                        break;
                    }
                }
            }
        });
        Ok(Self { receiver })
    }
}

impl PacketSource for WinDivertCapture {
    fn recv_timeout(&self, timeout: Duration) -> std::result::Result<Packet, RecvTimeoutError> {
        self.receiver.recv_timeout(timeout)
    }
}

fn describe_open_error(error: WinDivertError) -> String {
    match error {
        // Left over from an older build or install; we do not delete it because the name is shared.
        WinDivertError::Open(WinDivertOpenError::MissingSYS) => format!(
            "{error}. A stale WinDivert service is registered; if it is not used by another program,              remove it with `sc delete WinDivert` in an administrator prompt."
        ),
        other => other.to_string(),
    }
}

fn parse_packet(data: &[u8], outbound: bool) -> Option<Packet> {
    let packet = SlicedPacket::from_ip(data).ok()?;
    let (source_ip, destination_ip) = match packet.ip? {
        InternetSlice::Ipv4(header, _) => (
            IpAddr::V4(Ipv4Addr::from(header.source())),
            IpAddr::V4(Ipv4Addr::from(header.destination())),
        ),
        InternetSlice::Ipv6(header, _) => (
            IpAddr::V6(Ipv6Addr::from(header.source())),
            IpAddr::V6(Ipv6Addr::from(header.destination())),
        ),
    };
    let (source_port, destination_port, protocol) = match packet.transport? {
        TransportSlice::Tcp(header) => (
            header.source_port(),
            header.destination_port(),
            Protocol::Tcp,
        ),
        TransportSlice::Udp(header) => (
            header.source_port(),
            header.destination_port(),
            classify_udp(
                packet.payload,
                header.source_port(),
                header.destination_port(),
            ),
        ),
        _ => return None,
    };

    let (source, destination) = (
        SocketAddr::new(source_ip, source_port),
        SocketAddr::new(destination_ip, destination_port),
    );
    let (direction, local, remote) = if outbound {
        (Direction::Outbound, source, destination)
    } else {
        (Direction::Inbound, destination, source)
    };
    Some(Packet {
        at: SystemClock.now(),
        flow: FlowKey {
            protocol,
            local,
            remote,
        },
        direction,
        size: data.len() as i64,
    })
}

fn classify_udp(payload: &[u8], source_port: u16, destination_port: u16) -> Protocol {
    // This is a conservative hint, not proof: short headers are encrypted and
    // arbitrary UDP payloads can resemble a long header.
    let supported_version = payload
        .get(1..5)
        .is_some_and(|version| version == [0, 0, 0, 1] || version == [0x6b, 0x33, 0x43, 0xcf]);
    let plausible_id = payload.get(5).is_some_and(|destination_len| {
        let source_length_offset = 6 + usize::from(*destination_len);
        *destination_len <= 20
            && payload.get(source_length_offset).is_some_and(|source_len| {
                *source_len <= 20
                    && payload.len() >= source_length_offset + 1 + usize::from(*source_len)
            })
    });
    if ([443, 853, 8443].contains(&source_port) || [443, 853, 8443].contains(&destination_port))
        && payload
            .first()
            .is_some_and(|first| first & QUIC_LONG_HEADER_MASK == QUIC_LONG_HEADER_MASK)
        && supported_version
        && plausible_id
    {
        Protocol::Quic
    } else {
        Protocol::Udp
    }
}

/// Keep observed QUIC tuples together without retaining an unbounded history.
/// A flow first observed after its handshake remains UDP until a recognised long header appears.
#[derive(Default)]
struct QuicFlows {
    seen: HashMap<FlowKey, Instant>,
}

impl QuicFlows {
    fn classify(&mut self, packet: &mut Packet) {
        self.classify_at(packet, Instant::now());
    }

    fn classify_at(&mut self, packet: &mut Packet, now: Instant) {
        if packet.flow.protocol == Protocol::Tcp {
            return;
        }
        let mut key = packet.flow;
        key.protocol = Protocol::Udp;
        let timeout = Duration::from_secs(CONNECTION_INACTIVITY as u64);
        let known = self
            .seen
            .get(&key)
            .is_some_and(|last| now.saturating_duration_since(*last) < timeout);
        if packet.flow.protocol == Protocol::Quic || known {
            packet.flow.protocol = Protocol::Quic;
            if !known && self.seen.len() >= MAX_QUIC_FLOWS {
                self.seen
                    .retain(|_, last| now.saturating_duration_since(*last) < timeout);
                if self.seen.len() >= MAX_QUIC_FLOWS {
                    if let Some(oldest) = self
                        .seen
                        .iter()
                        .min_by_key(|(_, last)| *last)
                        .map(|(key, _)| *key)
                    {
                        self.seen.remove(&oldest);
                    }
                }
            }
            self.seen.insert(key, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use etherparse::PacketBuilder;

    use super::*;

    /// `size` and `write` exist per header type rather than on a shared trait, hence a macro.
    macro_rules! build {
        ($builder:expr, $payload:expr) => {{
            let (builder, payload): (_, &[u8]) = ($builder, $payload);
            let mut bytes = Vec::with_capacity(builder.size(payload.len()));
            builder.write(&mut bytes, payload).unwrap();
            bytes
        }};
    }

    #[test]
    fn outbound_tcp_packet_has_local_source_and_remote_destination() {
        let bytes = build!(
            PacketBuilder::ipv4([192, 168, 1, 10], [1, 1, 1, 1], 64).tcp(50_000, 443, 1, 1),
            b"hello"
        );
        let packet = parse_packet(&bytes, true).unwrap();
        assert_eq!(packet.flow.protocol, Protocol::Tcp);
        assert_eq!(packet.direction, Direction::Outbound);
        assert_eq!(packet.flow.local, "192.168.1.10:50000".parse().unwrap());
        assert_eq!(packet.flow.remote, "1.1.1.1:443".parse().unwrap());
        assert_eq!(packet.size, bytes.len() as i64);
    }

    #[test]
    fn inbound_packet_swaps_local_and_remote() {
        let bytes = build!(
            PacketBuilder::ipv4([1, 1, 1, 1], [192, 168, 1, 10], 64).tcp(443, 50_000, 1, 1),
            b""
        );
        let packet = parse_packet(&bytes, false).unwrap();
        assert_eq!(packet.flow.local, "192.168.1.10:50000".parse().unwrap());
        assert_eq!(packet.direction, Direction::Inbound);
    }

    #[test]
    fn tells_quic_long_headers_from_plain_udp() {
        let quic = build!(
            PacketBuilder::ipv4([192, 168, 1, 10], [1, 1, 1, 1], 64).udp(50_000, 443),
            &[0xc0, 0, 0, 0, 1, 0, 0]
        );
        assert_eq!(
            parse_packet(&quic, true).unwrap().flow.protocol,
            Protocol::Quic
        );
        assert_eq!(classify_udp(&[0x80], 50000, 443), Protocol::Udp);
        assert_eq!(
            classify_udp(&[0xc0, 0, 0, 0, 1, 0, 0], 50000, 53),
            Protocol::Udp
        );
        assert_eq!(classify_udp(&[0xc0], 50000, 443), Protocol::Udp);
        assert_eq!(
            classify_udp(&[0xc0, 0, 0, 0, 1, 0, 0], 50000, 853),
            Protocol::Quic
        );
        assert_eq!(
            classify_udp(&[0xc0, 0, 0, 0, 1, 0, 0], 50000, 8443),
            Protocol::Quic
        );
    }

    #[test]
    fn quic_short_headers_follow_the_known_tuple_until_it_expires() {
        let long = build!(
            PacketBuilder::ipv4([192, 168, 1, 10], [1, 1, 1, 1], 64).udp(50_000, 443),
            &[0xc0, 0, 0, 0, 1, 0, 0]
        );
        let short = build!(
            PacketBuilder::ipv4([1, 1, 1, 1], [192, 168, 1, 10], 64).udp(443, 50_000),
            &[0x40, 0]
        );
        let mut flows = QuicFlows::default();
        let at = Instant::now();
        let mut first = parse_packet(&long, true).unwrap();
        first.at = 100;
        flows.classify_at(&mut first, at);
        let mut next = parse_packet(&short, false).unwrap();
        next.at = 99; // A wall-clock correction must not reset classification.
        flows.classify_at(&mut next, at + Duration::from_secs(1));
        assert_eq!(first.flow, next.flow);
        let mut expired = parse_packet(&short, false).unwrap();
        expired.at = 131;
        flows.classify_at(&mut expired, at + Duration::from_secs(31));
        assert_eq!(expired.flow.protocol, Protocol::Udp);
    }
}
