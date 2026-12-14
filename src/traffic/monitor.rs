use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::RecvTimeoutError,
    },
    thread,
    time::Duration,
};

use crate::{
    common::config::{TRAFFIC_FLUSH_INTERVAL, TRAFFIC_WAIT},
    common::ports::{Clock, PacketSource, SocketOwners, TrafficRepository},
    traffic::{SharedTraffic, TrafficTracker},
};

/// Bound shutdown work even if capture continues producing packets while the UI exits.
const MAX_SHUTDOWN_DRAIN: usize = 65_536;

/// Drains captured packets into the tracker, publishes live snapshots and stores history.
pub struct TrafficMonitor<R> {
    source: Box<dyn PacketSource + Send>,
    owners: Box<dyn SocketOwners + Send>,
    clock: Box<dyn Clock + Send>,
    repository: R,
    shared: SharedTraffic,
    tracker: TrafficTracker,
    storage_error: Option<String>,
    stop: Arc<AtomicBool>,
}

pub struct TrafficWorker {
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
}

impl TrafficWorker {
    /// Ask the worker to flush its pending data before the application exits.
    pub fn stop_and_join(self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.thread.join();
    }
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
            tracker: TrafficTracker::with_run(new_run_id()),
            storage_error: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn spawn(mut self) -> TrafficWorker {
        let stop = self.stop.clone();
        let thread = thread::spawn(move || self.run());
        TrafficWorker { stop, thread }
    }

    fn run(&mut self) {
        let mut last_tick = self.clock.now();
        let mut last_flush = last_tick;
        while !self.stop.load(Ordering::Acquire) {
            match self.source.recv_timeout(TRAFFIC_WAIT) {
                Ok(packet) => self.tracker.process(&packet, &*self.owners),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let now = self.clock.now();
            if now > last_tick {
                last_tick = now;
                self.tracker.tick(now);
                let mut snapshot = self.tracker.snapshot();
                if let Some(error) = &self.storage_error {
                    snapshot.history_warning = Some(match snapshot.history_warning {
                        Some(warning) => format!("{error} {warning}"),
                        None => error.clone(),
                    });
                }
                self.shared.publish(snapshot);
            }
            if now - last_flush >= TRAFFIC_FLUSH_INTERVAL {
                last_flush = now;
                self.flush();
            }
        }
        // Consume packets already queued before flushing, but do not wait for new traffic.
        if self.stop.load(Ordering::Acquire) {
            for _ in 0..MAX_SHUTDOWN_DRAIN {
                match self.source.recv_timeout(Duration::ZERO) {
                    Ok(packet) => self.tracker.process(&packet, &*self.owners),
                    Err(_) => break,
                }
            }
        }
        self.flush();
        let mut snapshot = self.tracker.snapshot();
        if let Some(error) = &self.storage_error {
            snapshot.history_warning = Some(match snapshot.history_warning {
                Some(warning) => format!("{error} {warning}"),
                None => error.clone(),
            });
        }
        snapshot.error = Some("Packet capture stopped.".into());
        self.shared.publish(snapshot);
    }

    fn flush(&mut self) {
        let mut failure = None;
        let deltas = self.tracker.drain_unsaved();
        if let Err(error) = self.repository.add_traffic(&deltas) {
            eprintln!("saving traffic failed: {error}");
            failure = Some(format!("Could not save traffic history; retrying: {error}"));
            self.tracker.requeue(deltas);
        }
        let records = self.tracker.drain_connections();
        if let Err(error) = self.repository.save_connections(&records) {
            eprintln!("saving connections failed: {error}");
            failure = Some(format!(
                "Could not save connection history; retrying: {error}"
            ));
            self.tracker.requeue_connections(records);
        }
        self.storage_error = failure;
    }
}

/// Nanoseconds since the Unix epoch: distinct for every program start.
fn new_run_id() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        common::domain::AppName,
        common::error::Result,
        traffic::network::{Direction, FlowKey, Packet, ProcessOwner, Protocol},
        traffic::{ConnectionRecord, TrafficDelta},
    };
    use std::{
        sync::{Mutex, mpsc},
        time::Duration,
    };

    struct Source {
        packets: Mutex<std::collections::VecDeque<Packet>>,
        sent: Mutex<Option<mpsc::SyncSender<()>>>,
    }
    impl PacketSource for Source {
        fn recv_timeout(&self, _: Duration) -> std::result::Result<Packet, RecvTimeoutError> {
            if let Some(packet) = self.packets.lock().unwrap().pop_front() {
                if let Some(sent) = self.sent.lock().unwrap().take() {
                    sent.send(()).unwrap();
                }
                Ok(packet)
            } else {
                std::thread::sleep(Duration::from_millis(1));
                Err(RecvTimeoutError::Timeout)
            }
        }
    }
    struct Owners;
    impl SocketOwners for Owners {
        fn process_owner(&self, _: &FlowKey) -> Option<ProcessOwner> {
            Some(ProcessOwner {
                pid: 1,
                app: AppName::new("test"),
            })
        }
    }
    struct FixedClock;
    impl Clock for FixedClock {
        fn now(&self) -> i64 {
            100
        }
    }
    #[derive(Clone, Default)]
    struct Store(Arc<Mutex<(Vec<TrafficDelta>, Vec<ConnectionRecord>)>>);
    impl TrafficRepository for Store {
        fn add_traffic(&mut self, deltas: &[TrafficDelta]) -> Result<()> {
            self.0.lock().unwrap().0.extend_from_slice(deltas);
            Ok(())
        }
        fn save_connections(&mut self, records: &[ConnectionRecord]) -> Result<()> {
            self.0.lock().unwrap().1.extend_from_slice(records);
            Ok(())
        }
    }

    #[test]
    fn stopping_worker_flushes_pending_traffic_and_connections() {
        let (sent, received) = mpsc::sync_channel(0);
        let packet = Packet {
            at: 100,
            flow: FlowKey {
                protocol: Protocol::Tcp,
                local: "127.0.0.1:50000".parse().unwrap(),
                remote: "1.1.1.1:443".parse().unwrap(),
            },
            direction: Direction::Outbound,
            size: 42,
        };
        let mut queued = packet.clone();
        queued.size = 8;
        let source = Source {
            packets: Mutex::new([packet, queued].into()),
            sent: Mutex::new(Some(sent)),
        };
        let store = Store::default();
        let worker = TrafficMonitor::new(
            source,
            Owners,
            FixedClock,
            store.clone(),
            SharedTraffic::default(),
        )
        .spawn();
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.stop_and_join();
        let saved = store.0.lock().unwrap();
        assert_eq!(saved.0.iter().map(|d| d.sent).sum::<i64>(), 50);
        assert_eq!(saved.1.iter().map(|r| r.sent).sum::<i64>(), 50);
    }
}
