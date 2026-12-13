use std::{
    cmp::Reverse,
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use crate::{
    config::{CONNECTION_INACTIVITY, MAX_LISTED_CONNECTIONS, MAX_OWNER_LOOKUPS, TRAFFIC_BUCKET},
    domain::AppName,
    network::{Bytes, Connection, Direction, Packet, Protocol},
    ports::{SocketOwners, TrafficView},
    units::Timestamp,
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

#[derive(Clone, Debug)]
pub struct AppTrafficRow {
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
    pub connections: Vec<Connection>,
    pub error: Option<String>,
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

/// Most (protocol, bucket) groups of unowned bytes a flow remembers for later reassignment.
/// Bytes beyond this cap remain unattributed.
const MAX_PENDING_BUCKETS: usize = 8;

struct TrackedConnection {
    connection: Connection,
    owner_lookups: u32,
    last_owner_lookup: Option<Timestamp>,
    /// Bytes counted as "(unknown)" so far, aggregated so they can move to the owner once found.
    pending: HashMap<(Protocol, Timestamp), (Bytes, Bytes)>,
}

/// Moves already-counted "(unknown)" bytes to `app` in live totals and the unsaved queue.
/// The queue is signed: if the unknown part was already flushed, the net delta is a correction.
fn reassign(
    totals: &mut HashMap<AppName, AppTotals>,
    unsaved: &mut HashMap<(AppName, Protocol, Timestamp), (Bytes, Bytes)>,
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
    let new = totals.entry(app.clone()).or_default();
    new.sent += sent;
    new.received += received;
    new.sent_at_tick += sent;
    new.received_at_tick += received;

    for (key_app, sign) in [(unknown, -1), (app.clone(), 1)] {
        let key = (key_app, protocol, bucket);
        let entry = unsaved.entry(key.clone()).or_default();
        entry.0 += sign * sent;
        entry.1 += sign * received;
        if *entry == (0, 0) {
            unsaved.remove(&key);
        }
    }
}

/// Attributes packets to apps and keeps live totals, rates and open connections.
#[derive(Default)]
pub struct TrafficTracker {
    connections: HashMap<crate::network::FlowKey, TrackedConnection>,
    totals: HashMap<AppName, AppTotals>,
    unsaved: HashMap<(AppName, Protocol, Timestamp), (Bytes, Bytes)>,
    last_tick: Option<Timestamp>,
}

impl TrafficTracker {
    pub fn process(&mut self, packet: &Packet, owners: &dyn SocketOwners) {
        // QUIC is carried over UDP: its detection may arrive after earlier UDP packets.
        // Key by transport so recognising QUIC upgrades the existing flow.
        let mut transport_key = packet.flow;
        if transport_key.protocol == Protocol::Quic {
            transport_key.protocol = Protocol::Udp;
        }
        let tracked = self
            .connections
            .entry(transport_key)
            .or_insert_with(|| TrackedConnection {
                connection: Connection {
                    app: None,
                    flow: packet.flow,
                    sent: 0,
                    received: 0,
                    last_seen: packet.at,
                },
                owner_lookups: 0,
                last_owner_lookup: None,
                pending: HashMap::new(),
            });
        if packet.flow.protocol == Protocol::Quic {
            tracked.connection.flow.protocol = Protocol::Quic;
        }
        // Packet bursts must not exhaust retries against the same cached socket table.
        if tracked.connection.app.is_none()
            && tracked.owner_lookups < MAX_OWNER_LOOKUPS
            && tracked
                .last_owner_lookup
                .is_none_or(|last| packet.at > last)
        {
            tracked.owner_lookups += 1;
            tracked.last_owner_lookup = Some(packet.at);
            tracked.connection.app = owners.owner(&packet.flow);
        }

        // The owner may have just resolved: hand earlier "(unknown)" bytes over to it.
        if let Some(owner) = &tracked.connection.app {
            for (key, bytes) in tracked.pending.drain() {
                reassign(&mut self.totals, &mut self.unsaved, owner, key, bytes);
            }
        }

        let (sent, received) = match packet.direction {
            Direction::Outbound => (packet.size, 0),
            Direction::Inbound => (0, packet.size),
        };
        let bucket = packet.at - packet.at.rem_euclid(TRAFFIC_BUCKET);
        let connection = &mut tracked.connection;
        connection.last_seen = packet.at;
        connection.sent += sent;
        connection.received += received;
        if connection.app.is_none() {
            let key = (packet.flow.protocol, bucket);
            if tracked.pending.contains_key(&key) || tracked.pending.len() < MAX_PENDING_BUCKETS {
                let pending = tracked.pending.entry(key).or_default();
                pending.0 += sent;
                pending.1 += received;
            }
        }
        let app = connection.app.clone().unwrap_or_else(unattributed);

        let totals = self.totals.entry(app.clone()).or_default();
        totals.sent += sent;
        totals.received += received;

        let unsaved = self
            .unsaved
            .entry((app, packet.flow.protocol, bucket))
            .or_default();
        unsaved.0 += sent;
        unsaved.1 += received;
        if packet.ends_flow {
            self.connections.remove(&transport_key);
        }
    }

    /// Drops idle connections and recomputes per-app rates since the previous tick.
    pub fn tick(&mut self, now: Timestamp) {
        self.connections.retain(|_, tracked| now - tracked.connection.last_seen < CONNECTION_INACTIVITY);
        let elapsed = self.last_tick.replace(now).map_or(1, |previous| (now - previous).max(1));
        for totals in self.totals.values_mut() {
            totals.upload_rate = (totals.sent - totals.sent_at_tick) / elapsed;
            totals.download_rate = (totals.received - totals.received_at_tick) / elapsed;
            totals.sent_at_tick = totals.sent;
            totals.received_at_tick = totals.received;
        }
    }

    pub fn snapshot(&self) -> TrafficSnapshot {
        let mut open: HashMap<AppName, usize> = HashMap::new();
        for tracked in self.connections.values() {
            *open.entry(tracked.connection.app.clone().unwrap_or_else(unattributed)).or_default() += 1;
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
        apps.sort_by_key(|row| Reverse((row.upload_rate + row.download_rate, row.sent + row.received)));

        let mut connections: Vec<_> = self.connections.values().map(|tracked| tracked.connection.clone()).collect();
        connections.sort_by_key(|connection| Reverse(connection.last_seen));
        connections.truncate(MAX_LISTED_CONNECTIONS);
        TrafficSnapshot { apps, connections, error: None }
    }

    /// Takes the traffic not yet written to storage.
    pub fn drain_unsaved(&mut self) -> Vec<TrafficDelta> {
        self.unsaved
            .drain()
            .map(|((app, protocol, bucket), (sent, received))| TrafficDelta { app, protocol, bucket, sent, received })
            .collect()
    }

    /// Puts back deltas whose write failed so they are retried on the next flush.
    pub fn requeue(&mut self, deltas: Vec<TrafficDelta>) {
        for delta in deltas {
            let unsaved = self.unsaved.entry((delta.app, delta.protocol, delta.bucket)).or_default();
            unsaved.0 += delta.sent;
            unsaved.1 += delta.received;
        }
    }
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
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::network::FlowKey;

    struct Owner {
        app: Option<&'static str>,
        lookups: Cell<u32>,
    }

    impl SocketOwners for Owner {
        fn owner(&self, _: &FlowKey) -> Option<AppName> {
            self.lookups.set(self.lookups.get() + 1);
            self.app.map(AppName::new)
        }
    }

    fn owner(app: Option<&'static str>) -> Owner {
        Owner { app, lookups: Cell::new(0) }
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
            ends_flow: false,
        }
    }

    #[test]
    fn counts_both_directions_for_the_owning_app() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("browser")));
        tracker.process(&packet(100, Direction::Outbound, 100), &owners);
        tracker.process(&packet(101, Direction::Inbound, 250), &owners);

        let snapshot = tracker.snapshot();
        let row = &snapshot.apps[0];
        assert_eq!((row.app.as_str(), row.sent, row.received, row.connections), ("browser", 100, 250, 1));
        assert_eq!(tracker.drain_unsaved().iter().map(|d| (d.sent, d.received)).collect::<Vec<_>>(), [(100, 250)]);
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
    fn fin_and_inactivity_close_connections() {
        let (mut tracker, owners) = (TrafficTracker::default(), owner(Some("a")));
        let mut closing = packet(100, Direction::Outbound, 1);
        closing.ends_flow = true;
        tracker.process(&closing, &owners);
        assert!(tracker.snapshot().connections.is_empty());

        tracker.process(&packet(100, Direction::Outbound, 1), &owners);
        tracker.tick(100 + CONNECTION_INACTIVITY);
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
            fn owner(&self, _: &FlowKey) -> Option<AppName> {
                self.0.set(self.0.get() + 1);
                (self.0.get() == 2).then(|| AppName::new("browser"))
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
        fn owner(&self, _: &FlowKey) -> Option<AppName> {
            self.0.set(self.0.get() + 1);
            (self.0.get() >= 2).then(|| AppName::new("browser"))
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
}
