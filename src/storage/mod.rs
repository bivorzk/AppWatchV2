//! Data access layer: the only module that knows SQLite. Everything else depends on the
//! repository traits in `common::ports`, which `SqliteStore` implements.
mod inspector;
mod requests;
mod schema;
mod sessions;
mod stats;
mod traffic;

use std::{path::Path, time::Duration};

use rusqlite::Connection;

use crate::common::error::{Error, Result};

/// Wait this long for another connection's write lock before failing.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Storage(error.to_string())
    }
}

/// SQLite-backed store. The monitor, the UI and the request history each open their own
/// connection to the same file.
pub struct SqliteStore {
    connection: Connection,
}

impl SqliteStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> Result<Self> {
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL; -- WAL stays consistent; a power cut loses only the last moments",
        )?;
        connection.execute_batch(schema::SCHEMA)?;
        Ok(Self { connection })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        common::{
            domain::AppName,
            ports::{RunRepository, SessionRepository, StatsRepository, TrafficRepository},
        },
        traffic::{TrafficDelta, network::AppTraffic},
    };

    #[test]
    fn aggregates_sessions_per_app() {
        let mut store = SqliteStore::in_memory().unwrap();
        let app = AppName::new("game");
        for (start, end, active) in [(0, 100, 90), (200, 500, 250)] {
            let id = store.open_session(&app, start).unwrap();
            store.update_session(id, end, active).unwrap();
        }

        let run = store.open_run(&app, 0).unwrap();
        store.update_run(run, 1_000).unwrap();
        let background = store.open_run(&AppName::new("tray"), 10).unwrap();
        store.update_run(background, 20).unwrap();

        let stats = store.app_stats().unwrap();
        assert_eq!(stats.len(), 2);
        assert_eq!(
            (
                stats[0].active_seconds,
                stats[0].running_seconds,
                stats[0].session_count,
                stats[0].longest_session,
                stats[0].last_used
            ),
            (340, 1_000, 2, 300, 500)
        );
        assert_eq!(
            (
                stats[1].app.as_str(),
                stats[1].running_seconds,
                stats[1].last_used
            ),
            ("tray", 10, 20)
        );
        assert_eq!(store.sessions_since(300).unwrap().len(), 1);
        // "game" ran 0..1000, "tray" 10..20: clip to 500..2000 and 15..18.
        assert_eq!(
            store.running_between(500, 2_000).unwrap(),
            [(app.clone(), 500)]
        );
        let mut tray = store.running_between(15, 18).unwrap();
        tray.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        assert_eq!(tray, [(app.clone(), 3), (AppName::new("tray"), 3)]);
        assert!(store.running_between(1_000, 2_000).unwrap().is_empty());

        let delta = |sent, received| TrafficDelta {
            app: app.clone(),
            protocol: crate::traffic::network::Protocol::Tcp,
            bucket: 0,
            sent,
            received,
        };
        store.add_traffic(&[delta(10, 20)]).unwrap();
        store.add_traffic(&[delta(1, 2)]).unwrap();
        assert_eq!(
            store.traffic_totals().unwrap(),
            [AppTraffic {
                app,
                sent: 11,
                received: 22
            }]
        );
    }
}
