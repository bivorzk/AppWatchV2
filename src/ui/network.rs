use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::{
    config::{CONNECTION_INACTIVITY, MAX_LISTED_CONNECTIONS},
    network::{AppTraffic, Connection, Protocol},
    traffic::TrafficSnapshot,
};

pub fn show(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    history: &[AppTraffic],
    search: &mut String,
    selected_app: &mut Option<String>,
) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.label(RichText::new("Network activity").size(28.0).strong());
        ui.label(RichText::new("Traffic observed on this PC, grouped by app.").color(theme::MUTED));
        ui.add_space(20.0);

        if let Some(error) = &live.error {
            egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::DANGER))
                .corner_radius(6).inner_margin(16).show(ui, |ui| {
                    ui.label(RichText::new("Live capture unavailable").strong().color(theme::DANGER));
                    ui.label(error);
                    ui.label(RichText::new("Live figures below may be out of date. Saved history remains available.").color(theme::MUTED));
                });
        } else {
            let upload: i64 = live.apps.iter().map(|row| row.upload_rate).sum();
            let download: i64 = live.apps.iter().map(|row| row.download_rate).sum();
            let connections: usize = live.apps.iter().map(|row| row.connections).sum();
            egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
                .corner_radius(6).inner_margin(18).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.columns(3, |columns| {
                        metric(&mut columns[0], "Upload", &format!("{}/s", format::bytes(upload)));
                        metric(&mut columns[1], "Download", &format!("{}/s", format::bytes(download)));
                        metric(&mut columns[2], "Observed connections", &connections.to_string());
                    });
                });
        }

        application_workspace(ui, live, search, selected_app);

        let top_rates: Vec<_> = live.apps.iter().filter_map(|row| {
            let rate = row.upload_rate.saturating_add(row.download_rate);
            (rate > 0).then(|| (row.app.as_str(), rate, format!("{}/s", format::bytes(rate))))
        }).take(5).collect();
        let wide = ui.available_width() >= 900.0;
        if wide {
            ui.columns(2, |columns| {
                if live.error.is_none() && !top_rates.is_empty() {
                    section(&mut columns[0], "Current traffic by app", "Upload and download rates combined, compared with the busiest app.");
                    apps::bars(&mut columns[0], &top_rates);
                }
                egui::ScrollArea::vertical().id_salt("saved_traffic_panel").max_height(240.0).show(&mut columns[1], |ui| saved_traffic(ui, history));
            });
        } else if live.error.is_none() && !top_rates.is_empty() {
            section(ui, "Current traffic by app", "Upload and download rates combined, compared with the busiest app.");
            apps::bars(ui, &top_rates);
        }

        section(ui, "Live by app", "Rates are current; totals are since AppWatch started.");
        if live.apps.is_empty() {
            let detail = if live.error.is_some() { "Live traffic is unavailable while capture is stopped." } else { "Traffic will appear here as apps use the network." };
            apps::empty(ui, "No live traffic", detail);
        } else {
            table(ui, "live_traffic", &["App", "Upload", "Download", "Sent", "Received", "Connections"], |ui| {
                for row in &live.apps {
                    ui.label(RichText::new(row.app.as_str()).strong());
                    ui.label(RichText::new(format!("{}/s", format::bytes(row.upload_rate))).color(theme::ACCENT));
                    ui.label(RichText::new(format!("{}/s", format::bytes(row.download_rate))).color(theme::ACCENT));
                    ui.label(format::bytes(row.sent));
                    ui.label(format::bytes(row.received));
                    ui.label(row.connections.to_string());
                    ui.end_row();
                }
            });
        }

        section(ui, "Observed connections", &format!("Recent active flows, showing up to {MAX_LISTED_CONNECTIONS}. Inactive flows disappear after {CONNECTION_INACTIVITY} seconds."));
        if live.connections.is_empty() {
            apps::empty(ui, "No active connections observed", "Connections appear here when network traffic is captured.");
        } else {
            table(ui, "connections", &["App", "Protocol", "Remote address", "Sent", "Received"], |ui| {
                for connection in &live.connections {
                    ui.label(connection.app.as_ref().map_or("(unknown)", |app| app.as_str()));
                    ui.label(connection.flow.protocol.label());
                    ui.label(connection.flow.remote.to_string());
                    ui.label(format::bytes(connection.sent));
                    ui.label(format::bytes(connection.received));
                    ui.end_row();
                }
            });
        }

        if !wide { saved_traffic(ui, history); }
        ui.add_space(20.0);
    });
}

fn application_workspace(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    search: &mut String,
    selected_app: &mut Option<String>,
) {
    section(
        ui,
        "Application activity",
        "Search a running application, then inspect its live transports and connections.",
    );
    let query = search.trim().to_lowercase();
    let filtered: Vec<_> = live
        .apps
        .iter()
        .filter(|row| row.app.as_str().to_lowercase().contains(&query))
        .collect();
    if selected_app
        .as_ref()
        .is_none_or(|name| !filtered.iter().any(|row| row.app.as_str() == name))
    {
        *selected_app = filtered.first().map(|row| row.app.as_str().to_owned());
    }

    let wide = ui.available_width() >= 900.0;
    let selected_for_detail = selected_app.clone();
    let mut rail = |ui: &mut egui::Ui| {
        ui.add(
            egui::TextEdit::singleline(search)
                .hint_text("Search open applications")
                .desired_width(ui.available_width().min(300.0)),
        );
        ui.add_space(8.0);
        if filtered.is_empty() {
            apps::empty(ui, "No matching applications", "Try a different name.");
        } else {
            egui::ScrollArea::vertical()
                .id_salt("network_app_rail")
                .max_height(280.0)
                .show(ui, |ui| {
                    for row in &filtered {
                        let active = selected_app.as_deref() == Some(row.app.as_str());
                        let label =
                            format!("{}  ·  {} connections", row.app.as_str(), row.connections);
                        if ui
                            .selectable_label(active, RichText::new(label).strong())
                            .clicked()
                        {
                            *selected_app = Some(row.app.as_str().to_owned());
                        }
                        ui.label(
                            RichText::new(format!(
                                "↑ {}/s   ↓ {}/s",
                                format::bytes(row.upload_rate),
                                format::bytes(row.download_rate)
                            ))
                            .small()
                            .color(theme::MUTED),
                        );
                        ui.add_space(3.0);
                    }
                });
        }
    };
    let detail = |ui: &mut egui::Ui| {
        let Some(name) = selected_for_detail.as_deref() else {
            apps::empty(
                ui,
                "Select an application",
                "Live application traffic will appear here.",
            );
            return;
        };
        let Some(row) = live.apps.iter().find(|row| row.app.as_str() == name) else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(name).size(20.0).strong().color(theme::ACCENT));
            ui.label(
                RichText::new(format!("{} active connections", row.connections))
                    .color(theme::MUTED),
            );
        });
        ui.add_space(8.0);
        ui.columns(3, |columns| {
            metric(
                &mut columns[0],
                "Upload",
                &format!("{}/s", format::bytes(row.upload_rate)),
            );
            metric(
                &mut columns[1],
                "Download",
                &format!("{}/s", format::bytes(row.download_rate)),
            );
            metric(
                &mut columns[2],
                "Since start",
                &format::bytes(row.sent + row.received),
            );
        });
        ui.add_space(12.0);
        let connections: Vec<_> = live
            .connections
            .iter()
            .filter(|connection| {
                connection
                    .app
                    .as_ref()
                    .is_some_and(|app| app.as_str() == name)
            })
            .collect();
        protocol_summary(ui, &connections);
        ui.add_space(8.0);
        if connections.is_empty() {
            apps::empty(
                ui,
                "No active connections",
                "This application has no recently observed flows.",
            );
        } else {
            table(
                ui,
                "selected_app_connections",
                &["Type", "Remote address", "Sent", "Received"],
                |ui| {
                    for connection in connections {
                        ui.label(
                            RichText::new(connection_kind(
                                &connection.flow.protocol,
                                connection.flow.remote.port(),
                            ))
                            .color(theme::ACCENT),
                        );
                        ui.label(connection.flow.remote.to_string());
                        ui.label(format::bytes(connection.sent));
                        ui.label(format::bytes(connection.received));
                        ui.end_row();
                    }
                },
            );
        }
    };

    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(14)
        .show(ui, |ui| {
            if wide {
                ui.columns(2, |columns| {
                    rail(&mut columns[0]);
                    detail(&mut columns[1]);
                });
            } else {
                rail(ui);
                ui.add_space(14.0);
                detail(ui);
            }
        });
}

fn protocol_summary(ui: &mut egui::Ui, connections: &[&Connection]) {
    let mut totals = std::collections::BTreeMap::<String, (i64, i64, usize)>::new();
    for connection in connections {
        let label =
            connection_kind(&connection.flow.protocol, connection.flow.remote.port()).to_owned();
        let entry = totals.entry(label).or_default();
        entry.0 += connection.sent;
        entry.1 += connection.received;
        entry.2 += 1;
    }
    ui.horizontal_wrapped(|ui| {
        for (kind, (sent, received, count)) in totals {
            egui::Frame::new()
                .fill(theme::PANEL_ALT)
                .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
                .corner_radius(4)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.label(RichText::new(kind).strong().color(theme::ACCENT));
                    ui.label(
                        RichText::new(format!(
                            "{count} flows · ↑ {} · ↓ {}",
                            format::bytes(sent),
                            format::bytes(received)
                        ))
                        .small()
                        .color(theme::MUTED),
                    );
                });
        }
    });
}

fn connection_kind(protocol: &Protocol, remote_port: u16) -> &'static str {
    match (protocol, remote_port) {
        (Protocol::Tcp, 80) | (Protocol::Tcp, 8080) => "HTTP / TCP",
        (Protocol::Tcp, 443) => "HTTPS / TCP",
        (Protocol::Tcp, _) => "TCP",
        (Protocol::Udp, _) => "UDP",
        (Protocol::Quic, _) => "QUIC",
    }
}

fn saved_traffic(ui: &mut egui::Ui, history: &[AppTraffic]) {
    section(
        ui,
        "Saved traffic",
        "All-time recorded totals. Recent traffic is saved periodically.",
    );
    if history.is_empty() {
        apps::empty(
            ui,
            "No saved traffic yet",
            "Recorded traffic will appear here after it is saved.",
        );
    } else {
        table(ui, "traffic_history", &["App", "Sent", "Received"], |ui| {
            for row in history {
                ui.label(RichText::new(row.app.as_str()).strong());
                ui.label(format::bytes(row.sent));
                ui.label(format::bytes(row.received));
                ui.end_row();
            }
        });
    }
}

fn metric(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::MUTED));
        ui.label(RichText::new(value).size(25.0).strong().color(theme::TEXT));
    });
}

fn section(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.add_space(24.0);
    ui.label(RichText::new(title).size(19.0).strong());
    ui.label(RichText::new(detail).color(theme::MUTED));
    ui.add_space(10.0);
}

fn table(ui: &mut egui::Ui, id: &str, columns: &[&str], rows: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::horizontal()
        .id_salt((id, "scroll"))
        .show(ui, |ui| {
            egui::Grid::new(id)
                .striped(true)
                .num_columns(columns.len())
                .min_col_width(90.0)
                .spacing([24.0, 12.0])
                .show(ui, |ui| {
                    for title in columns {
                        ui.label(RichText::new(*title).color(theme::MUTED).small());
                    }
                    ui.end_row();
                    rows(ui);
                });
        });
}
