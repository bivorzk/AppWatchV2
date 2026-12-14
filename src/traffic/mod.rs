pub(crate) mod monitor;
pub(crate) mod network;

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    mem,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError},
};

use crate::{
    common::config::{
        CONNECTION_INACTIVITY, MAX_LISTED_CONNECTIONS, MAX_OWNER_LOOKUPS,
        MAX_PENDING_CONNECTION_RECORDS, TRAFFIC_BUCKET,
    },
    common::domain::AppName,
    traffic::network::{Bytes, Connection, FlowKey, Packet, ProcessId, Protocol},
    common::ports::{SocketOwners, TrafficView},
    common::units::{Seconds, Timestamp},
};

pub(crate) const UNATTRIBUTED: &str = "(unknown)";

fn unattributed() -> AppName {
    AppName::new(UNATTRIBUTED)
}

/// Traffic to persist for one app, protocol and time bucket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrafficDelta {
    pub app: AppName,
    pub protocol: Protocol,
    pub bucket: Timestamp,
    pub sent: Bytes,
    pub received: Bytes,
}

/// One connection's metadata and absolute byte totals; saving it again replaces the stored row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionRecord {
    /// Identifies one tracker lifetime, so rows of different program runs never collide.
    pub run: i64,
    /// Unique within `run`; a flow that goes quiet and returns gets a new one.
    pub seq: i64,
    /// `None` while (or if) the owning process was never found.
    pub app: Option<AppName>,
    pub pid: Option<ProcessId>,
    pub protocol: Protocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
    pub start: Timestamp,
    pub end: Timestamp,
    pub sent: Bytes,
    pub received: Bytes,
}

#[derive(Clone, Debug)]
pub struct AppTrafficRow {
    pub app: AppName,
    pub sent: Bytes,
    pub received: Bytes,
    pub upload_rate: Bytes,
    pub download_rate: Bytes,
    pub connections: usize,
}

/// Live traffic of one process; an app with several processes has one row per PID.
#[derive(Clone, Debug)]
pub struct ProcessTrafficRow {
    pub pid: ProcessId,
    pub app: AppName,
    pub sent: Bytes,
    pub received: Bytes,
    pub upload_rate: Bytes,
    pub download_rate: Bytes,
    pub connections: usize,
}

#[derive(Clone, Debug, Default)]
pub struct TrafficSnapshot {
    pub apps: Vec<AppTrafficRow>,
    /// Only processes with an open connection; traffic without a known owner is not listed.
    pub processes: Vec<ProcessTrafficRow>,
    pub connections: Vec<Connection>,
    pub error: Option<String>,
    pub history_warning: Option<String>,
}

#[derive(Default)]
struct AppTotals {
    sent: Bytes,
    received: Bytes,
    sent_at_tick: Bytes,
    received_at_tick: Bytes,
    upload_rate: Bytes,
    download_rate: Bytes,
}

impl AppTotals {
    fn add(&mut self, sent: Bytes, received: Bytes) {
        self.sent += sent;
        self.received += received;
    }

    /// Adds bytes that were already counted elsewhere: rate-neutral, they are not a fresh burst.
    fn add_moved(&mut self, sent: Bytes, received: Bytes) {
        self.add(sent, received);
        self.sent_at_tick += sent;
        self.received_at_tick += received;
    }

    /// Rates are the bytes since the previous roll, spread over `elapsed` seconds.
    fn roll_rates(&mut self, elapsed: Seconds) {
        self.upload_rate = (self.sent - self.sent_at_tick) / elapsed;
        self.download_rate = (self.received - self.received_at_tick) / elapsed;
        self.sent_at_tick = self.sent;
        self.received_at_tick = self.received;
    }
}

/// A PID alone can be reused by another program, so the app name is part of the key.
type ProcessKey = (ProcessId, AppName);

type UnsavedKey = (AppName, Protocol, Timestamp);

/// Signed byte counts waiting to be written; additive, so corrections net out in storage.
#[derive(Default)]
struct UnsavedTraffic(HashMap<UnsavedKey, (Bytes, Bytes)>);

impl UnsavedTraffic {
    fn add(&mut self, key: UnsavedKey, sent: Bytes, received: Bytes) {
        let entry = self.0.entry(key.clone()).or_default();
        entry.0 += sent;
        entry.1 += received;
        if *entry == (0, 0) {
            self.0.remove(&key);
        }
    }

    fn drain(&mut self) -> Vec<TrafficDelta> {
        self.0
            .drain()
            .map(|((app, protocol, bucket), (sent, received))| TrafficDelta {
                app,
                protocol,
                bucket,
                sent,
                received,
            })
            .collect()
    }
}

/// Most (protocol, bucket) groups of unowned bytes a flow remembers for later reassignment.
/// Bytes beyond this cap remain unattributed.
const MAX_PENDING_BUCKETS: usize = 8;

/// Connection records waiting to be written, oldest first and capped so a dead database
/// cannot grow memory; the oldest are dropped first.
#[derive(Default)]
struct PendingConnections(BTreeMap<i64, ConnectionRecord>, u64);

impl PendingConnections {
    /// A newer record of the same connection replaces the older one.
    fn put(&mut self, record: ConnectionRecord) {
        self.0.insert(record.seq, record);
        self.trim();
    }

    /// Failed writes come back: keep a newer record if one was queued meanwhile.
    fn put_back(&mut self, record: ConnectionRecord) {
        self.0.entry(record.seq).or_insert(record);
        self.trim();
    }

    fn trim(&mut self) {
        while self.0.len() > MAX_PENDING_CONNECTION_RECORDS {
            self.0.pop_first();
            self.1 += 1;
        }
    }
}

struct TrackedConnection {
    connection: Connection,
    seq: i64,
    first_seen: Timestamp,
    /// Changed since its record was last queued for writing.
    dirty: bool,
    owner_lookups: u32,
    last_owner_lookup: Option<Timestamp>,
    /// Bytes counted as "(unknown)" so far, aggregated so they can move to the owner once found.
    pending: HashMap<(Protocol, Timestamp), (Bytes, Bytes)>,
}

impl TrackedConnection {
    fn new(packet: &Packet, seq: i64) -> Self {
        Self {
            seq,
            first_seen: packet.at,
            dirty: false,
            connection: Connection {
                app: None,
                pid: None,
                flow: packet.flow,
                sent: 0,
                received: 0,
                last_seen: packet.at,
            },
            owner_lookups: 0,
            last_owner_lookup: None,
            pending: HashMap::new(),
        }
    }

    fn app(&self) -> AppName {
        self.connection.app.clone().unwrap_or_else(unattributed)
    }

    fn to_record(&self, run: i64) -> ConnectionRecord {
        let connection = &self.connection;
        ConnectionRecord {
            run,
            seq: self.seq,
            app: connection.app.clone(),
            pid: connection.pid,
            protocol: connection.flow.protocol,
            local: connection.flow.local,
            remote: connection.flow.remote,
            start: self.first_seen,
            end: connection.last_seen,
            sent: connection.sent,
            received: connection.received,
        }
    }

    fn process_key(&self) -> Option<ProcessKey> {
        Some((self.connection.pid?, self.connection.app.clone()?))
    }

    /// Detection may arrive after earlier packets, so a flow only ever upgrades to QUIC.
    fn upgrade_protocol(&mut self, protocol: Protocol) {
        if protocol == Protocol::Quic {
            self.connection.flow.protocol = Protocol::Quic;
        }
    }

    /// Retries the socket-table lookup a limited number of times, at most once per second.
    fn resolve_owner(&mut self, packet: &Packet, owners: &dyn SocketOwners) {
        // Packet bursts must not exhaust retries against the same cached socket table.
        let due = self.last_owner_lookup.is_none_or(|last| packet.at > last);
        if self.connection.app.is_none() && self.owner_lookups < MAX_OWNER_LOOKUPS && due {
            self.owner_lookups += 1;
            self.last_owner_lookup = Some(packet.at);
            if let Some(owner) = owners.process_owner(&packet.flow) {
                self.connection.app = Some(owner.app);
                self.connection.pid = Some(owner.pid);
            }
        }
    }

    fn record(&mut self, packet: &Packet, bucket: Timestamp) {
        let (sent, received) = packet.volume();
        self.dirty = true;
        self.connection.last_seen = packet.at;
        self.connection.sent += sent;
        self.connection.received += received;
        if self.connection.app.is_none() {
            let key = (packet.flow.protocol, bucket);
            if self.pending.contains_key(&key) || self.pending.len() < MAX_PENDING_BUCKETS {
                let pending = self.pending.entry(key).or_default();
                pending.0 += sent;
                pending.1 += received;
            }
        }
    }
}

/// Attributes packets to apps and keeps live totals, rates and open connections.
#[derive(Default)]
pub struct TrafficTracker {
    connections: HashMap<FlowKey, TrackedConnection>,
    totals: HashMap<AppName, AppTotals>,
    /// Live-only; dropped once the process has no open connection left.
    processes: HashMap<ProcessKey, AppTotals>,
    unsaved: UnsavedTraffic,
    last_tick: Option<Timestamp>,
    run: i64,
    last_seq: i64,
    unsaved_connections: PendingConnections,
}

impl TrafficTracker {
    /// `run` must differ between program starts; it keys connection rows in storage.
    pub fn with_run(run: i64) -> Self {
        Self {
            run,
            ..Self::default()
        }
    }

    pub fn process(&mut self, packet: &Packet, owners: &dyn SocketOwners) {
        let last_seq = &mut self.last_seq;
        let tracked = self
            .connections
            .entry(transport_key(packet.flow))
            .or_insert_with(|| {
                *last_seq += 1;
                TrackedConnection::new(packet, *last_seq)
            });
        tracked.upgrade_protocol(packet.flow.protocol);
        tracked.resolve_owner(packet, owners);
        // The owner may have just resolved: hand earlier "(unknown)" bytes over to it.
        let process_key = tracked.process_key();
        if let Some(owner) = &tracked.connection.app {
            for ((protocol, bucket), (sent, received)) in tracked.pending.drain() {
                if let Some(key) = &process_key {
                    self.processes
                        .entry(key.clone())
                        .or_default()
                        .add_moved(sent, received);
                }
                move_from_unattributed(
                    &mut self.totals,
                    &mut self.unsaved,
                    owner,
                    (protocol, bucket),
                    (sent, received),
                );
            }
        }

        let bucket = packet.at - packet.at.rem_euclid(TRAFFIC_BUCKET);
        tracked.record(packet, bucket);
        let app = tracked.app();
        let (sent, received) = packet.volume();
        if let Some(key) = process_key {
            self.processes.entry(key).or_default().add(sent, received);
        }
        self.totals
            .entry(app.clone())
            .or_default()
            .add(sent, received);
        self.unsaved
            .add((app, packet.flow.protocol, bucket), sent, received);
    }

    /// Drops idle connections and recomputes per-app rates since the previous tick.
    pub fn tick(&mut self, now: Timestamp) {
        let (run, finished) = (self.run, &mut self.unsaved_connections);
        self.connections.retain(|_, tracked| {
            let open = now - tracked.connection.last_seen < CONNECTION_INACTIVITY;
            if !open && tracked.dirty {
                finished.put(tracked.to_record(run));
            }
            open
        });
        let elapsed = self
            .last_tick
            .replace(now)
            .map_or(1, |previous| (now - previous).max(1));
        self.totals
            .values_mut()
            .for_each(|totals| totals.roll_rates(elapsed));
        let open: HashSet<ProcessKey> = self
            .connections
            .values()
            .filter_map(TrackedConnection::process_key)
            .collect();
        self.processes.retain(|key, _| open.contains(key));
        self.processes
            .values_mut()
            .for_each(|totals| totals.roll_rates(elapsed));
    }

    pub fn snapshot(&self) -> TrafficSnapshot {
        let mut open: HashMap<AppName, usize> = HashMap::new();
        let mut open_by_process: HashMap<ProcessKey, usize> = HashMap::new();
        for tracked in self.connections.values() {
            *open.entry(tracked.app()).or_default() += 1;
            if let Some(key) = tracked.process_key() {
                *open_by_process.entry(key).or_default() += 1;
            }
        }
        let mut apps: Vec<_> = self
            .totals
            .iter()
            .map(|(app, totals)| AppTrafficRow {
                app: app.clone(),
                sent: totals.sent,
                received: totals.received,
                upload_rate: totals.upload_rate,
                download_rate: totals.download_rate,
                connections: open.get(app).copied().unwrap_or(0),
            })
            .collect();
        apps.sort_by_key(|row| {
            Reverse((row.upload_rate + row.download_rate, row.sent + row.received))
        });

        let mut processes: Vec<_> = self
            .processes
            .iter()
            .map(|(key, totals)| ProcessTrafficRow {
                pid: key.0,
                app: key.1.clone(),
                sent: totals.sent,
                received: totals.received,
                upload_rate: totals.upload_rate,
                download_rate: totals.download_rate,
                connections: open_by_process.get(key).copied().unwrap_or(0),
            })
            .collect();
        processes.sort_by_key(|row| {
            (
                Reverse((row.upload_rate + row.download_rate, row.sent + row.received)),
                row.pid,
            )
        });

        let mut connections: Vec<_> = self
            .connections
            .values()
            .map(|tracked| tracked.connection.clone())
            .collect();
        connections.sort_by_key(|connection| Reverse(connection.last_seen));
        connections.truncate(MAX_LISTED_CONNECTIONS);
        TrafficSnapshot {
            apps,
            processes,
            connections,
            error: None,
            history_warning: (self.unsaved_connections.1 > 0).then(|| {
                format!(
                    "{} connection history records were dropped because storage could not keep up.",
                    self.unsaved_connections.1
                )
            }),
        }
    }

    /// Takes the traffic not yet written to storage.
    pub fn drain_unsaved(&mut self) -> Vec<TrafficDelta> {
        self.unsaved.drain()
    }

    /// Takes connection records not yet written: finished connections plus open ones that
    /// changed since the last call. Unchanged connections are never rewritten.
    pub fn drain_connections(&mut self) -> Vec<ConnectionRecord> {
        for tracked in self
            .connections
            .values_mut()
            .filter(|tracked| tracked.dirty)
        {
            tracked.dirty = false;
            self.unsaved_connections.put(tracked.to_record(self.run));
        }
        mem::take(&mut self.unsaved_connections.0)
            .into_values()
            .collect()
    }

    /// Puts back records whose write failed so they are retried on the next flush.
    pub fn requeue_connections(&mut self, records: Vec<ConnectionRecord>) {
        for record in records {
            self.unsaved_connections.put_back(record);
        }
    }

    /// Puts back deltas whose write failed so they are retried on the next flush.
    pub fn requeue(&mut self, deltas: Vec<TrafficDelta>) {
        for delta in deltas {
            self.unsaved.add(
                (delta.app, delta.protocol, delta.bucket),
                delta.sent,
                delta.received,
            );
        }
    }
}

/// Moves already-counted "(unknown)" bytes to `app` in live totals and the unsaved queue.
/// The queue is signed: if the unknown part was already flushed, the net delta is a correction.
fn move_from_unattributed(
    totals: &mut HashMap<AppName, AppTotals>,
    unsaved: &mut UnsavedTraffic,
    app: &AppName,
    (protocol, bucket): (Protocol, Timestamp),
    (sent, received): (Bytes, Bytes),
) {
    let unknown = unattributed();
    if let Some(old) = totals.get_mut(&unknown) {
        old.sent -= sent;
        old.received -= received;
        // Clamp so the next rate is never negative.
        old.sent_at_tick = old.sent_at_tick.min(old.sent);
        old.received_at_tick = old.received_at_tick.min(old.received);
        if (old.sent, old.received) == (0, 0) {
            totals.remove(&unknown);
        }
    }
    // Rate-neutral for the owner: moved bytes are not a fresh burst.
    totals
        .entry(app.clone())
        .or_default()
        .add_moved(sent, received);

    unsaved.add((unknown, protocol, bucket), -sent, -received);
    unsaved.add((app.clone(), protocol, bucket), sent, received);
}

/// QUIC is carried over UDP: key by transport so recognising QUIC upgrades the existing flow.
fn transport_key(mut flow: FlowKey) -> FlowKey {
    if flow.protocol == Protocol::Quic {
        flow.protocol = Protocol::Udp;
    }
    flow
}

/// Latest snapshot shared between the traffic worker and the UI.
#[derive(Clone, Default)]
pub struct SharedTraffic(Arc<Mutex<TrafficSnapshot>>);

impl SharedTraffic {
    pub fn publish(&self, snapshot: TrafficSnapshot) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = snapshot;
    }
}

impl TrafficView for SharedTraffic {
    fn snapshot(&self) -> TrafficSnapshot {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::traffic::network::{Direction, ProcessOwner};

    struct Owner {
        app: Option<&'static str>,
        lookups: Cell<u32>,
    }

    fn process_owner(app: &str, pid: ProcessId) -> ProcessOwner {
        ProcessOwner {
            pid,
            app: AppName::new(app),
        }
    }

    impl SocketOwners for Owner {
        fn process_owner(&self, _: &FlowKey) -> Option<ProcessOwner> {
            self.lookups.set(self.lookups.get() + 1);
            self.app.map(|app| process_owner(app, 100))
        }
    }

    fn owner(app: Option<&'static str>) -> Owner {
        Owner {
            app,
            lookups: Cell::new(0),
        }
    }

    fn packet(at: Timestamp, direction: Direction, size: Bytes) -> Packet {
        Packet {
            at,
            flow: FlowKey {
                protocol: Protocol::Tcp,
                local: "192.168.1.10:50000".parse().unwrap(),
                remote: "1.1.1.1:443".parse().unwrap(),
            },
            direction,
            size,
        }
    }

    #[test]
    fn counts_both_directions_for_the_owning_app() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("browser")));
        tracker.process(&packet(100, Direction::Outbound, 100), &owners);
        tracker.process(&packet(101, Direction::Inbound, 250), &owners);

        let snapshot = tracker.snapshot();
        let row = &snapshot.apps[0];
        assert_eq!(
            (row.app.as_str(), row.sent, row.received, row.connections),
            ("browser", 100, 250, 1)
        );
        assert_eq!(
            tracker
                .drain_unsaved()
                .iter()
                .map(|d| (d.sent, d.received))
                .collect::<Vec<_>>(),
            [(100, 250)]
        );
    }

    #[test]
    fn rate_is_bytes_since_the_previous_tick() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("a")));
        tracker.tick(100);
        tracker.process(&packet(101, Direction::Inbound, 900), &owners);
        tracker.tick(102);
        assert_eq!(tracker.snapshot().apps[0].download_rate, 450);
    }

    #[test]
    fn inactivity_closes_connections_but_a_finished_flow_keeps_its_owner() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("a")));
        tracker.process(&packet(100, Direction::Outbound, 1), &owners);
        tracker.process(&packet(101, Direction::Inbound, 1), &owners);
        assert_eq!(
            tracker.snapshot().apps.len(),
            1,
            "late packets stay with the owning app"
        );

        tracker.tick(101 + CONNECTION_INACTIVITY);
        assert!(tracker.snapshot().connections.is_empty());
    }

    #[test]
    fn unresolved_owner_is_retried_a_limited_number_of_times() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(None));
        for at in 0..10 {
            tracker.process(&packet(at, Direction::Outbound, 1), &owners);
        }
        assert_eq!(owners.lookups.get(), MAX_OWNER_LOOKUPS);
        assert_eq!(tracker.snapshot().apps[0].app.as_str(), UNATTRIBUTED);
    }

    #[test]
    fn burst_does_not_exhaust_owner_retries_before_cache_refresh() {
        struct LateOwner(Cell<u32>);
        impl SocketOwners for LateOwner {
            fn process_owner(&self, _: &FlowKey) -> Option<ProcessOwner> {
                self.0.set(self.0.get() + 1);
                (self.0.get() == 2).then(|| process_owner("browser", 100))
            }
        }
        let mut tracker = TrafficTracker::default();
        let owners = LateOwner(Cell::new(0));
        for _ in 0..10 {
            tracker.process(&packet(100, Direction::Outbound, 1), &owners);
        }
        assert_eq!(owners.0.get(), 1);
        tracker.process(&packet(101, Direction::Inbound, 1), &owners);
        assert_eq!(owners.0.get(), 2);
        assert_eq!(
            tracker.snapshot().connections[0]
                .app
                .as_ref()
                .unwrap()
                .as_str(),
            "browser"
        );
    }

    /// Resolves to "browser" on the second lookup and later.
    struct SecondLookup(Cell<u32>);
    impl SocketOwners for SecondLookup {
        fn process_owner(&self, _: &FlowKey) -> Option<ProcessOwner> {
            self.0.set(self.0.get() + 1);
            (self.0.get() >= 2).then(|| process_owner("browser", 100))
        }
    }

    fn deltas(tracker: &mut TrafficTracker) -> Vec<(String, Bytes, Bytes)> {
        let mut deltas: Vec<_> = tracker
            .drain_unsaved()
            .into_iter()
            .map(|d| (d.app.as_str().to_owned(), d.sent, d.received))
            .collect();
        deltas.sort();
        deltas
    }

    #[test]
    fn owner_found_before_flush_moves_unknown_bytes_without_leftovers() {
        let (mut tracker, owners) = (TrafficTracker::default(), SecondLookup(Cell::new(0)));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        tracker.process(&packet(101, Direction::Inbound, 20), &owners);

        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.apps.len(), 1, "no empty (unknown) row remains");
        assert_eq!(
            (
                snapshot.apps[0].app.as_str(),
                snapshot.apps[0].sent,
                snapshot.apps[0].received
            ),
            ("browser", 10, 20)
        );
        assert_eq!(deltas(&mut tracker), [("browser".into(), 10, 20)]);
    }

    #[test]
    fn owner_found_after_flush_emits_a_signed_correction() {
        let (mut tracker, owners) = (TrafficTracker::default(), SecondLookup(Cell::new(0)));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        assert_eq!(deltas(&mut tracker), [(UNATTRIBUTED.into(), 10, 0)]);

        tracker.process(&packet(101, Direction::Inbound, 20), &owners);
        // Added to what is already stored, this leaves everything under the owner.
        assert_eq!(
            deltas(&mut tracker),
            [(UNATTRIBUTED.into(), -10, 0), ("browser".into(), 10, 20)]
        );
    }

    #[test]
    fn reassignment_never_produces_negative_or_spurious_rates() {
        let (mut tracker, owners) = (TrafficTracker::default(), SecondLookup(Cell::new(0)));
        tracker.tick(100);
        tracker.process(&packet(100, Direction::Outbound, 1000), &owners);
        tracker.tick(101);
        assert_eq!(tracker.snapshot().apps[0].upload_rate, 1000);

        tracker.process(&packet(101, Direction::Outbound, 10), &owners);
        tracker.tick(102);
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.apps.len(), 1);
        assert_eq!(snapshot.apps[0].app.as_str(), "browser");
        assert_eq!(
            snapshot.apps[0].upload_rate, 10,
            "moved bytes are not a new burst"
        );
    }

    #[test]
    fn unowned_bytes_remembered_for_reassignment_are_bounded() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(None));
        for minute in 0..(MAX_PENDING_BUCKETS as i64 * 3) {
            tracker.process(
                &packet(minute * TRAFFIC_BUCKET, Direction::Outbound, 1),
                &owners,
            );
        }
        let tracked = tracker.connections.values().next().unwrap();
        assert_eq!(tracked.pending.len(), MAX_PENDING_BUCKETS);
    }

    #[test]
    fn late_quic_detection_upgrades_the_existing_udp_flow() {
        let mut tracker = TrafficTracker::default();
        let owners = owner(Some("browser"));
        let mut first = packet(100, Direction::Outbound, 10);
        first.flow.protocol = Protocol::Udp;
        tracker.process(&first, &owners);
        let mut second = packet(101, Direction::Inbound, 20);
        second.flow.protocol = Protocol::Quic;
        tracker.process(&second, &owners);
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.connections.len(), 1);
        assert_eq!(snapshot.connections[0].flow.protocol, Protocol::Quic);
        assert_eq!(
            (
                snapshot.connections[0].sent,
                snapshot.connections[0].received
            ),
            (10, 20)
        );
        assert_eq!(owners.lookups.get(), 1);
    }

    /// Owner picked by the flow's local port: 50000 -> pid 1, 50001 -> pid 2, both "browser".
    struct ByPort;
    impl SocketOwners for ByPort {
        fn process_owner(&self, flow: &FlowKey) -> Option<ProcessOwner> {
            Some(process_owner("browser", flow.local.port() as u32 - 49_999))
        }
    }

    fn packet_on(port: u16, at: Timestamp, direction: Direction, size: Bytes) -> Packet {
        let mut packet = packet(at, direction, size);
        packet.flow.local.set_port(port);
        packet
    }

    #[test]
    fn processes_of_one_app_are_split_by_pid_while_the_app_row_aggregates() {
        let mut tracker = TrafficTracker::default();
        tracker.process(&packet_on(50000, 100, Direction::Outbound, 10), &ByPort);
        tracker.process(&packet_on(50001, 100, Direction::Inbound, 30), &ByPort);
        tracker.process(&packet_on(50001, 101, Direction::Inbound, 5), &ByPort);

        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.apps.len(), 1);
        assert_eq!((snapshot.apps[0].sent, snapshot.apps[0].received), (10, 35));
        let rows: Vec<_> = snapshot
            .processes
            .iter()
            .map(|r| (r.pid, r.sent, r.received, r.connections))
            .collect();
        assert_eq!(rows, [(2, 0, 35, 1), (1, 10, 0, 1)]);
        let pids: Vec<_> = snapshot.connections.iter().map(|c| c.pid).collect();
        assert!(pids.contains(&Some(1)) && pids.contains(&Some(2)));
    }

    #[test]
    fn same_pid_with_a_different_executable_is_a_different_process() {
        struct Reused(Cell<u32>);
        impl SocketOwners for Reused {
            fn process_owner(&self, _: &FlowKey) -> Option<ProcessOwner> {
                self.0.set(self.0.get() + 1);
                Some(process_owner(
                    if self.0.get() == 1 { "old" } else { "new" },
                    7,
                ))
            }
        }
        let mut tracker = TrafficTracker::default();
        let owners = Reused(Cell::new(0));
        tracker.process(&packet_on(50000, 100, Direction::Outbound, 1), &owners);
        tracker.process(&packet_on(50001, 100, Direction::Outbound, 1), &owners);
        assert_eq!(tracker.snapshot().processes.len(), 2);
    }

    #[test]
    fn late_owner_moves_pending_bytes_into_the_process_without_a_rate_burst() {
        let (mut tracker, owners) = (TrafficTracker::default(), SecondLookup(Cell::new(0)));
        tracker.tick(100);
        tracker.process(&packet(100, Direction::Outbound, 1000), &owners);
        tracker.process(&packet(101, Direction::Outbound, 10), &owners);
        tracker.tick(102);
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.processes.len(), 1);
        let row = &snapshot.processes[0];
        assert_eq!((row.pid, row.sent, row.upload_rate), (100, 1010, 5));
        assert_eq!(row.sent, snapshot.apps[0].sent);
    }

    #[test]
    fn unowned_traffic_has_no_process_and_closed_processes_are_dropped() {
        let mut tracker = TrafficTracker::default();
        tracker.process(&packet(100, Direction::Outbound, 1), &owner(None));
        assert!(tracker.snapshot().processes.is_empty());

        tracker.process(&packet_on(50001, 100, Direction::Outbound, 1), &ByPort);
        assert_eq!(tracker.snapshot().processes.len(), 1);
        tracker.tick(100 + CONNECTION_INACTIVITY);
        assert!(tracker.snapshot().processes.is_empty());
        assert_eq!(tracker.snapshot().apps.len(), 2, "app totals are kept");
    }

    fn records(tracker: &mut TrafficTracker) -> Vec<ConnectionRecord> {
        tracker.drain_connections()
    }

    #[test]
    fn open_connection_is_written_only_when_it_changed() {
        let (mut tracker, owners) = (TrafficTracker::with_run(7), owner(Some("browser")));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        tracker.process(&packet(101, Direction::Inbound, 20), &owners);
        let saved = records(&mut tracker);
        assert_eq!(saved.len(), 1);
        let record = &saved[0];
        assert_eq!(
            (record.run, record.seq, record.start, record.end),
            (7, 1, 100, 101)
        );
        assert_eq!(
            (record.app.as_ref().map(AppName::as_str), record.pid),
            (Some("browser"), Some(100))
        );
        assert_eq!((record.sent, record.received), (10, 20));

        assert!(records(&mut tracker).is_empty(), "nothing changed");
        tracker.process(&packet(102, Direction::Outbound, 5), &owners);
        let saved = records(&mut tracker);
        assert_eq!((saved[0].seq, saved[0].sent, saved[0].end), (1, 15, 102));
    }

    #[test]
    fn finished_connection_is_flushed_once_with_final_totals_and_returns_as_a_new_one() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("a")));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        tracker.tick(100 + CONNECTION_INACTIVITY);
        let saved = records(&mut tracker);
        assert_eq!(saved.len(), 1);
        assert_eq!((saved[0].sent, saved[0].end), (10, 100));
        tracker.tick(200 + CONNECTION_INACTIVITY);
        assert!(
            records(&mut tracker).is_empty(),
            "completed rows are not repeated"
        );

        tracker.process(&packet(300, Direction::Outbound, 1), &owners);
        assert_eq!(
            records(&mut tracker)[0].seq,
            2,
            "a returning flow is a new session"
        );
    }

    #[test]
    fn already_flushed_connection_is_not_rewritten_when_it_completes() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("a")));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        assert_eq!(records(&mut tracker).len(), 1);
        tracker.tick(100 + CONNECTION_INACTIVITY);
        assert!(records(&mut tracker).is_empty());
    }

    #[test]
    fn failed_write_is_retried_and_keeps_newer_data() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("a")));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        let failed = records(&mut tracker);
        tracker.requeue_connections(failed.clone());
        assert_eq!(records(&mut tracker), failed);

        tracker.requeue_connections(failed.clone());
        tracker.process(&packet(101, Direction::Outbound, 5), &owners);
        let retried = records(&mut tracker);
        assert_eq!(retried.len(), 1);
        assert_eq!(retried[0].sent, 15, "stale failed copy must not win");
        // A requeued copy never overwrites a newer queued record either.
        tracker.process(&packet(102, Direction::Outbound, 1), &owners);
        tracker.tick(102);
        tracker.requeue_connections(retried);
        assert_eq!(records(&mut tracker)[0].sent, 16);
    }

    #[test]
    fn late_owner_updates_the_stored_connection_record() {
        let (mut tracker, owners) = (TrafficTracker::default(), SecondLookup(Cell::new(0)));
        tracker.process(&packet(100, Direction::Outbound, 10), &owners);
        let first = records(&mut tracker);
        assert_eq!((first[0].app.clone(), first[0].pid), (None, None));

        tracker.process(&packet(101, Direction::Inbound, 20), &owners);
        let second = records(&mut tracker);
        assert_eq!(second[0].seq, first[0].seq, "same row, upgraded in place");
        assert_eq!(second[0].app, Some(AppName::new("browser")));
        assert_eq!(
            (second[0].pid, second[0].sent, second[0].received),
            (Some(100), 10, 20)
        );
    }

    #[test]
    fn queued_connection_records_are_bounded_while_storage_is_down() {
        let mut tracker = TrafficTracker::default();
        let owners = owner(Some("a"));
        for port in 0..(MAX_PENDING_CONNECTION_RECORDS as u16 + 50) {
            tracker.process(
                &packet_on(10_000 + port, 100, Direction::Outbound, 1),
                &owners,
            );
            if port % 1_000 == 0 {
                let failed = records(&mut tracker);
                tracker.requeue_connections(failed);
            }
        }
        tracker.tick(100 + CONNECTION_INACTIVITY);
        assert!(tracker.snapshot().history_warning.is_some());
        let saved = records(&mut tracker);
        assert_eq!(saved.len(), MAX_PENDING_CONNECTION_RECORDS);
        assert_eq!(
            saved.last().unwrap().seq,
            MAX_PENDING_CONNECTION_RECORDS as i64 + 50
        );
    }
}
