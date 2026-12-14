use rusqlite::params;

use super::SqliteStore;
use crate::{
    common::{domain::AppName, error::Result, ports::TrafficRepository},
    traffic::{ConnectionRecord, TrafficDelta},
};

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

    fn save_connections(&mut self, records: &[ConnectionRecord]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        {
            let mut upsert = transaction.prepare(
                "INSERT INTO connections
                    (run, seq, app, pid, protocol, local, remote, start_ts, end_ts, sent, received)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT (run, seq) DO UPDATE SET
                    app = excluded.app, pid = excluded.pid, protocol = excluded.protocol,
                    end_ts = excluded.end_ts, sent = excluded.sent, received = excluded.received",
            )?;
            for record in records {
                upsert.execute(params![
                    record.run,
                    record.seq,
                    record.app.as_ref().map(AppName::as_str),
                    record.pid,
                    record.protocol.label(),
                    record.local.to_string(),
                    record.remote.to_string(),
                    record.start,
                    record.end,
                    record.sent,
                    record.received
                ])?;
            }
        }
        Ok(transaction.commit()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_rows_are_upserted_by_run_and_seq() {
        use crate::traffic::network::Protocol;
        let mut store = SqliteStore::in_memory().unwrap();
        let record = |run, seq, app: Option<&str>, sent| ConnectionRecord {
            run,
            seq,
            app: app.map(AppName::new),
            pid: app.map(|_| 42),
            protocol: Protocol::Quic,
            local: "192.168.1.10:50000".parse().unwrap(),
            remote: "[2606:4700::1111]:443".parse().unwrap(),
            start: 100,
            end: 100 + sent,
            sent,
            received: 2 * sent,
        };
        store
            .save_connections(&[record(1, 1, None, 5), record(2, 1, Some("browser"), 7)])
            .unwrap();
        // Same (run, seq) replaces; the same seq of another run stays separate.
        store
            .save_connections(&[record(1, 1, Some("browser"), 9)])
            .unwrap();
        store.save_connections(&[]).unwrap();

        let mut statement = store
            .connection
            .prepare(
                "SELECT run, seq, app, pid, protocol, local, remote, start_ts, end_ts, sent, received
                 FROM connections ORDER BY run",
            )
            .unwrap();
        let rows: Vec<(
            i64,
            i64,
            Option<String>,
            Option<u32>,
            String,
            String,
            i64,
            i64,
            i64,
        )> = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(10)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            (
                1,
                1,
                Some("browser".into()),
                Some(42),
                "QUIC".into(),
                "[2606:4700::1111]:443".into(),
                100,
                109,
                18
            )
        );
        assert_eq!(rows[1].2.as_deref(), Some("browser"));
        assert_eq!(rows[1].8, 14);

        use crate::common::ports::StatsRepository;
        let recent = store.recent_connections(1).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!((recent[0].run, recent[0].seq), (2, 1));
        assert_eq!(recent[0].protocol, Protocol::Quic);
        assert_eq!(recent[0].remote, "[2606:4700::1111]:443".parse().unwrap());
        assert_eq!(store.recent_connections(10).unwrap().len(), 2);
    }
}
