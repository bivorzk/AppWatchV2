use rusqlite::params;

use super::SqliteStore;
use crate::common::{
    domain::{AppName, SessionId},
    error::Result,
    ports::{RunRepository, SessionRepository},
    units::Timestamp,
};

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
        self.connection.execute(
            "UPDATE runs SET end_ts = ?2 WHERE id = ?1",
            params![id, end],
        )?;
        Ok(())
    }
}
