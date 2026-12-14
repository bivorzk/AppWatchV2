use std::net::SocketAddr;

use crate::{common::domain::AppName, common::units::Timestamp};

pub type Bytes = i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
    Quic,
}

impl Protocol {
    pub fn from_label(label: &str) -> Option<Self> {
        [Protocol::Tcp, Protocol::Udp, Protocol::Quic]
            .into_iter()
            .find(|protocol| protocol.label() == label)
    }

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
}

impl Packet {
    /// `(sent, received)` bytes this packet contributes.
    pub fn volume(&self) -> (Bytes, Bytes) {
        match self.direction {
            Direction::Outbound => (self.size, 0),
            Direction::Inbound => (0, self.size),
        }
    }
}

pub type ProcessId = u32;

/// The process that owns a socket, and the app name derived from its executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOwner {
    pub pid: ProcessId,
    pub app: AppName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    /// `None` while the owning process is unknown.
    pub app: Option<AppName>,
    /// Same lifetime as `app`: set together once the socket owner is found.
    pub pid: Option<ProcessId>,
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
