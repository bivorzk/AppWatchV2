use std::{sync::mpsc::RecvTimeoutError, thread};

use crate::{
    config::{TRAFFIC_FLUSH_INTERVAL, TRAFFIC_WAIT},
    ports::{Clock, PacketSource, SocketOwners, TrafficRepository},
    traffic::{SharedTraffic, TrafficTracker},
};

/// Drains captured packets into the tracker, publishes live snapshots and stores history.
pub struct TrafficMonitor<R> {
    source: Box<dyn PacketSource + Send>,
    owners: Box<dyn SocketOwners + Send>,
    clock: Box<dyn Clock + Send>,
    repository: R,
    shared: SharedTraffic,
    tracker: TrafficTracker,
}

impl<R: TrafficRepository + Send + 'static> TrafficMonitor<R> {
    pub fn new(
        source: impl PacketSource + Send + 'static,
        owners: impl SocketOwners + Send + 'static,
        clock: impl Clock + Send + 'static,
        repository: R,
        shared: SharedTraffic,
    ) -> Self {
        Self {
            source: Box::new(source),
            owners: Box::new(owners),
            clock: Box::new(clock),
            repository,
            shared,
            tracker: TrafficTracker::default(),
        }
    }

    pub fn spawn(mut self) -> thread::JoinHandle<()> {
        thread::spawn(move || self.run())
    }

    fn run(&mut self) {
        let mut last_tick = self.clock.now();
        let mut last_flush = last_tick;
        loop {
            match self.source.recv_timeout(TRAFFIC_WAIT) {
                Ok(packet) => self.tracker.process(&packet, &*self.owners),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let now = self.clock.now();
            if now > last_tick {
                last_tick = now;
                self.tracker.tick(now);
                self.shared.publish(self.tracker.snapshot());
            }
            if now - last_flush >= TRAFFIC_FLUSH_INTERVAL {
                last_flush = now;
                self.flush();
            }
        }
        self.flush();
        let mut snapshot = self.tracker.snapshot();
        snapshot.error = Some("Packet capture stopped.".into());
        self.shared.publish(snapshot);
    }

    fn flush(&mut self) {
        let deltas = self.tracker.drain_unsaved();
        if let Err(error) = self.repository.add_traffic(&deltas) {
            eprintln!("saving traffic failed: {error}");
            self.tracker.requeue(deltas);
        }
    }
}
