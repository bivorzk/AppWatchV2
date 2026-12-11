use std::{
    collections::HashSet,
    ffi::c_void,
    mem::size_of,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use windows::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
        MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID,
        MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
};

use super::process;
use crate::{
    domain::AppName,
    network::{FlowKey, Protocol},
    ports::SocketOwners,
};

/// Looks up the owning process in the OS TCP/UDP tables.
pub struct IpHelperSocketOwners;

impl SocketOwners for IpHelperSocketOwners {
    fn owner(&self, flow: &FlowKey) -> Option<AppName> {
        let pid = match flow.protocol {
            Protocol::Tcp => tcp_pid(flow),
            Protocol::Udp | Protocol::Quic => udp_pid(flow),
        }?;
        process::app_name(pid)
    }
}

fn tcp_pid(flow: &FlowKey) -> Option<u32> {
    match (flow.local.ip(), flow.remote.ip()) {
        (IpAddr::V4(local), IpAddr::V4(remote)) => {
            let buffer = tcp_table(AF_INET.0 as u32)?;
            let table = unsafe { &*(buffer.as_ptr() as *const MIB_TCPTABLE_OWNER_PID) };
            rows(&table.table, table.dwNumEntries).find_map(|row: &MIB_TCPROW_OWNER_PID| {
                (ipv4(row.dwLocalAddr) == local
                    && port(row.dwLocalPort) == flow.local.port()
                    && ipv4(row.dwRemoteAddr) == remote
                    && port(row.dwRemotePort) == flow.remote.port())
                .then_some(row.dwOwningPid)
            })
        }
        (IpAddr::V6(local), IpAddr::V6(remote)) => {
            let buffer = tcp_table(AF_INET6.0 as u32)?;
            let table = unsafe { &*(buffer.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID) };
            rows(&table.table, table.dwNumEntries).find_map(|row: &MIB_TCP6ROW_OWNER_PID| {
                (Ipv6Addr::from(row.ucLocalAddr) == local
                    && port(row.dwLocalPort) == flow.local.port()
                    && Ipv6Addr::from(row.ucRemoteAddr) == remote
                    && port(row.dwRemotePort) == flow.remote.port())
                .then_some(row.dwOwningPid)
            })
        }
        _ => None,
    }
}

/// UDP sockets are not connected, so only a unique owner of the local port is trusted.
fn udp_pid(flow: &FlowKey) -> Option<u32> {
    let local_port = flow.local.port();
    let pids: HashSet<u32> = match flow.local.ip() {
        IpAddr::V4(local) => {
            let buffer = udp_table(AF_INET.0 as u32)?;
            let table = unsafe { &*(buffer.as_ptr() as *const MIB_UDPTABLE_OWNER_PID) };
            rows(&table.table, table.dwNumEntries)
                .filter(|row: &&MIB_UDPROW_OWNER_PID| {
                    let address = ipv4(row.dwLocalAddr);
                    (address.is_unspecified() || address == local) && port(row.dwLocalPort) == local_port
                })
                .map(|row| row.dwOwningPid)
                .collect()
        }
        IpAddr::V6(local) => {
            let buffer = udp_table(AF_INET6.0 as u32)?;
            let table = unsafe { &*(buffer.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID) };
            rows(&table.table, table.dwNumEntries)
                .filter(|row: &&MIB_UDP6ROW_OWNER_PID| {
                    let address = Ipv6Addr::from(row.ucLocalAddr);
                    (address.is_unspecified() || address == local) && port(row.dwLocalPort) == local_port
                })
                .map(|row| row.dwOwningPid)
                .collect()
        }
    };
    (pids.len() == 1).then(|| pids.into_iter().next()).flatten()
}

fn tcp_table(family: u32) -> Option<Vec<usize>> {
    query_table(|buffer, size| unsafe {
        GetExtendedTcpTable(buffer, size, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
    })
}

fn udp_table(family: u32) -> Option<Vec<usize>> {
    query_table(|buffer, size| unsafe { GetExtendedUdpTable(buffer, size, false, family, UDP_TABLE_OWNER_PID, 0) })
}

/// Calls `query` twice: once for the required size, once to fill a `usize`-aligned buffer.
fn query_table(mut query: impl FnMut(Option<*mut c_void>, &mut u32) -> u32) -> Option<Vec<usize>> {
    let mut byte_count = 0;
    let first = query(None, &mut byte_count);
    if first != NO_ERROR.0 && first != ERROR_INSUFFICIENT_BUFFER.0 {
        return None;
    }
    let mut buffer = vec![0_usize; (byte_count as usize).div_ceil(size_of::<usize>())];
    (query(Some(buffer.as_mut_ptr().cast::<c_void>()), &mut byte_count) == NO_ERROR.0).then_some(buffer)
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
    fn finds_this_process_as_owner_of_its_own_tcp_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let flow = FlowKey { protocol: Protocol::Tcp, local: client.local_addr().unwrap(), remote: client.peer_addr().unwrap() };

        let expected = std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned();
        assert_eq!(IpHelperSocketOwners.owner(&flow).unwrap().as_str(), expected);
    }
}
