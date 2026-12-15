use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2, emath::easing, epaint::CubicBezierShape, pos2, vec2,
};

use super::{apps, format, theme};
use crate::{
    common::domain::{ColumnSchema, TableSchema},
    presentation::database::{DatabaseViewModel, layout, links, mermaid},
};

const BOX_WIDTH: f32 = 230.0;
const HEADER_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 19.0;
const BOX_PADDING: f32 = 8.0;
const CANVAS_MIN_HEIGHT: f32 = 320.0;
const DOT_SPACING: f32 = 24.0;
/// Hover and selection glows fade in this fast: quick enough to feel instant, soft enough to read.
const GLOW_SECONDS: f32 = 0.14;
const COPIED_SECONDS: f64 = 1.6;
/// Types get one colour each so a column's kind reads before its name is parsed.
const INTEGER_COLOR: Color32 = theme::ACCENT;
const TEXT_COLOR: Color32 = Color32::from_rgb(200, 215, 255);

pub fn show(ui: &mut egui::Ui, vm: &mut DatabaseViewModel) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            super::widgets::page_title(ui, "Database");
            ui.label(
                RichText::new(
                    "Every table in the local SQLite database. Drag boxes to rearrange, select one to preview its newest rows.",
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
            toolbar(ui, vm, &tables);
            ui.add_space(8.0);
            diagram(ui, vm, &tables);
            ui.add_space(18.0);
            preview(ui, vm, &tables);
            ui.add_space(20.0);
        });
}

fn toolbar(ui: &mut egui::Ui, vm: &mut DatabaseViewModel, tables: &[TableSchema]) {
    let now = ui.ctx().input(|input| input.time);
    let copied = vm.copied_at.is_some_and(|at| now - at < COPIED_SECONDS);
    ui.horizontal_wrapped(|ui| {
        let label = if copied { "Copied to clipboard" } else { "Copy as Mermaid" };
        if ui
            .button(label)
            .on_hover_text("Copies an erDiagram you can paste into any Mermaid renderer.")
            .clicked()
        {
            ui.ctx().copy_text(mermaid(tables));
            vm.copied_at = Some(now);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(COPIED_SECONDS + 0.1));
        }
        if ui
            .button("Reset layout")
            .on_hover_text("Puts every box back where it started.")
            .clicked()
        {
            vm.reset_layout();
        }
        ui.add_space(12.0);
        ui.label(RichText::new("🔑 primary key").small().color(theme::WARNING));
        ui.label(RichText::new("━ tables share an app column").small().color(theme::MUTED));
    });
}

fn box_height(table: &TableSchema) -> f32 {
    HEADER_HEIGHT + table.columns.len() as f32 * ROW_HEIGHT + BOX_PADDING
}

fn type_color(sql_type: &str) -> Color32 {
    match sql_type {
        "INTEGER" => INTEGER_COLOR,
        "TEXT" => TEXT_COLOR,
        _ => theme::MUTED,
    }
}

fn column_hint(column: &ColumnSchema) -> String {
    let mut parts = vec![if column.sql_type.is_empty() { "untyped".to_owned() } else { column.sql_type.clone() }];
    if column.primary_key {
        parts.push("primary key".to_owned());
    }
    if column.not_null {
        parts.push("not null".to_owned());
    }
    parts.join(" · ")
}

fn diagram(ui: &mut egui::Ui, vm: &mut DatabaseViewModel, tables: &[TableSchema]) {
    let defaults = layout(tables, box_height);
    let positions: Vec<(f32, f32)> = tables
        .iter()
        .enumerate()
        .map(|(index, table)| vm.position(&table.name, defaults[index]))
        .collect();
    let bottom = tables
        .iter()
        .zip(&positions)
        .map(|(table, position)| position.1 + box_height(table))
        .fold(CANVAS_MIN_HEIGHT, f32::max);
    let right = positions.iter().map(|position| position.0 + BOX_WIDTH).fold(0.0, f32::max);
    let available = ui.available_width();
    egui::ScrollArea::horizontal()
        .id_salt("database_diagram_scroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let (canvas, _) = ui.allocate_exact_size(
                Vec2::new(available.max(right + 16.0), bottom + 16.0),
                Sense::hover(),
            );
            let painter = ui.painter_at(canvas);
            painter.rect_filled(canvas, 8.0, theme::PANEL_ALT);
            dot_grid(&painter, canvas);
            let rects: Vec<Rect> = tables
                .iter()
                .zip(&positions)
                .map(|(table, &(x, y))| {
                    Rect::from_min_size(canvas.min + vec2(x, y), vec2(BOX_WIDTH, box_height(table)))
                })
                .collect();
            let selected = vm.selected.as_deref();
            for link in links(tables) {
                let touches = selected.is_some_and(|name| {
                    name == tables[link.from].name || name == tables[link.to].name
                });
                edge(&painter, rects[link.from], rects[link.to], link.column, touches);
            }
            for (index, table) in tables.iter().enumerate() {
                let rect = rects[index];
                let response = ui.interact(
                    rect,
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
                if response.hovered() {
                    ui.ctx().set_cursor_icon(if response.dragged() {
                        egui::CursorIcon::Grabbing
                    } else {
                        egui::CursorIcon::Grab
                    });
                }
                let is_selected = vm.selected.as_deref() == Some(table.name.as_str());
                table_box(ui, &painter, rect, table, is_selected, &response);
            }
        });
}

fn dot_grid(painter: &egui::Painter, canvas: Rect) {
    let mut x = canvas.left() + DOT_SPACING / 2.0;
    while x < canvas.right() {
        let mut y = canvas.top() + DOT_SPACING / 2.0;
        while y < canvas.bottom() {
            painter.circle_filled(pos2(x, y), 0.9, theme::LINE_SOFT);
            y += DOT_SPACING;
        }
        x += DOT_SPACING;
    }
}

/// A curved connector from the hub's side to the target's facing side, with a label pill.
fn edge(painter: &egui::Painter, hub: Rect, target: Rect, label: &str, highlighted: bool) {
    let (start, end) = if target.center().x >= hub.center().x {
        (hub.right_center(), target.left_center())
    } else {
        (hub.left_center(), target.right_center())
    };
    let bend = (end.x - start.x) * 0.5;
    let controls = [
        start,
        pos2(start.x + bend, start.y),
        pos2(end.x - bend, end.y),
        end,
    ];
    let color = if highlighted {
        theme::ACCENT
    } else {
        theme::MUTED.gamma_multiply(0.42)
    };
    painter.add(CubicBezierShape::from_points_stroke(
        controls,
        false,
        Color32::TRANSPARENT,
        Stroke::new(if highlighted { 2.0 } else { 1.4 }, color),
    ));
    for end_point in [start, end] {
        painter.circle_filled(end_point, if highlighted { 3.5 } else { 2.8 }, color);
    }
    let middle: Pos2 = ((controls[0].to_vec2()
        + controls[1].to_vec2() * 3.0
        + controls[2].to_vec2() * 3.0
        + controls[3].to_vec2())
        / 8.0)
        .to_pos2();
    let pill = Rect::from_center_size(middle, vec2(label.len() as f32 * 7.0 + 14.0, 18.0));
    painter.rect_filled(pill, 9.0, theme::PANEL);
    painter.rect_stroke(pill, 9.0, Stroke::new(1.0, color), StrokeKind::Inside);
    painter.text(
        pill.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::monospace(11.0),
        if highlighted { theme::ACCENT } else { theme::MUTED },
    );
}

fn table_box(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    table: &TableSchema,
    selected: bool,
    response: &egui::Response,
) {
    let ctx = ui.ctx();
    let glow = ctx.animate_bool_with_time_and_easing(
        response.id.with("glow"),
        response.hovered() || response.dragged(),
        GLOW_SECONDS,
        easing::cubic_out,
    );
    let pick = ctx.animate_bool_with_time_and_easing(
        response.id.with("pick"),
        selected,
        GLOW_SECONDS,
        easing::cubic_out,
    );
    // Soft halo first, so the outline and body sit on top of it.
    let halo = theme::ACCENT.gamma_multiply(0.10 * glow.max(pick));
    painter.rect_filled(rect.expand(7.0), 12.0, halo);
    let outline = theme::LINE_SOFT
        .lerp_to_gamma(theme::MUTED, glow * 0.7)
        .lerp_to_gamma(theme::ACCENT, pick);
    painter.rect_filled(rect.expand(1.5), 7.0, outline);
    painter.rect_filled(rect, 6.0, theme::PANEL);
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_HEIGHT));
    painter.rect_filled(
        header,
        CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 },
        theme::SURFACE_HOVER,
    );
    if pick > 0.0 {
        let bar = Rect::from_min_size(header.min, vec2(3.0, HEADER_HEIGHT));
        painter.rect_filled(
            bar,
            CornerRadius { nw: 6, ne: 0, sw: 0, se: 0 },
            theme::ACCENT.gamma_multiply(pick),
        );
    }
    painter.text(
        rect.min + vec2(12.0, HEADER_HEIGHT / 2.0),
        Align2::LEFT_CENTER,
        &table.name,
        FontId::proportional(15.0),
        theme::TEXT,
    );
    painter.text(
        pos2(rect.right() - 12.0, rect.top() + HEADER_HEIGHT / 2.0),
        Align2::RIGHT_CENTER,
        format!("{} rows", table.rows),
        FontId::monospace(11.0),
        theme::MUTED,
    );
    for (row, column) in table.columns.iter().enumerate() {
        let top = rect.top() + HEADER_HEIGHT + row as f32 * ROW_HEIGHT;
        let band = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), ROW_HEIGHT));
        let hovered = response.hovered()
            && ui.input(|input| input.pointer.hover_pos()).is_some_and(|at| band.contains(at));
        if hovered {
            painter.rect_filled(band, 0.0, theme::SURFACE_HOVER.gamma_multiply(0.7));
            response.clone().on_hover_text(column_hint(column));
        }
        let y = top + ROW_HEIGHT / 2.0;
        painter.text(
            pos2(rect.left() + 12.0, y),
            Align2::LEFT_CENTER,
            format!("{}{}", if column.primary_key { "🔑 " } else { "" }, column.name),
            FontId::monospace(12.0),
            if column.primary_key { theme::WARNING } else { theme::TEXT },
        );
        painter.text(
            pos2(rect.right() - 12.0, y),
            Align2::RIGHT_CENTER,
            &column.sql_type,
            FontId::monospace(11.0),
            type_color(&column.sql_type),
        );
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(4.0),
            8.0,
            Stroke::new(2.0, theme::ACCENT),
            StrokeKind::Outside,
        );
    }
}

fn preview(ui: &mut egui::Ui, vm: &DatabaseViewModel, tables: &[TableSchema]) {
    let Some(selected) = vm.selected.as_deref() else {
        apps::empty(
            ui,
            "No table selected",
            "Select a table in the diagram to preview its newest rows here.",
        );
        return;
    };
    let table = tables.iter().find(|table| table.name == selected);
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(8)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(selected).size(19.0).strong().color(theme::ACCENT));
                if let Some(table) = table {
                    chip(ui, &format!("{} rows", table.rows));
                    chip(ui, &format!("{} columns", table.columns.len()));
                }
            });
            ui.label(RichText::new("The newest rows first.").small().color(theme::MUTED));
            ui.add_space(10.0);
            match &vm.sample {
                Some((name, Ok(sample))) if name == selected => sample_grid(ui, sample),
                Some((name, Err(error))) if name == selected => {
                    ui.colored_label(theme::DANGER, format!("Could not read rows: {error}"));
                }
                _ => {
                    ui.label(RichText::new("Loading rows…").color(theme::MUTED));
                }
            }
        });
}

fn chip(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(theme::MUTED));
        });
}

fn is_time_column(name: &str) -> bool {
    name.ends_with("_ts") || name == "started_at"
}

fn sample_grid(ui: &mut egui::Ui, sample: &crate::common::domain::TableSample) {
    if sample.rows.is_empty() {
        ui.label(RichText::new("This table is empty. Rows appear here as the app records them.").color(theme::MUTED));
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
                        for (column, value) in sample.columns.iter().zip(row) {
                            cell(ui, column, value);
                        }
                        ui.end_row();
                    }
                });
        });
}

fn cell(ui: &mut egui::Ui, column: &str, value: &str) {
    if value == "NULL" {
        ui.label(RichText::new("null").monospace().italics().color(theme::MUTED.gamma_multiply(0.7)));
    } else if let Some(timestamp) = is_time_column(column).then(|| value.parse::<i64>().ok()).flatten() {
        ui.label(RichText::new(format::local_time(timestamp)).monospace())
            .on_hover_text(format!("{value} (Unix seconds)"));
    } else {
        ui.label(RichText::new(value).monospace());
    }
}
