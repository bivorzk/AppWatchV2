//! Interfaces the core depends on; Windows and SQLite implement them.
use std::{collections::HashSet, sync::mpsc::RecvTimeoutError, time::Duration};

use crate::{
    domain::{AppName, AppStats, BootEvent, Session, SessionId},
    error::Result,
    network::{AppTraffic, FlowKey, Packet},
    traffic::{TrafficDelta, TrafficSnapshot},
    units::{Seconds, Timestamp},
};

pub trait ForegroundProbe {
    fn foreground_app(&self) -> Option<AppName>;
}

pub trait IdleProbe {
    /// Time since the last keyboard or mouse input; zero if it cannot be determined.
    fn idle_for(&self) -> Duration;
}

pub trait RunningProbe {
    /// Apps that currently have a visible window.
    fn running_apps(&self) -> HashSet<AppName>;
}

pub trait Clock {
    fn now(&self) -> Timestamp;
}

pub trait SessionRepository {
    fn open_session(&mut self, app: &AppName, start: Timestamp) -> Result<SessionId>;
    fn update_session(&mut self, id: SessionId, end: Timestamp, active_seconds: i64) -> Result<()>;
}

pub trait RunRepository {
    fn open_run(&mut self, app: &AppName, start: Timestamp) -> Result<SessionId>;
    fn update_run(&mut self, id: SessionId, end: Timestamp) -> Result<()>;
}

pub trait PacketSource {
    fn recv_timeout(&self, timeout: Duration) -> std::result::Result<Packet, RecvTimeoutError>;
}

pub trait SocketOwners {
    /// The app owning the local end of `flow`, if the OS still knows it.
    fn owner(&self, flow: &FlowKey) -> Option<AppName>;
}

pub trait TrafficRepository {
    fn add_traffic(&mut self, deltas: &[TrafficDelta]) -> Result<()>;
}

pub trait TrafficView {
    fn snapshot(&self) -> TrafficSnapshot;
}

pub trait StatsRepository {
    /// Stored traffic per app, heaviest first.
    fn traffic_totals(&self) -> Result<Vec<AppTraffic>>;
    /// Per-app totals, most used first.
    fn app_stats(&self) -> Result<Vec<AppStats>>;
    fn sessions_since(&self, since: Timestamp) -> Result<Vec<Session>>;
    /// Window-open seconds per app, clipped to `start..end`; apps with none are left out.
    fn running_between(&self, start: Timestamp, end: Timestamp) -> Result<Vec<(AppName, Seconds)>>;
}

pub trait BootEventSource {
    /// Events newer than `since`, newest first.
    fn events_since(&self, since: Timestamp) -> Result<Vec<BootEvent>>;
}
