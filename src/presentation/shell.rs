use std::time::{Duration, Instant};

use super::{
    apps::{AppsViewModel, Period},
    database::DatabaseViewModel,
    network::NetworkViewModel,
    processes::PROCESS_SNAPSHOT_REFRESH,
    requests::RequestsViewModel,
};
use crate::{
    common::config::{
        BOOT_EVENTS_REFRESH, BOOT_HISTORY_WINDOW, STATS_WINDOW, TIMELINE_WINDOW,
        TRAFFIC_HISTORY_REFRESH, UI_REFRESH,
    },
    common::domain::{AppCrash, AppName, AppStats, BootEvent, Session},
    common::error::Result,
    inspection::Inspection,
    traffic::network::AppTraffic,
    platform::ProcessEntry,
    common::ports::{
        AppCrashSource, BootEventSource, Clock, DatabaseInspector, ReadStore, RequestStoreFactory,
        StatsRepository, TrafficView,
    },
    traffic::{ConnectionRecord, TrafficSnapshot},
    common::units::{Seconds, Timestamp},
};

/// Rows of the selected table shown on the Database tab.
const DATABASE_SAMPLE_ROWS: usize = 20;

/// How many saved connections the Network tab lists.
const SAVED_CONNECTION_LIMIT: usize = 100;

/// How many saved requests the history list loads.
const SAVED_REQUEST_LIMIT: usize = 200;

/// True, and restarts the timer, when `every` has passed since the last time.
fn is_due(last: &mut Option<Instant>, every: Duration) -> bool {
    let due = last.is_none_or(|at| at.elapsed() >= every);
    if due {
        *last = Some(Instant::now());
    }
    due
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tab {
    Apps,
    Timeline,
    Network,
    Requests,
    Database,
    System,
}

impl Tab {
    pub(crate) const ALL: [Tab; 6] = [
        Tab::Apps,
        Tab::Timeline,
        Tab::Network,
        Tab::Requests,
        Tab::Database,
        Tab::System,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Apps => "Apps",
            Tab::Timeline => "Timeline",
            Tab::Network => "Network",
            Tab::Requests => "Requests",
            Tab::Database => "Database",
            Tab::System => "System",
        }
    }
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub(crate) stats: Vec<AppStats>,
    pub(crate) sessions: Vec<Session>,
    /// Window-open time within the selected Apps period, and the period it was loaded for.
    pub(crate) running: Vec<(AppName, Seconds)>,
    pub(crate) running_period: Option<Period>,
    pub(crate) boot_events: Vec<BootEvent>,
    pub(crate) app_crashes: Vec<AppCrash>,
    pub(crate) system_loaded: bool,
    pub(crate) traffic_history: Vec<AppTraffic>,
    pub(crate) saved_connections: Vec<ConnectionRecord>,
}

/// State and data loading of the whole window; the view only draws what it exposes.
pub(crate) struct ShellViewModel {
    stats: Box<dyn ReadStore>,
    boot_events: Box<dyn BootEventSource>,
    app_crashes: Box<dyn AppCrashSource>,
    traffic: Box<dyn TrafficView>,
    clock: Box<dyn Clock>,
    pub(crate) tab: Tab,
    pub(crate) snapshot: Snapshot,
    pub(crate) error: Option<String>,
    last_refresh: Option<Instant>,
    last_boot_refresh: Option<Instant>,
    last_traffic_history_refresh: Option<Instant>,
    pub(crate) apps: AppsViewModel,
    pub(crate) inspection: Inspection,
    request_store: RequestStoreFactory,
    pub(crate) requests: RequestsViewModel,
    pub(crate) network: NetworkViewModel,
    pub(crate) database: DatabaseViewModel,
    /// Every process running on the device, so the Network view can list processes
    /// that have not (yet) transferred any traffic.
    pub(crate) running_processes: Vec<ProcessEntry>,
    /// When `running_processes` was last taken; refreshed at most every
    /// `PROCESS_SNAPSHOT_REFRESH`.
    last_running_refresh: Option<Instant>,
}

impl ShellViewModel {
    pub(crate) fn new(
        stats: impl StatsRepository + DatabaseInspector + 'static,
        boot_events: impl BootEventSource + 'static,
        app_crashes: impl AppCrashSource + 'static,
        traffic: impl TrafficView + 'static,
        clock: impl Clock + 'static,
        request_store: RequestStoreFactory,
    ) -> Self {
        Self {
            stats: Box::new(stats),
            boot_events: Box::new(boot_events),
            app_crashes: Box::new(app_crashes),
            traffic: Box::new(traffic),
            clock: Box::new(clock),
            tab: Tab::Apps,
            snapshot: Snapshot::default(),
            error: None,
            last_refresh: None,
            last_boot_refresh: None,
            last_traffic_history_refresh: None,
            apps: AppsViewModel::default(),
            inspection: Inspection::new(request_store.clone()),
            request_store,
            requests: RequestsViewModel::default(),
            network: NetworkViewModel::default(),
            database: DatabaseViewModel::default(),
            running_processes: Vec::new(),
            last_running_refresh: None,
        }
    }

    /// The proxy starts with the app, as in V1; Requests > Stop proxy still turns it off.
    pub(crate) fn start_proxy(&mut self) {
        if let Err(error) = super::requests::start_proxy(&self.inspection) {
            self.requests.message = Some(error);
        }
    }

    /// Loads the saved request history once the view has asked for it.
    pub(crate) fn load_saved_requests_if_asked(&mut self) {
        if !std::mem::take(&mut self.requests.saved_requested) {
            return;
        }
        let loaded = (self.request_store)()
            .and_then(|mut store| store.recent_requests(SAVED_REQUEST_LIMIT));
        self.requests.saved = Some(loaded.map_err(|error| error.to_string()));
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.clock.now()
    }

    pub(crate) fn select_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.last_refresh = None;
        self.error = None;
        if tab == Tab::System {
            self.last_boot_refresh = None;
        }
    }

    pub(crate) fn toggle_traffic_pause(&mut self) {
        self.network.toggle_pause(&self.traffic.snapshot());
    }

    pub(crate) fn live_traffic(&self) -> TrafficSnapshot {
        self.network.display_snapshot(self.traffic.snapshot())
    }

    pub(crate) fn refresh_if_due(&mut self) {
        // Picking another period must not wait for the next timer tick.
        if self.tab == Tab::Apps && self.snapshot.running_period != Some(self.apps.period) {
            self.last_refresh = None;
        }
        // Selecting a table must not wait for the next timer tick either.
        if self.tab == Tab::Database && self.database.sample_is_stale() {
            self.last_refresh = None;
        }
        if self
            .last_refresh
            .is_some_and(|at| at.elapsed() < UI_REFRESH)
        {
            return;
        }
        self.last_refresh = Some(Instant::now());
        if self.tab == Tab::System
            && self.error.is_some()
            && self
                .last_boot_refresh
                .is_some_and(|at| at.elapsed() < BOOT_EVENTS_REFRESH)
        {
            return;
        }
        self.error = self.reload().err().map(|error| error.to_string());
    }

    /// Loads only what the open tab shows; the history tables grow without bound, so scans stay rare.
    fn reload(&mut self) -> Result<()> {
        let now = self.clock.now();
        match self.tab {
            Tab::Apps => {
                // Remember the attempted period before any fallible query so failures
                // are retried on the refresh timer rather than on every frame.
                self.snapshot.running = Vec::new();
                self.snapshot.running_period = Some(self.apps.period);
                self.snapshot.stats = self.stats.app_stats()?;
                self.snapshot.sessions = self.stats.sessions_since(now - STATS_WINDOW)?;
                if let Some(start) = self.apps.period.since(now) {
                    self.snapshot.running = self.stats.running_between(start, now)?;
                }
            }
            Tab::Timeline => {
                self.snapshot.sessions = self.stats.sessions_since(now - TIMELINE_WINDOW)?
            }
            Tab::Network => {
                if is_due(
                    &mut self.last_traffic_history_refresh,
                    TRAFFIC_HISTORY_REFRESH,
                ) {
                    self.snapshot.traffic_history = self.stats.traffic_totals()?;
                    self.snapshot.saved_connections =
                        self.stats.recent_connections(SAVED_CONNECTION_LIMIT)?;
                }
                // A whole-system process snapshot is taken rarely, and the last good one is
                // kept when a read comes back empty: an empty list is never a real Windows
                // process list, so replacing with it would hide every process for a while.
                if is_due(&mut self.last_running_refresh, PROCESS_SNAPSHOT_REFRESH) {
                    let processes = crate::platform::running_processes();
                    if !processes.is_empty() {
                        self.running_processes = processes;
                    }
                }
            }
            Tab::Requests => {}
            Tab::Database => {
                self.database.schema = Some(self.stats.schema().map_err(|e| e.to_string()));
                if let Some(table) = self.database.selected.clone() {
                    let sample = self.stats.table_sample(&table, DATABASE_SAMPLE_ROWS);
                    self.database.sample = Some((table, sample.map_err(|e| e.to_string())));
                }
            }
            Tab::System => {
                // Marked before the query so a failing Event Log read is not retried every second.
                if is_due(&mut self.last_boot_refresh, BOOT_EVENTS_REFRESH) {
                    let since = now - BOOT_HISTORY_WINDOW;
                    let events = self.boot_events.events_since(since)?;
                    let crashes = self.app_crashes.crashes_since(since)?;
                    self.snapshot.boot_events = events;
                    self.snapshot.app_crashes = crashes;
                    self.snapshot.system_loaded = true;
                }
            }
        }
        Ok(())
    }
}

/// Signal the proxy to stop, then flush metadata already queued for persistence.
/// Requests still finishing asynchronously may enqueue additional records afterwards.
impl Drop for ShellViewModel {
    fn drop(&mut self) {
        self.inspection.stop();
        if let Err(error) = self.inspection.flush_history() {
            eprintln!("Could not flush request history on shutdown: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::error::Error;

    struct Fake;
    impl StatsRepository for Fake {
        fn traffic_totals(&self) -> Result<Vec<AppTraffic>> {
            Ok(Vec::new())
        }
        fn recent_connections(&self, _: usize) -> Result<Vec<ConnectionRecord>> {
            Ok(Vec::new())
        }
        fn app_stats(&self) -> Result<Vec<AppStats>> {
            Ok(vec![AppStats {
                app: AppName::new("editor"),
                active_seconds: 5,
                running_seconds: 9,
                session_count: 1,
                longest_session: 5,
                last_used: 100,
            }])
        }
        fn sessions_since(&self, _: Timestamp) -> Result<Vec<Session>> {
            Ok(Vec::new())
        }
        fn running_between(&self, _: Timestamp, _: Timestamp) -> Result<Vec<(AppName, Seconds)>> {
            Ok(Vec::new())
        }
    }
    impl DatabaseInspector for Fake {
        fn schema(&self) -> Result<Vec<crate::common::domain::TableSchema>> {
            Ok(vec![crate::common::domain::TableSchema {
                name: "sessions".into(),
                columns: Vec::new(),
                rows: 3,
            }])
        }
        fn table_sample(&self, table: &str, limit: usize) -> Result<crate::common::domain::TableSample> {
            assert_eq!((table, limit), ("sessions", DATABASE_SAMPLE_ROWS));
            Ok(crate::common::domain::TableSample { columns: vec!["id".into()], rows: vec![vec!["1".into()]] })
        }
    }
    impl BootEventSource for Fake {
        fn events_since(&self, _: Timestamp) -> Result<Vec<BootEvent>> {
            Err(Error::Capture("event log unavailable".into()))
        }
    }
    impl AppCrashSource for Fake {
        fn crashes_since(&self, _: Timestamp) -> Result<Vec<AppCrash>> {
            Ok(Vec::new())
        }
    }
    impl TrafficView for Fake {
        fn snapshot(&self) -> TrafficSnapshot {
            TrafficSnapshot::default()
        }
    }
    impl Clock for Fake {
        fn now(&self) -> Timestamp {
            1_000_000
        }
    }

    struct SavedRepository;
    impl crate::common::ports::RequestRepository for SavedRepository {
        fn save_request(&mut self, _: &str, _: &crate::common::domain::RequestMetadata) -> Result<()> {
            Ok(())
        }
        fn recent_requests(&mut self, limit: usize) -> Result<Vec<crate::common::domain::RequestMetadata>> {
            assert_eq!(limit, SAVED_REQUEST_LIMIT);
            Ok(vec![crate::common::domain::RequestMetadata {
                id: 1,
                at: 5,
                process: "browser".into(),
                method: "GET".into(),
                url: "https://example.test/".into(),
                status: Some(200),
                duration_ms: None,
                fingerprint: None,
            }])
        }
    }

    #[test]
    fn saved_requests_load_only_when_asked_and_a_store_failure_is_reported() {
        let mut shell = shell();
        shell.load_saved_requests_if_asked();
        assert!(shell.requests.saved.is_none());
        shell.requests.saved_requested = true;
        shell.load_saved_requests_if_asked();
        assert!(matches!(shell.requests.saved, Some(Err(_))));
        assert!(!shell.requests.saved_requested);

        let mut shell = ShellViewModel::new(
            Fake, Fake, Fake, Fake, Fake,
            std::sync::Arc::new(|| Ok(Box::new(SavedRepository) as Box<dyn crate::common::ports::RequestRepository>)),
        );
        shell.requests.saved_requested = true;
        shell.load_saved_requests_if_asked();
        assert_eq!(shell.requests.saved.as_ref().unwrap().as_ref().unwrap()[0].url, "https://example.test/");
    }

    fn shell() -> ShellViewModel {
        ShellViewModel::new(
            Fake,
            Fake,
            Fake,
            Fake,
            Fake,
            std::sync::Arc::new(|| Err(Error::Capture("no request store in tests".into()))),
        )
    }

    #[test]
    fn opening_a_tab_loads_only_its_data_and_a_failure_is_kept_until_the_next_tab() {
        let mut shell = shell();
        shell.refresh_if_due();
        assert_eq!(shell.snapshot.stats.len(), 1);
        assert!(shell.error.is_none());
        assert!(!shell.snapshot.system_loaded);

        shell.select_tab(Tab::System);
        shell.refresh_if_due();
        assert!(shell.error.is_some());
        assert!(!shell.snapshot.system_loaded);

        shell.select_tab(Tab::Apps);
        assert!(shell.error.is_none());
    }

    #[test]
    fn the_database_tab_loads_the_schema_and_the_sample_of_a_newly_selected_table() {
        let mut shell = shell();
        shell.select_tab(Tab::Database);
        shell.refresh_if_due();
        assert_eq!(shell.database.schema.as_ref().unwrap().as_ref().unwrap()[0].rows, 3);
        assert!(shell.database.sample.is_none());
        shell.database.selected = Some("sessions".into());
        assert!(shell.database.sample_is_stale());
        shell.refresh_if_due();
        assert!(!shell.database.sample_is_stale());
        assert_eq!(shell.database.sample.as_ref().unwrap().1.as_ref().unwrap().rows[0][0], "1");
    }

    #[test]
    fn picking_another_period_reloads_without_waiting_for_the_timer() {
        let mut shell = shell();
        shell.refresh_if_due();
        shell.apps.period = Period::Week;
        shell.refresh_if_due();
        assert!(shell.snapshot.running_period == Some(Period::Week));
    }
}
