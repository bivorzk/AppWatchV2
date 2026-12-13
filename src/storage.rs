use std::{path::Path, time::Duration};

use rusqlite::{Connection, params};

use crate::{
    domain::{AppName, AppStats, Session, SessionId},
    error::Result,
    network::AppTraffic,
    ports::{RunRepository, SessionRepository, StatsRepository, TrafficRepository},
    traffic::TrafficDelta,
    units::{Seconds, Timestamp},
};

/// Wait this long for another connection's write lock before failing.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// SQLite-backed store. The monitor and the UI each open their own connection to the same file.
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
             CREATE TABLE IF NOT EXISTS sessions (
                id INTEGER PRIMARY KEY,
                app TEXT NOT NULL,
                start_ts INTEGER NOT NULL,
                end_ts INTEGER NOT NULL,
                active_seconds INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS sessions_by_end ON sessions (end_ts);
             CREATE TABLE IF NOT EXISTS runs (
                id INTEGER PRIMARY KEY,
                app TEXT NOT NULL,
                start_ts INTEGER NOT NULL,
                end_ts INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS traffic (
                app TEXT NOT NULL,
                protocol TEXT NOT NULL,
                bucket_ts INTEGER NOT NULL,
                sent INTEGER NOT NULL,
                received INTEGER NOT NULL,
                PRIMARY KEY (app, protocol, bucket_ts)
             );",
        )?;
        Ok(Self { connection })
    }
}

impl SessionRepository for SqliteStore {
    fn open_session(&mut self, app: &AppName, start: Timestamp) -> Result<SessionId> {
        self.connection.execute(
            "INSERT INTO sessions (app, start_ts, end_ts) VALUES (?1, ?2, ?2)",
            params![app.as_str(), start],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    fn update_session(&mut self, id: SessionId, end: Timestamp, active_seconds: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE sessions SET end_ts = ?2, active_seconds = ?3 WHERE id = ?1",
            params![id, end, active_seconds],
        )?;
        Ok(())
    }
}

impl RunRepository for SqliteStore {
    fn open_run(&mut self, app: &AppName, start: Timestamp) -> Result<SessionId> {
        self.connection.execute(
            "INSERT INTO runs (app, start_ts, end_ts) VALUES (?1, ?2, ?2)",
            params![app.as_str(), start],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    fn update_run(&mut self, id: SessionId, end: Timestamp) -> Result<()> {
        self.connection.execute("UPDATE runs SET end_ts = ?2 WHERE id = ?1", params![id, end])?;
        Ok(())
    }
}

impl TrafficRepository for SqliteStore {
    fn add_traffic(&mut self, deltas: &[TrafficDelta]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        {
            let mut upsert = transaction.prepare(
                "INSERT INTO traffic (app, protocol, bucket_ts, sent, received) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (app, protocol, bucket_ts) DO UPDATE SET
                    sent = sent + excluded.sent, received = received + excluded.received",
            )?;
            for delta in deltas {
                upsert.execute(params![
                    delta.app.as_str(),
                    delta.protocol.label(),
                    delta.bucket,
                    delta.sent,
                    delta.received
                ])?;
            }
        }
        Ok(transaction.commit()?)
    }
}

impl StatsRepository for SqliteStore {
    fn traffic_totals(&self) -> Result<Vec<AppTraffic>> {
        let mut statement = self.connection.prepare(
            "SELECT app, SUM(sent), SUM(received) FROM traffic
             GROUP BY app ORDER BY SUM(sent) + SUM(received) DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(AppTraffic { app: AppName::new(row.get::<_, String>(0)?), sent: row.get(1)?, received: row.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn app_stats(&self) -> Result<Vec<AppStats>> {
        let mut statement = self.connection.prepare(
            "SELECT a.app,
                    COALESCE(s.active, 0), COALESCE(r.running, 0),
                    COALESCE(s.count, 0), COALESCE(s.longest, 0),
                    COALESCE(s.last_used, r.last_used)
             FROM (SELECT app FROM sessions UNION SELECT app FROM runs) a
             LEFT JOIN (SELECT app, SUM(active_seconds) AS active, COUNT(*) AS count,
                               MAX(end_ts - start_ts) AS longest, MAX(end_ts) AS last_used
                        FROM sessions GROUP BY app) s ON s.app = a.app
             LEFT JOIN (SELECT app, SUM(end_ts - start_ts) AS running, MAX(end_ts) AS last_used
                        FROM runs GROUP BY app) r ON r.app = a.app
             ORDER BY COALESCE(s.active, 0) DESC, COALESCE(r.running, 0) DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(AppStats {
                app: AppName::new(row.get::<_, String>(0)?),
                active_seconds: row.get(1)?,
                running_seconds: row.get(2)?,
                session_count: row.get(3)?,
                longest_session: row.get(4)?,
                last_used: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn sessions_since(&self, since: Timestamp) -> Result<Vec<Session>> {
        let mut statement = self.connection.prepare(
            "SELECT app, start_ts, end_ts, active_seconds FROM sessions
             WHERE end_ts >= ?1 ORDER BY start_ts",
        )?;
        let rows = statement.query_map([since], |row| {
            Ok(Session {
                app: AppName::new(row.get::<_, String>(0)?),
                start: row.get(1)?,
                end: row.get(2)?,
                active_seconds: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn running_between(&self, start: Timestamp, end: Timestamp) -> Result<Vec<(AppName, Seconds)>> {
        let mut statement = self.connection.prepare(
            "SELECT app, SUM(MIN(end_ts, ?2) - MAX(start_ts, ?1)) FROM runs
             WHERE end_ts > ?1 AND start_ts < ?2 GROUP BY app",
        )?;
        let rows = statement.query_map([start, end], |row| {
            Ok((AppName::new(row.get::<_, String>(0)?), row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (stats[0].active_seconds, stats[0].running_seconds, stats[0].session_count, stats[0].longest_session, stats[0].last_used),
            (340, 1_000, 2, 300, 500)
        );
        assert_eq!((stats[1].app.as_str(), stats[1].running_seconds, stats[1].last_used), ("tray", 10, 20));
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
            protocol: crate::network::Protocol::Tcp,
            bucket: 0,
            sent,
            received,
        };
        store.add_traffic(&[delta(10, 20)]).unwrap();
        store.add_traffic(&[delta(1, 2)]).unwrap();
        assert_eq!(store.traffic_totals().unwrap(), [AppTraffic { app, sent: 11, received: 22 }]);
    }
}
