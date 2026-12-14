use rusqlite::params;

use super::SqliteStore;
use crate::common::{domain::RequestMetadata, error::Result, ports::RequestRepository};

impl RequestRepository for SqliteStore {
    fn save_request(&mut self, session: &str, item: &RequestMetadata) -> Result<()> {
        self.connection.execute(
            "INSERT INTO inspected_requests (session, request_id, started_at, process, method, url, status, duration_ms, fingerprint)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(session, request_id) DO UPDATE SET status=excluded.status, duration_ms=excluded.duration_ms, fingerprint=excluded.fingerprint",
            params![
                session,
                item.id as i64,
                item.at,
                item.process,
                item.method,
                item.url,
                item.status,
                item.duration_ms.map(|v| v.min(i64::MAX as u64) as i64),
                item.fingerprint
            ],
        )?;
        Ok(())
    }

    fn recent_requests(&mut self, limit: usize) -> Result<Vec<RequestMetadata>> {
        let mut statement = self.connection.prepare(
            "SELECT request_id, started_at, process, method, url, status, duration_ms, fingerprint
             FROM inspected_requests ORDER BY started_at DESC, request_id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            Ok(RequestMetadata {
                id: row.get::<_, i64>(0)? as u64,
                at: row.get(1)?,
                process: row.get(2)?,
                method: row.get(3)?,
                url: row.get(4)?,
                status: row.get(5)?,
                duration_ms: row.get::<_, Option<i64>>(6)?.map(|value| value as u64),
                fingerprint: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_updates_request_metadata() {
        let mut store = SqliteStore::in_memory().unwrap();
        let mut item = RequestMetadata {
            id: 1,
            at: 10,
            process: "browser".into(),
            method: "GET".into(),
            url: "https://example.test/".into(),
            status: None,
            duration_ms: None,
            fingerprint: None,
        };
        store.save_request("session", &item).unwrap();
        item.status = Some(200);
        item.duration_ms = Some(35);
        store.save_request("session", &item).unwrap();
        let row: (i64, i64, i64) = store
            .connection
            .query_row(
                "SELECT count(*), status, duration_ms FROM inspected_requests",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (1, 200, 35));
    }

    #[test]
    fn recent_requests_come_back_newest_first_across_sessions_and_respect_the_limit() {
        let mut store = SqliteStore::in_memory().unwrap();
        let request = |id, at| RequestMetadata {
            id,
            at,
            process: "browser".into(),
            method: "GET".into(),
            url: format!("https://example.test/{id}"),
            status: Some(200),
            duration_ms: Some(5),
            fingerprint: Some("t13d".into()),
        };
        store.save_request("old", &request(1, 10)).unwrap();
        store.save_request("new", &request(1, 30)).unwrap();
        store.save_request("new", &request(2, 20)).unwrap();
        let recent = store.recent_requests(2).unwrap();
        assert_eq!(recent.iter().map(|item| item.at).collect::<Vec<_>>(), [30, 20]);
        assert_eq!(recent[0].fingerprint.as_deref(), Some("t13d"));
        assert_eq!(recent[0].duration_ms, Some(5));
        assert_eq!(store.recent_requests(10).unwrap().len(), 3);
    }
}
