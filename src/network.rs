use std::net::SocketAddr;

use crate::{domain::AppName, units::Timestamp};

pub type Bytes = i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
    Quic,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Protocol::Tcp => "TCP",
            Protocol::Udp => "UDP",
            Protocol::Quic => "QUIC",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Outbound,
    Inbound,
}

/// Identifies a connection independent of packet direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub protocol: Protocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

#[derive(Clone, Debug)]
pub struct Packet {
    pub at: Timestamp,
    pub flow: FlowKey,
    pub direction: Direction,
    pub size: Bytes,
    /// TCP FIN or RST.
    pub ends_flow: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    /// `None` while the owning process is unknown.
    pub app: Option<AppName>,
    pub flow: FlowKey,
    pub sent: Bytes,
    pub received: Bytes,
    pub last_seen: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppTraffic {
    pub app: AppName,
    pub sent: Bytes,
    pub received: Bytes,
}
