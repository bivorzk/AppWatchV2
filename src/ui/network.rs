use eframe::egui::{self, RichText};

use super::{format, theme};
use crate::{network::AppTraffic, traffic::TrafficSnapshot};

pub fn show(ui: &mut egui::Ui, live: &TrafficSnapshot, history: &[AppTraffic]) {
    if let Some(error) = &live.error {
        ui.colored_label(theme::DANGER, error);
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.heading("Live (since start)");
        table(ui, "live_traffic", &["App", "Up/s", "Down/s", "Sent", "Received", "Connections"], |ui| {
            for row in &live.apps {
                ui.label(RichText::new(row.app.as_str()).color(theme::ACCENT));
                ui.label(format::bytes(row.upload_rate));
                ui.label(format::bytes(row.download_rate));
                ui.label(format::bytes(row.sent));
                ui.label(format::bytes(row.received));
                ui.label(row.connections.to_string());
                ui.end_row();
            }
        });

        ui.heading("Connections");
        table(ui, "connections", &["App", "Protocol", "Remote", "Sent", "Received"], |ui| {
            for connection in &live.connections {
                ui.label(connection.app.as_ref().map_or("(unknown)", |app| app.as_str()));
                ui.label(connection.flow.protocol.label());
                ui.label(connection.flow.remote.to_string());
                ui.label(format::bytes(connection.sent));
                ui.label(format::bytes(connection.received));
                ui.end_row();
            }
        });

        ui.heading("History");
        table(ui, "traffic_history", &["App", "Sent", "Received"], |ui| {
            for row in history {
                ui.label(RichText::new(row.app.as_str()).color(theme::ACCENT));
                ui.label(format::bytes(row.sent));
                ui.label(format::bytes(row.received));
                ui.end_row();
            }
        });
    });
}

fn table(ui: &mut egui::Ui, id: &str, columns: &[&str], rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).striped(true).num_columns(columns.len()).spacing(theme::GRID_SPACING).show(ui, |ui| {
        for title in columns {
            ui.label(RichText::new(*title).color(theme::MUTED));
        }
        ui.end_row();
        rows(ui);
    });
}
