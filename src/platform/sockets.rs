use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    mem::size_of,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        MIB_UDP6TABLE_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
        UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
};

use super::process;
use crate::{
    traffic::network::{FlowKey, ProcessOwner, Protocol},
    common::ports::SocketOwners,
};

/// Newest the cached socket table may be before a miss triggers a re-read.
const TABLE_MAX_AGE: Duration = Duration::from_millis(500);

/// Looks up the owning process in a cached copy of the OS TCP/UDP tables, so a burst of new
/// connections costs a couple of table reads per second instead of one per connection.
#[derive(Default)]
pub struct IpHelperSocketOwners {
    table: Mutex<SocketTable>,
}

impl SocketOwners for IpHelperSocketOwners {
    fn process_owner(&self, flow: &FlowKey) -> Option<ProcessOwner> {
        let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
        let pid = table.pid_of(flow).or_else(|| {
            // A miss can mean the socket is newer than the cache.
            table
                .is_stale()
                .then(|| table.refresh())
                .and_then(|()| table.pid_of(flow))
        })?;
        Some(ProcessOwner {
            pid,
            app: process::app_name(pid)?,
        })
    }
}

#[derive(Default)]
struct SocketTable {
    taken: Option<Instant>,
    tcp: HashMap<(SocketAddr, SocketAddr), u32>,
    udp: Vec<(IpAddr, u16, u32)>,
}

impl SocketTable {
    fn is_stale(&self) -> bool {
        self.taken.is_none_or(|at| at.elapsed() >= TABLE_MAX_AGE)
    }

    fn pid_of(&self, flow: &FlowKey) -> Option<u32> {
        match flow.protocol {
            Protocol::Tcp => self
                .tcp
                .get(&(normalise_socket(flow.local), normalise_socket(flow.remote)))
                .copied(),
            // UDP sockets are not connected, so only a unique owner of the local port is trusted.
            Protocol::Udp | Protocol::Quic => {
                let owners: HashSet<u32> = self
                    .udp
                    .iter()
                    .filter(|(ip, port, _)| {
                        *port == flow.local.port()
                            && (ip.is_unspecified()
                                || normalise_ip(*ip) == normalise_ip(flow.local.ip()))
                    })
                    .map(|&(_, _, pid)| pid)
                    .collect();
                (owners.len() == 1)
                    .then(|| owners.into_iter().next())
                    .flatten()
            }
        }
    }

    /// On a failed read the previous contents are kept for this round.
    fn refresh(&mut self) {
        self.taken = Some(Instant::now());
        let (mut tcp, mut udp) = (HashMap::new(), Vec::new());
        read_tcp_v4(&mut tcp);
        read_tcp_v6(&mut tcp);
        read_udp_v4(&mut udp);
        read_udp_v6(&mut udp);
        (self.tcp, self.udp) = (tcp, udp);
    }
}

fn normalise_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        _ => ip,
    }
}

fn normalise_socket(address: SocketAddr) -> SocketAddr {
    match address {
        SocketAddr::V6(v6) if v6.ip().to_ipv4_mapped().is_some() => {
            SocketAddr::new(normalise_ip(address.ip()), address.port())
        }
        _ => address,
    }
}

fn read_tcp_v4(out: &mut HashMap<(SocketAddr, SocketAddr), u32>) {
    let Some(buffer) = tcp_table(AF_INET.0 as u32) else {
        return;
    };
    let table = unsafe { &*(buffer.as_ptr() as *const MIB_TCPTABLE_OWNER_PID) };
    for row in rows(&table.table, table.dwNumEntries) {
        out.insert(
            (
                SocketAddr::new(ipv4(row.dwLocalAddr).into(), port(row.dwLocalPort)),
                SocketAddr::new(ipv4(row.dwRemoteAddr).into(), port(row.dwRemotePort)),
            ),
            row.dwOwningPid,
        );
    }
}

fn read_tcp_v6(out: &mut HashMap<(SocketAddr, SocketAddr), u32>) {
    let Some(buffer) = tcp_table(AF_INET6.0 as u32) else {
        return;
    };
    let table = unsafe { &*(buffer.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID) };
    for row in rows(&table.table, table.dwNumEntries) {
        out.insert(
            (
                normalise_socket(SocketAddr::new(
                    Ipv6Addr::from(row.ucLocalAddr).into(),
                    port(row.dwLocalPort),
                )),
                normalise_socket(SocketAddr::new(
                    Ipv6Addr::from(row.ucRemoteAddr).into(),
                    port(row.dwRemotePort),
                )),
            ),
            row.dwOwningPid,
        );
    }
}

fn read_udp_v4(out: &mut Vec<(IpAddr, u16, u32)>) {
    let Some(buffer) = udp_table(AF_INET.0 as u32) else {
        return;
    };
    let table = unsafe { &*(buffer.as_ptr() as *const MIB_UDPTABLE_OWNER_PID) };
    for row in rows(&table.table, table.dwNumEntries) {
        out.push((
            ipv4(row.dwLocalAddr).into(),
            port(row.dwLocalPort),
            row.dwOwningPid,
        ));
    }
}

fn read_udp_v6(out: &mut Vec<(IpAddr, u16, u32)>) {
    let Some(buffer) = udp_table(AF_INET6.0 as u32) else {
        return;
    };
    let table = unsafe { &*(buffer.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID) };
    for row in rows(&table.table, table.dwNumEntries) {
        out.push((
            Ipv6Addr::from(row.ucLocalAddr).into(),
            port(row.dwLocalPort),
            row.dwOwningPid,
        ));
    }
}

fn tcp_table(family: u32) -> Option<Vec<usize>> {
    query_table(|buffer, size| unsafe {
        GetExtendedTcpTable(buffer, size, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
    })
}

fn udp_table(family: u32) -> Option<Vec<usize>> {
    query_table(|buffer, size| unsafe {
        GetExtendedUdpTable(buffer, size, false, family, UDP_TABLE_OWNER_PID, 0)
    })
}

/// Calls `query` twice: once for the required size, once to fill a `usize`-aligned buffer.
fn query_table(mut query: impl FnMut(Option<*mut c_void>, &mut u32) -> u32) -> Option<Vec<usize>> {
    let mut byte_count = 0;
    let first = query(None, &mut byte_count);
    if first != NO_ERROR.0 && first != ERROR_INSUFFICIENT_BUFFER.0 {
        return None;
    }
    let mut buffer = vec![0_usize; (byte_count as usize).div_ceil(size_of::<usize>())];
    (query(Some(buffer.as_mut_ptr().cast::<c_void>()), &mut byte_count) == NO_ERROR.0)
        .then_some(buffer)
}

fn rows<T>(first: &[T; 1], count: u32) -> impl Iterator<Item = &T> {
    unsafe { std::slice::from_raw_parts(first.as_ptr(), count as usize) }.iter()
}

fn ipv4(raw: u32) -> Ipv4Addr {
    Ipv4Addr::from(raw.to_ne_bytes())
}

/// Ports are stored in network byte order in the low 16 bits.
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};

    use super::*;

    #[test]
    fn converts_network_order_values() {
        assert_eq!(port(0x5000), 80);
        assert_eq!(ipv4(0x0100_007F), Ipv4Addr::LOCALHOST);
    }

    #[test]
    fn mapped_ipv6_addresses_match_ipv4_udp_flows() {
        let mut table = SocketTable::default();
        table
            .udp
            .push(("::ffff:127.0.0.1".parse().unwrap(), 50000, 42));
        let flow = FlowKey {
            protocol: Protocol::Udp,
            local: "127.0.0.1:50000".parse().unwrap(),
            remote: "1.1.1.1:443".parse().unwrap(),
        };
        assert_eq!(table.pid_of(&flow), Some(42));
        table.udp.push(("127.0.0.1".parse().unwrap(), 50000, 43));
        assert_eq!(table.pid_of(&flow), None);
        assert_eq!(
            normalise_socket("[::ffff:127.0.0.1]:50000".parse().unwrap()),
            flow.local
        );
    }

    #[test]
    fn finds_this_process_as_owner_of_its_own_tcp_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let flow = FlowKey {
            protocol: Protocol::Tcp,
            local: client.local_addr().unwrap(),
            remote: client.peer_addr().unwrap(),
        };

        let expected = std::env::current_exe()
            .unwrap()
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            IpHelperSocketOwners::default()
                .process_owner(&flow)
                .unwrap()
                .app
                .as_str(),
            expected
        );
    }
}
