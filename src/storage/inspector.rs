use rusqlite::types::ValueRef;

use super::SqliteStore;
use crate::common::{
    domain::{ColumnSchema, TableSample, TableSchema},
    error::{Error, Result},
    ports::DatabaseInspector,
};

/// `"name"` with embedded quotes doubled; names only ever come from `sqlite_master`.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl DatabaseInspector for SqliteStore {
    fn schema(&self) -> Result<Vec<TableSchema>> {
        let mut names = self.connection.prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?;
        let names = names
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        names
            .into_iter()
            .map(|name| {
                let mut columns = self
                    .connection
                    .prepare(&format!("PRAGMA table_info({})", quoted(&name)))?;
                let columns = columns
                    .query_map([], |row| {
                        Ok(ColumnSchema {
                            name: row.get(1)?,
                            sql_type: row.get(2)?,
                            not_null: row.get::<_, i64>(3)? != 0,
                            primary_key: row.get::<_, i64>(5)? != 0,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let rows = self.connection.query_row(
                    &format!("SELECT COUNT(*) FROM {}", quoted(&name)),
                    [],
                    |row| row.get(0),
                )?;
                Ok(TableSchema { name, columns, rows })
            })
            .collect()
    }

    fn table_sample(&self, table: &str, limit: usize) -> Result<TableSample> {
        if !self.schema()?.iter().any(|known| known.name == table) {
            return Err(Error::Storage(format!("unknown table '{table}'")));
        }
        let mut statement = self.connection.prepare(&format!(
            "SELECT * FROM {} ORDER BY rowid DESC LIMIT ?1",
            quoted(table)
        ))?;
        let columns: Vec<String> = statement.column_names().iter().map(|name| (*name).to_owned()).collect();
        let width = columns.len();
        let rows = statement
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                (0..width)
                    .map(|index| {
                        Ok(match row.get_ref(index)? {
                            ValueRef::Null => "NULL".to_owned(),
                            ValueRef::Integer(value) => value.to_string(),
                            ValueRef::Real(value) => value.to_string(),
                            ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
                            ValueRef::Blob(bytes) => format!("<{} bytes>", bytes.len()),
                        })
                    })
                    .collect()
            })?
            .collect::<rusqlite::Result<Vec<Vec<String>>>>()?;
        Ok(TableSample { columns, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{domain::AppName, ports::SessionRepository};

    #[test]
    fn schema_lists_every_table_with_columns_and_row_counts() {
        let mut store = SqliteStore::in_memory().unwrap();
        store.open_session(&AppName::new("game"), 5).unwrap();
        let schema = store.schema().unwrap();
        let names: Vec<_> = schema.iter().map(|table| table.name.as_str()).collect();
        assert_eq!(
            names,
            ["connections", "inspected_requests", "runs", "sessions", "traffic"]
        );
        let sessions = schema.iter().find(|table| table.name == "sessions").unwrap();
        assert_eq!(sessions.rows, 1);
        assert_eq!(sessions.columns[0].name, "id");
        assert!(sessions.columns[0].primary_key);
        assert!(sessions.columns.iter().any(|c| c.name == "app" && c.not_null));
    }

    #[test]
    fn sample_returns_newest_rows_as_text_and_refuses_unknown_tables() {
        let mut store = SqliteStore::in_memory().unwrap();
        for (app, start) in [("old", 1), ("new", 2)] {
            store.open_session(&AppName::new(app), start).unwrap();
        }
        let sample = store.table_sample("sessions", 1).unwrap();
        assert_eq!(sample.columns[..2], ["id", "app"]);
        assert_eq!(sample.rows, [["2", "new", "2", "2", "0"]]);
        assert!(store.table_sample("sessions; DROP TABLE runs", 1).is_err());
        assert!(store.table_sample("sqlite_master", 1).is_err());
    }
}
