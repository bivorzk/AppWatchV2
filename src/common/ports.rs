//! Interfaces the core depends on; Windows and SQLite implement them.
use std::{collections::HashSet, sync::{Arc, mpsc::RecvTimeoutError}, time::Duration};

use crate::{
    common::domain::{
        AppCrash, AppName, AppStats, BootEvent, RequestMetadata, Session, SessionId, TableSample,
        TableSchema,
    },
    common::error::Result,
    traffic::network::{AppTraffic, FlowKey, Packet, ProcessOwner},
    traffic::{ConnectionRecord, TrafficDelta, TrafficSnapshot},
    common::units::{Seconds, Timestamp},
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

/// Lets the UI keep running with its window hidden.
pub trait WindowControl {
    fn hide(&self);
    /// True once the user chose Quit, so closing the window should really exit.
    fn quit_requested(&self) -> bool;
}

pub trait PacketSource {
    fn recv_timeout(&self, timeout: Duration) -> std::result::Result<Packet, RecvTimeoutError>;
}

pub trait SocketOwners {
    /// The process owning the local end of `flow`, if the OS still knows it.
    fn process_owner(&self, flow: &FlowKey) -> Option<ProcessOwner>;
}

pub trait TrafficRepository {
    fn add_traffic(&mut self, deltas: &[TrafficDelta]) -> Result<()>;
    /// Inserts or replaces connection rows; records carry absolute totals, so retries are safe.
    fn save_connections(&mut self, records: &[ConnectionRecord]) -> Result<()>;
}

pub trait TrafficView {
    fn snapshot(&self) -> TrafficSnapshot;
}

pub trait StatsRepository {
    /// Stored traffic per app, heaviest first.
    fn traffic_totals(&self) -> Result<Vec<AppTraffic>>;
    /// The most recently started saved connections of all runs, newest first.
    fn recent_connections(&self, limit: usize) -> Result<Vec<ConnectionRecord>>;
    /// Per-app totals, most used first.
    fn app_stats(&self) -> Result<Vec<AppStats>>;
    fn sessions_since(&self, since: Timestamp) -> Result<Vec<Session>>;
    /// Window-open seconds per app, clipped to `start..end`; apps with none are left out.
    fn running_between(&self, start: Timestamp, end: Timestamp) -> Result<Vec<(AppName, Seconds)>>;
}

pub trait AppCrashSource {
    /// Application crashes newer than `since`, newest first.
    fn crashes_since(&self, since: Timestamp) -> Result<Vec<AppCrash>>;
}

pub trait BootEventSource {
    /// Events newer than `since`, newest first.
    fn events_since(&self, since: Timestamp) -> Result<Vec<BootEvent>>;
}

pub trait RequestRepository {
    /// Inserts a request, or updates its outcome when `(session, id)` is already stored.
    fn save_request(&mut self, session: &str, item: &RequestMetadata) -> Result<()>;
    /// The most recently started saved requests across all sessions, newest first.
    fn recent_requests(&mut self, limit: usize) -> Result<Vec<RequestMetadata>>;
}

/// Opens a repository on the thread that will use it.
pub type RequestStoreFactory =
    Arc<dyn Fn() -> Result<Box<dyn RequestRepository>> + Send + Sync + 'static>;

/// Read-only look at the database's own structure and contents.
pub trait DatabaseInspector {
    fn schema(&self) -> Result<Vec<TableSchema>>;
    /// The newest `limit` rows of `table`; fails for a name the schema does not list.
    fn table_sample(&self, table: &str, limit: usize) -> Result<TableSample>;
}

/// Everything the window reads from the database.
pub trait ReadStore: StatsRepository + DatabaseInspector {}
impl<T: StatsRepository + DatabaseInspector> ReadStore for T {}
