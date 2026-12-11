use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::windows::process::CommandExt,
    process::Command,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::Duration,
};

use etherparse::{InternetSlice, SlicedPacket, TransportSlice};
use windivert::prelude::{WinDivert, WinDivertError, WinDivertFlags, WinDivertOpenError};

use crate::{
    clock::SystemClock,
    error::{Error, Result},
    network::{Direction, FlowKey, Packet, Protocol},
    ports::{Clock, PacketSource},
};

const CAPTURE_FILTER: &str = "(tcp or udp)";
const CAPTURE_PRIORITY: i16 = 0;
const MAX_PACKET_SIZE: usize = u16::MAX as usize;
/// QUIC long headers set both the header-form and the fixed bit.
const QUIC_LONG_HEADER_MASK: u8 = 0b1100_0000;
/// Keeps `sc.exe` from flashing a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Sniffs TCP and UDP packets with WinDivert. Requires administrator rights.
pub struct WinDivertCapture {
    receiver: Receiver<Packet>,
}

impl WinDivertCapture {
    pub fn start() -> Result<Self> {
        let open = || WinDivert::network(CAPTURE_FILTER, CAPTURE_PRIORITY, WinDivertFlags::new().set_sniff());
        let handle = match open() {
            // A leftover driver registration without its .sys file blocks opening; remove it and retry.
            Err(WinDivertError::Open(WinDivertOpenError::MissingSYS)) => {
                Command::new("sc.exe")
                    .args(["delete", "WinDivert"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()?;
                open()
            }
            result => result,
        }
        .map_err(|error| Error::Capture(error.to_string()))?;

        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut buffer = vec![0_u8; MAX_PACKET_SIZE];
            loop {
                let packet = match handle.recv(Some(&mut buffer)) {
                    Ok(packet) => packet,
                    Err(error) => {
                        eprintln!("WinDivert capture stopped: {error}");
                        break;
                    }
                };
                let outbound = packet.address.outbound();
                if let Some(packet) = parse_packet(packet.data.as_ref(), outbound)
                    && sender.send(packet).is_err()
                {
                    break;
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

fn parse_packet(data: &[u8], outbound: bool) -> Option<Packet> {
    let packet = SlicedPacket::from_ip(data).ok()?;
    let (source_ip, destination_ip) = match packet.ip? {
        InternetSlice::Ipv4(header, _) => {
            (IpAddr::V4(Ipv4Addr::from(header.source())), IpAddr::V4(Ipv4Addr::from(header.destination())))
        }
        InternetSlice::Ipv6(header, _) => {
            (IpAddr::V6(Ipv6Addr::from(header.source())), IpAddr::V6(Ipv6Addr::from(header.destination())))
        }
    };
    let (source_port, destination_port, protocol, ends_flow) = match packet.transport? {
        TransportSlice::Tcp(header) => {
            (header.source_port(), header.destination_port(), Protocol::Tcp, header.fin() || header.rst())
        }
        TransportSlice::Udp(header) => {
            (header.source_port(), header.destination_port(), classify_udp(packet.payload), false)
        }
        _ => return None,
    };

    let (source, destination) = (SocketAddr::new(source_ip, source_port), SocketAddr::new(destination_ip, destination_port));
    let (direction, local, remote) = if outbound {
        (Direction::Outbound, source, destination)
    } else {
        (Direction::Inbound, destination, source)
    };
    Some(Packet {
        at: SystemClock.now(),
        flow: FlowKey { protocol, local, remote },
        direction,
        size: data.len() as i64,
        ends_flow,
    })
}

fn classify_udp(payload: &[u8]) -> Protocol {
    match payload.first() {
        Some(first) if first & QUIC_LONG_HEADER_MASK == QUIC_LONG_HEADER_MASK => Protocol::Quic,
        _ => Protocol::Udp,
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
        let bytes = build!(PacketBuilder::ipv4([192, 168, 1, 10], [1, 1, 1, 1], 64).tcp(50_000, 443, 1, 1), b"hello");
        let packet = parse_packet(&bytes, true).unwrap();
        assert_eq!(packet.flow.protocol, Protocol::Tcp);
        assert_eq!(packet.direction, Direction::Outbound);
        assert_eq!(packet.flow.local, "192.168.1.10:50000".parse().unwrap());
        assert_eq!(packet.flow.remote, "1.1.1.1:443".parse().unwrap());
        assert_eq!(packet.size, bytes.len() as i64);
    }

    #[test]
    fn inbound_packet_swaps_local_and_remote() {
        let bytes = build!(PacketBuilder::ipv4([1, 1, 1, 1], [192, 168, 1, 10], 64).tcp(443, 50_000, 1, 1), b"");
        let packet = parse_packet(&bytes, false).unwrap();
        assert_eq!(packet.flow.local, "192.168.1.10:50000".parse().unwrap());
        assert_eq!(packet.direction, Direction::Inbound);
    }

    #[test]
    fn tells_quic_long_headers_from_plain_udp() {
        let quic = build!(PacketBuilder::ipv4([192, 168, 1, 10], [1, 1, 1, 1], 64).udp(50_000, 443), &[0xc0, 0, 0, 0, 1]);
        assert_eq!(parse_packet(&quic, true).unwrap().flow.protocol, Protocol::Quic);
        assert_eq!(classify_udp(&[0x80]), Protocol::Udp);
    }
}
