use eframe::egui::{self, Align2, FontId, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2};

use super::{apps, theme};
use crate::{
    common::domain::TableSchema,
    presentation::database::{DatabaseViewModel, layout, links, mermaid},
};

const BOX_WIDTH: f32 = 230.0;
const HEADER_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 18.0;
const BOX_PADDING: f32 = 8.0;
const CANVAS_MIN_HEIGHT: f32 = 320.0;

pub fn show(ui: &mut egui::Ui, vm: &mut DatabaseViewModel) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(RichText::new("Database").size(28.0).strong());
            ui.label(
                RichText::new(
                    "Every table in the local SQLite database. Drag boxes to rearrange, click one to preview its newest rows.",
                )
                .color(theme::MUTED),
            );
            ui.label(RichText::new("Lines indicate shared app columns; they are not foreign keys or enforced relationships.").small().color(theme::MUTED));
            ui.add_space(14.0);
            let tables = match &vm.schema {
                None => {
                    apps::empty(ui, "Reading the database", "The schema is loading.");
                    return;
                }
                Some(Err(error)) => {
                    ui.colored_label(theme::DANGER, format!("Could not read the database: {error}"));
                    return;
                }
                Some(Ok(tables)) => tables.clone(),
            };
            if ui
                .button("Copy as Mermaid")
                .on_hover_text("Copies an erDiagram you can paste into any Mermaid renderer.")
                .clicked()
            {
                ui.ctx().copy_text(mermaid(&tables));
            }
            ui.add_space(8.0);
            diagram(ui, vm, &tables);
            ui.add_space(16.0);
            preview(ui, vm, &tables);
        });
}

fn box_height(table: &TableSchema) -> f32 {
    HEADER_HEIGHT + table.columns.len() as f32 * ROW_HEIGHT + BOX_PADDING
}

fn diagram(ui: &mut egui::Ui, vm: &mut DatabaseViewModel, tables: &[TableSchema]) {
    let defaults = layout(tables, box_height);
    let bottom = tables
        .iter()
        .enumerate()
        .map(|(index, table)| vm.position(&table.name, defaults[index]).1 + box_height(table))
        .fold(CANVAS_MIN_HEIGHT, f32::max);
    let (canvas, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), bottom + 16.0),
        Sense::hover(),
    );
    let painter = ui.painter_at(canvas);
    painter.rect_filled(canvas, 6.0, theme::PANEL_ALT);
    let rects: Vec<Rect> = tables
        .iter()
        .enumerate()
        .map(|(index, table)| {
            let (x, y) = vm.position(&table.name, defaults[index]);
            Rect::from_min_size(canvas.min + vec2(x, y), vec2(BOX_WIDTH, box_height(table)))
        })
        .collect();
    for link in links(tables) {
        let (from, to) = (rects[link.from].center(), rects[link.to].center());
        painter.line_segment([from, to], Stroke::new(1.5, theme::LINE_SOFT));
        painter.text(
            from.lerp(to, 0.5),
            Align2::CENTER_CENTER,
            link.column,
            FontId::monospace(11.0),
            theme::MUTED,
        );
    }
    for (index, table) in tables.iter().enumerate() {
        let response = ui.interact(
            rects[index],
            ui.id().with(("database_table", &table.name)),
            Sense::click_and_drag(),
        );
        if response.dragged() {
            let delta = response.drag_delta();
            vm.drag(&table.name, defaults[index], (delta.x, delta.y));
        }
        if response.clicked() {
            vm.selected = Some(table.name.clone());
        }
        let selected = vm.selected.as_deref() == Some(table.name.as_str());
        let outline = if selected {
            theme::ACCENT
        } else if response.hovered() {
            theme::MUTED
        } else {
            theme::LINE_SOFT
        };
        let rect = rects[index];
        painter.rect_filled(rect.expand(1.5), 5.0, outline);
        painter.rect_filled(rect, 4.0, theme::PANEL);
        painter.text(
            rect.min + vec2(10.0, HEADER_HEIGHT / 2.0),
            Align2::LEFT_CENTER,
            &table.name,
            FontId::proportional(15.0),
            theme::TEXT,
        );
        painter.text(
            pos2(rect.right() - 10.0, rect.top() + HEADER_HEIGHT / 2.0),
            Align2::RIGHT_CENTER,
            format!("{} rows", table.rows),
            FontId::monospace(11.0),
            theme::MUTED,
        );
        for (row, column) in table.columns.iter().enumerate() {
            let y = rect.top() + HEADER_HEIGHT + row as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0;
            let color = if column.primary_key {
                theme::WARNING
            } else {
                theme::TEXT
            };
            painter.text(
                pos2(rect.left() + 10.0, y),
                Align2::LEFT_CENTER,
                format!(
                    "{}{}",
                    if column.primary_key { "🔑 " } else { "" },
                    column.name
                ),
                FontId::monospace(12.0),
                color,
            );
            painter.text(
                pos2(rect.right() - 10.0, y),
                Align2::RIGHT_CENTER,
                &column.sql_type,
                FontId::monospace(11.0),
                theme::MUTED,
            );
        }
    }
}

fn preview(ui: &mut egui::Ui, vm: &DatabaseViewModel, tables: &[TableSchema]) {
    let Some(selected) = vm.selected.as_deref() else {
        apps::empty(
            ui,
            "Select a table",
            "Click a table in the diagram to preview its newest rows.",
        );
        return;
    };
    let rows = tables
        .iter()
        .find(|table| table.name == selected)
        .map_or(0, |table| table.rows);
    ui.label(
        RichText::new(selected)
            .size(19.0)
            .strong()
            .color(theme::ACCENT),
    );
    ui.label(
        RichText::new(format!("{rows} rows in total; showing the newest.")).color(theme::MUTED),
    );
    ui.add_space(8.0);
    match &vm.sample {
        Some((name, Ok(sample))) if name == selected => {
            if sample.rows.is_empty() {
                ui.label("This table is empty.");
                return;
            }
            egui::ScrollArea::horizontal()
                .id_salt("database_sample_scroll")
                .show(ui, |ui| {
                    egui::Grid::new("database_sample")
                        .striped(true)
                        .spacing(theme::GRID_SPACING)
                        .show(ui, |ui| {
                            for column in &sample.columns {
                                ui.label(RichText::new(column).small().color(theme::MUTED));
                            }
                            ui.end_row();
                            for row in &sample.rows {
                                for value in row {
                                    ui.label(RichText::new(value).monospace());
                                }
                                ui.end_row();
                            }
                        });
                });
        }
        Some((name, Err(error))) if name == selected => {
            ui.colored_label(theme::DANGER, format!("Could not read rows: {error}"));
        }
        _ => {
            ui.label("Loading rows…");
        }
    }
}
