//! Every table the application creates, in one place.

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS sessions (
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
             );
             CREATE TABLE IF NOT EXISTS connections (
                run INTEGER NOT NULL,
                seq INTEGER NOT NULL,
                app TEXT, -- NULL: owner never found
                pid INTEGER,
                protocol TEXT NOT NULL,
                local TEXT NOT NULL,
                remote TEXT NOT NULL,
                start_ts INTEGER NOT NULL,
                end_ts INTEGER NOT NULL,
                sent INTEGER NOT NULL,
                received INTEGER NOT NULL,
                PRIMARY KEY (run, seq)
             );
             CREATE INDEX IF NOT EXISTS connections_by_end ON connections (end_ts);
             CREATE TABLE IF NOT EXISTS inspected_requests (
                session TEXT NOT NULL,
                request_id INTEGER NOT NULL,
                started_at INTEGER NOT NULL,
                process TEXT NOT NULL,
                method TEXT NOT NULL,
                url TEXT NOT NULL,
                status INTEGER,
                duration_ms INTEGER,
                fingerprint TEXT,
                PRIMARY KEY (session, request_id)
             );";
