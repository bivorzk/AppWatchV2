use std::collections::HashMap;

use crate::common::domain::{TableSample, TableSchema};

/// The schema declares no foreign keys; tables relate through the application name.
const RELATION_COLUMN: &str = "app";

const LAYOUT_ORIGIN: (f32, f32) = (16.0, 16.0);
const LAYOUT_COLUMN_STEP: f32 = 340.0;
const LAYOUT_GAP: f32 = 24.0;

/// State of the Database screen: what was loaded, what is selected and where boxes sit.
#[derive(Default)]
pub(crate) struct DatabaseViewModel {
    pub(crate) schema: Option<Result<Vec<TableSchema>, String>>,
    pub(crate) selected: Option<String>,
    /// The table the sample was loaded for, with the sample or why it failed.
    pub(crate) sample: Option<(String, Result<TableSample, String>)>,
    /// When Copy as Mermaid was last used, in egui seconds, to show a short confirmation.
    pub(crate) copied_at: Option<f64>,
    positions: HashMap<String, (f32, f32)>,
}

impl DatabaseViewModel {
    /// Top-left of a table's box, relative to the canvas: where it was dragged, else `default`.
    pub(crate) fn position(&self, table: &str, default: (f32, f32)) -> (f32, f32) {
        self.positions.get(table).copied().unwrap_or(default)
    }

    /// Moves a box, keeping it on the canvas's top-left edges.
    pub(crate) fn drag(&mut self, table: &str, default: (f32, f32), delta: (f32, f32)) {
        let (x, y) = self.position(table, default);
        self.positions.insert(
            table.to_owned(),
            ((x + delta.0).max(0.0), (y + delta.1).max(0.0)),
        );
    }

    /// Forgets every dragged position, so boxes return to the default layout.
    pub(crate) fn reset_layout(&mut self) {
        self.positions.clear();
    }

    /// True when the selected table has no sample loaded yet.
    pub(crate) fn sample_is_stale(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|selected| self.sample.as_ref().map(|(name, _)| name) != Some(selected))
    }
}

/// Default box positions, in table order: the hub on its own in the first column, the tables
/// linked to it stacked in the second, the rest in the third, so no line crosses a box.
pub(crate) fn layout(
    tables: &[TableSchema],
    box_height: impl Fn(&TableSchema) -> f32,
) -> Vec<(f32, f32)> {
    let links = links(tables);
    let column_of = |index: usize| match links.first() {
        Some(first) if index == first.from => 0,
        _ if links.iter().any(|link| link.to == index) => 1,
        _ => 2,
    };
    let mut next_y = [LAYOUT_ORIGIN.1; 3];
    tables
        .iter()
        .enumerate()
        .map(|(index, table)| {
            let column = column_of(index);
            let position = (
                LAYOUT_ORIGIN.0 + column as f32 * LAYOUT_COLUMN_STEP,
                next_y[column],
            );
            next_y[column] += box_height(table) + LAYOUT_GAP;
            position
        })
        .collect()
}

/// An edge of the diagram: both tables hold `column`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) column: &'static str,
}

/// Every table with the relation column linked to the first table that has it.
pub(crate) fn links(tables: &[TableSchema]) -> Vec<Link> {
    let holds = |table: &TableSchema| table.columns.iter().any(|c| c.name == RELATION_COLUMN);
    let Some(hub) = tables.iter().position(holds) else {
        return Vec::new();
    };
    tables
        .iter()
        .enumerate()
        .filter(|&(index, table)| index != hub && holds(table))
        .map(|(index, _)| Link {
            from: hub,
            to: index,
            column: RELATION_COLUMN,
        })
        .collect()
}

/// The diagram as Mermaid `erDiagram` text, for pasting into any Mermaid renderer.
pub(crate) fn mermaid(tables: &[TableSchema]) -> String {
    let mut text = String::from(
        "erDiagram\n    %% Lines indicate shared app columns, not enforced foreign keys.\n",
    );
    for table in tables {
        text.push_str(&format!("    {} {{\n", table.name));
        for column in &table.columns {
            let sql_type = if column.sql_type.is_empty() {
                "BLOB"
            } else {
                &column.sql_type
            };
            let key = if column.primary_key { " PK" } else { "" };
            text.push_str(&format!("        {sql_type} {}{key}\n", column.name));
        }
        text.push_str("    }\n");
    }
    for link in links(tables) {
        text.push_str(&format!(
            "    {} }}o--o{{ {} : {}\n",
            tables[link.from].name, tables[link.to].name, link.column
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::domain::ColumnSchema;

    fn table(name: &str, columns: &[&str]) -> TableSchema {
        TableSchema {
            name: name.into(),
            columns: columns
                .iter()
                .enumerate()
                .map(|(index, column)| ColumnSchema {
                    name: (*column).into(),
                    sql_type: if *column == "id" { "INTEGER" } else { "TEXT" }.into(),
                    primary_key: index == 0,
                    not_null: false,
                })
                .collect(),
            rows: 0,
        }
    }

    #[test]
    fn tables_with_an_app_column_link_to_the_first_one() {
        let tables = [
            table("connections", &["run", "app"]),
            table("inspected_requests", &["session", "process"]),
            table("sessions", &["id", "app"]),
            table("traffic", &["app", "sent"]),
        ];
        assert_eq!(
            links(&tables),
            [
                Link {
                    from: 0,
                    to: 2,
                    column: "app"
                },
                Link {
                    from: 0,
                    to: 3,
                    column: "app"
                },
            ]
        );
        assert!(links(&[table("a", &["x"])]).is_empty());
    }

    #[test]
    fn mermaid_lists_columns_keys_and_relations() {
        let tables = [
            table("sessions", &["id", "app"]),
            table("runs", &["id", "app"]),
        ];
        assert_eq!(
            mermaid(&tables),
            "erDiagram\n    %% Lines indicate shared app columns, not enforced foreign keys.\n    sessions {\n        INTEGER id PK\n        TEXT app\n    }\n    runs {\n        INTEGER id PK\n        TEXT app\n    }\n    sessions }o--o{ runs : app\n"
        );
    }

    #[test]
    fn the_hub_sits_alone_and_linked_tables_stack_beside_it() {
        let tables = [
            table("connections", &["run", "app"]),
            table("inspected_requests", &["session"]),
            table("runs", &["id", "app"]),
            table("sessions", &["id", "app"]),
        ];
        let positions = layout(&tables, |_| 100.0);
        assert_eq!(positions[0], LAYOUT_ORIGIN);
        assert_eq!(
            positions[2],
            (LAYOUT_ORIGIN.0 + LAYOUT_COLUMN_STEP, LAYOUT_ORIGIN.1)
        );
        assert_eq!(
            positions[3],
            (positions[2].0, LAYOUT_ORIGIN.1 + 100.0 + LAYOUT_GAP)
        );
        assert_eq!(
            positions[1],
            (LAYOUT_ORIGIN.0 + 2.0 * LAYOUT_COLUMN_STEP, LAYOUT_ORIGIN.1)
        );
        assert!(layout(&[], |_| 0.0).is_empty());
    }

    #[test]
    fn a_dragged_box_stays_where_it_was_put() {
        let mut vm = DatabaseViewModel::default();
        assert_eq!(vm.position("a", (5.0, 5.0)), (5.0, 5.0));
        vm.drag("a", (5.0, 5.0), (10.0, 20.0));
        assert_eq!(vm.position("a", (5.0, 5.0)), (15.0, 25.0));
        vm.drag("a", (5.0, 5.0), (-500.0, -500.0));
        assert_eq!(vm.position("a", (5.0, 5.0)), (0.0, 0.0));
        vm.reset_layout();
        assert_eq!(vm.position("a", (5.0, 5.0)), (5.0, 5.0));
    }

    #[test]
    fn a_selection_without_its_sample_is_stale() {
        let mut vm = DatabaseViewModel::default();
        assert!(!vm.sample_is_stale());
        vm.selected = Some("runs".into());
        assert!(vm.sample_is_stale());
        vm.sample = Some(("runs".into(), Err("x".into())));
        assert!(!vm.sample_is_stale());
    }
}
