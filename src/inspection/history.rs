//! Bounded background persistence of request metadata; headers and bodies stay in memory.
use std::{
    sync::mpsc::{self, SyncSender, TrySendError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::common::{
    domain::RequestMetadata,
    ports::RequestStoreFactory,
};

#[derive(Clone)]
pub struct History(SyncSender<Message>);

enum Message {
    Record(RequestMetadata),
    Flush(SyncSender<bool>),
}

impl History {
    pub fn start(open: RequestStoreFactory, on_error: impl Fn(String) + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<Message>(1024);
        let session = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        thread::spawn(move || {
            let result = (|| -> crate::common::error::Result<()> {
                let mut store = open()?;
                let mut failed = false;
                for message in receiver {
                    match message {
                        Message::Record(entry) => {
                            if let Err(error) = store.save_request(&session, &entry) {
                                failed = true;
                                on_error(format!("Could not save request history: {error}"));
                            }
                        }
                        Message::Flush(reply) => {
                            let _ = reply.send(!failed);
                            failed = false;
                        }
                    }
                }
                Ok(())
            })();
            if let Err(error) = result {
                on_error(format!("Could not open request history: {error}"));
            }
        });
        Self(sender)
    }

    pub fn record(&self, entry: RequestMetadata) -> Result<(), &'static str> {
        self.0
            .try_send(Message::Record(entry))
            .map_err(|error| match error {
                TrySendError::Full(_) => "Request history is busy; a record was not saved.",
                TrySendError::Disconnected(_) => "Request history is unavailable.",
            })
    }

    /// Wait briefly for already queued records to reach SQLite.
    pub fn flush(&self, timeout: Duration) -> Result<(), &'static str> {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.0
            .try_send(Message::Flush(sender))
            .map_err(|_| "Request history could not be flushed.")?;
        let saved = receiver
            .recv_timeout(timeout)
            .map_err(|_| "Request history flush timed out.")?;
        if saved { Ok(()) } else { Err("Some request history could not be saved.") }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use super::*;
    use crate::common::{
        error::{Error, Result},
        ports::RequestRepository,
    };

    #[derive(Clone, Default)]
    struct Saved(Arc<Mutex<Vec<(String, u64)>>>);

    impl RequestRepository for Saved {
        fn save_request(&mut self, session: &str, item: &RequestMetadata) -> Result<()> {
            self.0.lock().unwrap().push((session.to_owned(), item.id));
            Ok(())
        }

        fn recent_requests(&mut self, _: usize) -> Result<Vec<RequestMetadata>> {
            Ok(Vec::new())
        }
    }

    fn request(id: u64) -> RequestMetadata {
        RequestMetadata {
            id,
            at: 10,
            process: "browser".into(),
            method: "GET".into(),
            url: "https://example.test/".into(),
            status: Some(200),
            duration_ms: None,
            fingerprint: None,
        }
    }

    #[test]
    fn flush_waits_for_queued_records() {
        let saved = Saved::default();
        let repository = saved.clone();
        let history = History::start(
            Arc::new(move || Ok(Box::new(repository.clone()) as Box<dyn RequestRepository>)),
            |_| {},
        );
        history.record(request(1)).unwrap();
        history.record(request(2)).unwrap();
        history.flush(Duration::from_secs(5)).unwrap();
        let saved = saved.0.lock().unwrap();
        assert_eq!(saved.iter().map(|(_, id)| *id).collect::<Vec<_>>(), [1, 2]);
        assert!(saved.iter().all(|(session, _)| session == &saved[0].0));
    }

    #[test]
    fn a_store_that_cannot_open_is_reported() {
        let (sender, receiver) = mpsc::channel();
        let _history = History::start(
            Arc::new(|| Err(Error::Capture("no database".into()))),
            move |message| {
                let _ = sender.send(message);
            },
        );
        let message = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(message.starts_with("Could not open request history"));
    }
}
