use super::SqliteStore;
use crate::{
    common::{
        domain::{AppName, AppStats, Session},
        error::Result,
        ports::StatsRepository,
        units::{Seconds, Timestamp},
    },
    traffic::{ConnectionRecord, network::{AppTraffic, Protocol}},
};

impl StatsRepository for SqliteStore {
    fn traffic_totals(&self) -> Result<Vec<AppTraffic>> {
        let mut statement = self.connection.prepare(
            "SELECT app, SUM(sent), SUM(received) FROM traffic
             GROUP BY app ORDER BY SUM(sent) + SUM(received) DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(AppTraffic {
                app: AppName::new(row.get::<_, String>(0)?),
                sent: row.get(1)?,
                received: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn recent_connections(&self, limit: usize) -> Result<Vec<ConnectionRecord>> {
        let mut statement = self.connection.prepare(
            "SELECT run, seq, app, pid, protocol, local, remote, start_ts, end_ts, sent, received
             FROM connections ORDER BY start_ts DESC, run DESC, seq DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            // shortcut: a row whose protocol or address no longer parses is skipped, not an error;
            // only this program writes them, so it means a hand-edited database.
            let parsed = (
                Protocol::from_label(&row.get::<_, String>(4)?),
                row.get::<_, String>(5)?.parse(),
                row.get::<_, String>(6)?.parse(),
            );
            let (Some(protocol), Ok(local), Ok(remote)) = parsed else {
                return Ok(None);
            };
            Ok(Some(ConnectionRecord {
                run: row.get(0)?,
                seq: row.get(1)?,
                app: row.get::<_, Option<String>>(2)?.map(AppName::new),
                pid: row.get(3)?,
                protocol,
                local,
                remote,
                start: row.get(7)?,
                end: row.get(8)?,
                sent: row.get(9)?,
                received: row.get(10)?,
            }))
        })?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect())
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
