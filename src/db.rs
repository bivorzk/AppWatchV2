//! Same rusqlite open/initialise pattern as AppProcessWatcher's apppw-storage; schema from AppWatch-v2.md.
use std::path::Path;

use rusqlite::{Connection, Result};

pub struct Database {
    pub connection: Connection,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> Result<Self> {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id INTEGER PRIMARY KEY,
                app TEXT NOT NULL,
                start_ts INTEGER NOT NULL,
                end_ts INTEGER,
                active_seconds INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS boot_events (
                id INTEGER PRIMARY KEY,
                ts INTEGER NOT NULL,
                kind TEXT NOT NULL
             );",
        )?;
        Ok(Self { connection })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn creates_schema() {
        let db = super::Database::in_memory().unwrap();
        db.connection.execute("INSERT INTO sessions (app, start_ts) VALUES ('a', 1)", []).unwrap();
    }
}
