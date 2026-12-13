//! Bounded background persistence of request metadata; headers and bodies stay in memory.
use std::{
    path::PathBuf,
    sync::mpsc::{self, SyncSender, TrySendError},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, params};

#[derive(Clone, Debug)]
pub struct Metadata {
    pub id: u64,
    pub at: i64,
    pub process: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub duration_ms: Option<u64>,
    pub fingerprint: Option<String>,
}

#[derive(Clone)]
pub struct History(SyncSender<Metadata>);

impl History {
    pub fn start(path: PathBuf, on_error: impl Fn(String) + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<Metadata>(1024);
        let session = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        thread::spawn(move || {
            let result = (|| -> rusqlite::Result<()> {
                let db = Connection::open(path)?;
                db.busy_timeout(std::time::Duration::from_secs(5))?;
                db.execute_batch(
                    "CREATE TABLE IF NOT EXISTS inspected_requests (
                    session TEXT NOT NULL, request_id INTEGER NOT NULL, started_at INTEGER NOT NULL,
                    process TEXT NOT NULL, method TEXT NOT NULL, url TEXT NOT NULL,
                    status INTEGER, duration_ms INTEGER, fingerprint TEXT,
                    PRIMARY KEY (session, request_id)
                );",
                )?;
                for entry in receiver {
                    if let Err(error) = save(&db, &session, &entry) {
                        on_error(format!("Could not save request history: {error}"));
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

    pub fn record(&self, entry: Metadata) -> Result<(), &'static str> {
        self.0.try_send(entry).map_err(|error| match error {
            TrySendError::Full(_) => "Request history is busy; a record was not saved.",
            TrySendError::Disconnected(_) => "Request history is unavailable.",
        })
    }
}

fn save(db: &Connection, session: &str, item: &Metadata) -> rusqlite::Result<()> {
    db.execute("INSERT INTO inspected_requests (session, request_id, started_at, process, method, url, status, duration_ms, fingerprint)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(session, request_id) DO UPDATE SET status=excluded.status, duration_ms=excluded.duration_ms, fingerprint=excluded.fingerprint",
        params![session, item.id as i64, item.at, item.process, item.method, item.url, item.status, item.duration_ms.map(|v| v.min(i64::MAX as u64) as i64), item.fingerprint])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_updates_request_metadata() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE inspected_requests (session TEXT, request_id INTEGER, started_at INTEGER, process TEXT, method TEXT, url TEXT, status INTEGER, duration_ms INTEGER, fingerprint TEXT, PRIMARY KEY(session, request_id));").unwrap();
        let mut item = Metadata {
            id: 1,
            at: 10,
            process: "browser".into(),
            method: "GET".into(),
            url: "https://example.test/".into(),
            status: None,
            duration_ms: None,
            fingerprint: None,
        };
        save(&db, "session", &item).unwrap();
        item.status = Some(200);
        item.duration_ms = Some(35);
        save(&db, "session", &item).unwrap();
        let row: (i64, i64, i64) = db
            .query_row(
                "SELECT count(*), status, duration_ms FROM inspected_requests",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (1, 200, 35));
    }
}
