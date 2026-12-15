//! Pieces every screen shares, so spacing, type sizes and surfaces stay consistent.
use eframe::egui::{self, Color32, RichText, Stroke};

use super::theme;

/// The big heading at the top of a screen.
pub(super) fn page_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(theme::TITLE_SIZE).strong());
}

/// A block heading with a one-line explanation under it.
pub(super) fn section(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.add_space(22.0);
    ui.label(RichText::new(title).size(theme::SECTION_SIZE).strong());
    ui.label(RichText::new(detail).color(theme::MUTED));
    ui.add_space(10.0);
}

/// A raised surface with a thin border, the one container every screen uses.
pub(super) fn card<R>(
    ui: &mut egui::Ui,
    border: Color32,
    margin: i8,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(theme::CARD_RADIUS)
        .inner_margin(margin)
        .show(ui, add)
        .inner
}

/// A label above a large figure.
pub(super) fn metric(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::MUTED));
        ui.label(RichText::new(value).size(theme::METRIC_SIZE).strong().color(theme::TEXT));
    });
}

/// A metric with a small explanation of what it counts.
pub(super) fn metric_with_detail(ui: &mut egui::Ui, label: &str, value: &str, detail: &str) {
    ui.vertical(|ui| {
        metric(ui, label, value);
        ui.label(RichText::new(detail).small().color(theme::MUTED));
    });
}

/// What a list shows when it has nothing: says why, and what to do about it.
pub(super) fn empty(ui: &mut egui::Ui, title: &str, detail: &str) {
    card(ui, theme::LINE_SOFT, 20, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(detail).color(theme::MUTED));
    });
}

/// Horizontal bars compared against the largest value; the leader is brightest.
pub(super) fn bars(ui: &mut egui::Ui, rows: &[(&str, i64, String)]) {
    let max = rows.iter().map(|row| row.1).max().unwrap_or(0);
    if max <= 0 {
        return;
    }
    for (rank, (name, value, display)) in rows.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(150.0, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_size(egui::vec2(150.0, 20.0));
                    ui.add(egui::Label::new(*name).truncate())
                        .on_hover_text(*name);
                },
            );
            let width = (ui.available_width() - 115.0).max(100.0);
            ui.add(
                egui::ProgressBar::new((*value as f32 / max as f32).clamp(0.0, 1.0))
                    .desired_width(width)
                    .desired_height(10.0)
                    .fill(if rank == 0 { theme::ACCENT } else { theme::ACCENT.gamma_multiply(0.55) })
                    .corner_radius(5),
            );
            ui.label(RichText::new(display).color(theme::TEXT));
        });
    }
}

/// A striped table with muted column titles; `rows` adds the cells.
pub(super) fn table(
    ui: &mut egui::Ui,
    id: &str,
    columns: &[&str],
    rows: impl FnOnce(&mut egui::Ui),
) {
    egui::ScrollArea::horizontal()
        .id_salt((id, "scroll"))
        .show(ui, |ui| {
            egui::Grid::new(id)
                .striped(true)
                .num_columns(columns.len())
                .min_col_width(90.0)
                .spacing([22.0, 10.0])
                .show(ui, |ui| {
                    for title in columns {
                        ui.label(RichText::new(*title).color(theme::MUTED).small());
                    }
                    ui.end_row();
                    rows(ui);
                });
        });
}
