use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::{
    inspection::Inspection,
    network::{AppTraffic, Connection, Protocol},
    traffic::TrafficSnapshot,
};

struct RequestSummary {
    at: i64,
    process: String,
    method: String,
    url: String,
    status: Option<u16>,
}

pub fn show(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    history: &[AppTraffic],
    inspection: &Inspection,
    search: &mut String,
    selected_app: &mut Option<String>,
    action_message: &mut Option<String>,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(RichText::new("Network activity").size(28.0).strong());
            ui.label(
                RichText::new("Live traffic, recent flows and saved totals on this device.")
                    .color(theme::MUTED),
            );
            ui.add_space(18.0);
            if let Some(error) = &live.error {
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::DANGER))
                    .corner_radius(6)
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Live capture unavailable")
                                .strong()
                                .color(theme::DANGER),
                        );
                        ui.label(error);
                        ui.label(
                            RichText::new("Saved traffic remains available below.")
                                .color(theme::MUTED),
                        );
                    });
                ui.add_space(12.0);
            }
            totals(ui, live);
            application_workspace(ui, live, search, selected_app, action_message);
            if let Some(message) = action_message.as_deref() {
                ui.label(RichText::new(message).color(theme::ACCENT));
            }
            http_activity(ui, inspection, search);
            saved_traffic(ui, history);
        });
}

fn totals(ui: &mut egui::Ui, live: &TrafficSnapshot) {
    let upload: i64 = live.apps.iter().map(|row| row.upload_rate).sum();
    let download: i64 = live.apps.iter().map(|row| row.download_rate).sum();
    let connections: usize = live.apps.iter().map(|row| row.connections).sum();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.columns(3, |columns| {
                metric(
                    &mut columns[0],
                    "Upload",
                    &format!("{}/s", format::bytes(upload)),
                );
                metric(
                    &mut columns[1],
                    "Download",
                    &format!("{}/s", format::bytes(download)),
                );
                metric(&mut columns[2], "Active flows", &connections.to_string());
            });
        });
}

fn application_workspace(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    search: &mut String,
    selected_app: &mut Option<String>,
    action_message: &mut Option<String>,
) {
    section(
        ui,
        "Applications",
        "Search and select an application. The list stays alphabetic while rates update.",
    );
    let query = search.trim().to_lowercase();
    let mut filtered: Vec<_> = live
        .apps
        .iter()
        .filter(|row| row.app.as_str().to_lowercase().contains(&query))
        .collect();
    filtered.sort_by_key(|row| row.app.as_str().to_lowercase());
    if selected_app
        .as_ref()
        .is_none_or(|name| !filtered.iter().any(|row| row.app.as_str() == name))
    {
        *selected_app = filtered.first().map(|row| row.app.as_str().to_owned());
    }
    let selected_for_detail = selected_app.clone();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_min_height(360.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Observed applications").strong());
                ui.add(
                    egui::TextEdit::singleline(search)
                        .hint_text("Search by name")
                        .desired_width(240.0),
                );
                ui.label(
                    RichText::new(format!("{} matched", filtered.len()))
                        .small()
                        .color(theme::MUTED),
                );
            });
            ui.add_space(12.0);
            if ui.available_width() >= 900.0 {
                ui.columns(2, |columns| {
                    app_rail(&mut columns[0], &filtered, selected_app, action_message);
                    app_detail(&mut columns[1], live, selected_for_detail.as_deref());
                });
            } else {
                app_rail(ui, &filtered, selected_app, action_message);
                ui.add_space(14.0);
                app_detail(ui, live, selected_for_detail.as_deref());
            }
        });
}

fn app_rail(
    ui: &mut egui::Ui,
    rows: &[&crate::traffic::AppTrafficRow],
    selected: &mut Option<String>,
    action_message: &mut Option<String>,
) {
    egui::ScrollArea::vertical()
        .id_salt("network_app_rail")
        .max_height(280.0)
        .show(ui, |ui| {
            if rows.is_empty() {
                apps::empty(
                    ui,
                    "No matching applications",
                    "Wait for traffic or try a different name.",
                );
                return;
            }
            for row in rows {
                let active = selected.as_deref() == Some(row.app.as_str());
                let response =
                    ui.selectable_label(active, RichText::new(row.app.as_str()).strong());
                if response.clicked() {
                    *selected = Some(row.app.as_str().to_owned());
                }
                let process = row.app.as_str().to_owned();
                response.context_menu(|ui| {
                    if ui.button("Relaunch through proxy").clicked() {
                        *action_message = Some(
                            match crate::launch::relaunch_application_through_proxy(
                                &process,
                                &format!("http://{}", crate::inspection::ADDRESS),
                            ) {
                                Ok(pid) => {
                                    format!("Relaunched {process} (PID {pid}) through the proxy.")
                                }
                                Err(error) => error,
                            },
                        );
                        ui.close();
                    }
                    if ui.button("Copy process name").clicked() {
                        ui.ctx().copy_text(process.clone());
                        ui.close();
                    }
                });
                ui.label(
                    RichText::new(format!(
                        "↑ {}/s   ↓ {}/s   ·   {} flows",
                        format::bytes(row.upload_rate),
                        format::bytes(row.download_rate),
                        row.connections
                    ))
                    .small()
                    .color(theme::MUTED),
                );
                ui.add_space(5.0);
            }
        });
}

fn app_detail(ui: &mut egui::Ui, live: &TrafficSnapshot, selected: Option<&str>) {
    let Some(name) = selected else {
        apps::empty(
            ui,
            "Select an application",
            "Live network details will appear here.",
        );
        return;
    };
    let Some(row) = live.apps.iter().find(|row| row.app.as_str() == name) else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name).size(20.0).strong().color(theme::ACCENT));
        ui.label(RichText::new(format!("{} active flows", row.connections)).color(theme::MUTED));
    });
    ui.add_space(7.0);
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
            "Since launch",
            &format::bytes(row.sent + row.received),
        );
    });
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
    ui.add_space(6.0);
    if connections.is_empty() {
        apps::empty(
            ui,
            "No active connections",
            "This application has no recently observed flows.",
        );
    } else {
        ui.label(RichText::new("Recently observed flows; the list is limited to the latest 200 across all applications.").small().color(theme::MUTED));
        let filter_id = egui::Id::new("network_connection_filter");
        let mut filter = ui.data_mut(|data| data.get_temp::<String>(filter_id).unwrap_or_default());
        ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter addresses or protocol"));
        ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
        let query = filter.trim().to_lowercase();
        let connections: Vec<_> = connections
            .into_iter()
            .filter(|connection| {
                connection
                    .flow
                    .protocol
                    .label()
                    .to_lowercase()
                    .contains(&query)
                    || connection
                        .flow
                        .local
                        .to_string()
                        .to_lowercase()
                        .contains(&query)
                    || connection
                        .flow
                        .remote
                        .to_string()
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        if connections.is_empty() {
            apps::empty(ui, "No matching flows", "Try another address or protocol.");
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("selected_app_connections")
            .max_height(190.0)
            .show(ui, |ui| {
                table(
                    ui,
                    "selected_app_connections_table",
                    &[
                        "Protocol",
                        "Local address",
                        "Remote address",
                        "Sent",
                        "Received",
                    ],
                    |ui| {
                        for connection in connections {
                            ui.label(
                                RichText::new(connection_kind(
                                    &connection.flow.protocol,
                                    connection.flow.remote.port(),
                                ))
                                .color(theme::ACCENT),
                            );
                            ui.label(connection.flow.local.to_string());
                            let remote = connection.flow.remote.to_string();
                            let response = ui.label(&remote);
                            response.context_menu(|ui| {
                                if ui.button("Copy address").clicked() {
                                    ui.ctx().copy_text(remote.clone());
                                    ui.close();
                                }
                            });
                            ui.label(format::bytes(connection.sent));
                            ui.label(format::bytes(connection.received));
                            ui.end_row();
                        }
                    },
                );
            });
    }
}

fn protocol_summary(ui: &mut egui::Ui, connections: &[&Connection]) {
    let mut totals = std::collections::BTreeMap::<String, (i64, i64, usize)>::new();
    for connection in connections {
        let entry = totals
            .entry(
                connection_kind(&connection.flow.protocol, connection.flow.remote.port())
                    .to_owned(),
            )
            .or_default();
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
                .inner_margin(7)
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
        (Protocol::Tcp, 80) | (Protocol::Tcp, 8080) => "TCP :80 / :8080",
        (Protocol::Tcp, 443) => "TCP :443",
        (Protocol::Tcp, _) => "TCP",
        (Protocol::Udp, _) => "UDP",
        (Protocol::Quic, _) => "QUIC",
    }
}

fn http_activity(ui: &mut egui::Ui, inspection: &Inspection, search: &str) {
    let selection_id = egui::Id::new("network_http_selected_app");
    let mut selected_app = ui.data_mut(|data| {
        data.get_temp::<Option<String>>(selection_id)
            .unwrap_or_default()
    });
    let entries: Vec<RequestSummary> = inspection
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .entries
        .iter()
        .filter(|entry| !entry.method.is_empty())
        .map(|entry| RequestSummary {
            at: entry.at,
            process: entry.process.clone(),
            method: entry.method.clone(),
            url: entry.url.clone(),
            status: entry.status,
        })
        .collect();
    section(
        ui,
        "HTTP requests by application",
        "Requests captured by the local inspection proxy, grouped by the sending application.",
    );
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_min_height(330.0);
            if entries.is_empty() {
                apps::empty(
                    ui,
                    "No HTTP requests captured",
                    "Start the proxy and route an application through it to see requests here.",
                );
                return;
            }
            let query = search.trim().to_lowercase();
            let mut apps: Vec<String> = entries
                .iter()
                .map(|entry| entry.process.clone())
                .filter(|process| process.to_lowercase().contains(&query))
                .collect();
            apps.sort();
            apps.dedup();
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} applications · {} requests",
                        apps.len(),
                        entries
                            .iter()
                            .filter(|entry| entry.process.to_lowercase().contains(&query))
                            .count()
                    ))
                    .color(theme::MUTED),
                );
                ui.label(
                    RichText::new("Uses the application search above")
                        .small()
                        .color(theme::MUTED),
                );
            });
            ui.add_space(10.0);
            let active_process = selected_app
                .as_deref()
                .filter(|selected| apps.iter().any(|app| app == selected))
                .map(str::to_owned)
                .or_else(|| apps.first().cloned());
            if ui.available_width() >= 900.0 {
                ui.columns(2, |columns| {
                    request_app_list(
                        &mut columns[0],
                        &apps,
                        active_process.as_deref(),
                        &mut selected_app,
                    );
                    request_details(&mut columns[1], &entries, active_process.as_deref());
                });
            } else {
                request_app_list(ui, &apps, active_process.as_deref(), &mut selected_app);
                ui.add_space(12.0);
                request_details(ui, &entries, active_process.as_deref());
            }
        });
    ui.data_mut(|data| data.insert_temp(selection_id, selected_app));
}

fn request_app_list(
    ui: &mut egui::Ui,
    apps: &[String],
    active: Option<&str>,
    selected: &mut Option<String>,
) {
    egui::ScrollArea::vertical()
        .id_salt("network_http_apps")
        .max_height(240.0)
        .show(ui, |ui| {
            for app in apps {
                let count = app.as_str();
                if ui
                    .selectable_label(active == Some(app.as_str()), RichText::new(app).strong())
                    .on_hover_text(format!("Requests captured from {count}"))
                    .clicked()
                {
                    *selected = Some(app.clone());
                }
            }
        });
}

fn request_details(ui: &mut egui::Ui, entries: &[RequestSummary], process: Option<&str>) {
    let Some(process) = process else {
        apps::empty(
            ui,
            "Select an application",
            "HTTP request details will appear here.",
        );
        return;
    };
    let matching: Vec<_> = entries
        .iter()
        .filter(|entry| entry.process == process)
        .rev()
        .collect();
    ui.label(
        RichText::new(process)
            .size(18.0)
            .strong()
            .color(theme::ACCENT),
    );
    ui.label(RichText::new(format!("{} captured requests", matching.len())).color(theme::MUTED));
    ui.add_space(6.0);
    egui::ScrollArea::vertical()
        .id_salt("network_http_requests")
        .max_height(240.0)
        .show(ui, |ui| {
            table(
                ui,
                "network_http_request_table",
                &["Time", "Method", "URL", "Status"],
                |ui| {
                    for entry in matching {
                        ui.label(format::local_time(entry.at));
                        ui.label(RichText::new(&entry.method).color(theme::ACCENT));
                        ui.label(RichText::new(&entry.url).color(theme::TEXT));
                        ui.label(
                            entry
                                .status
                                .map_or_else(|| "Pending".to_owned(), |status| status.to_string()),
                        );
                        ui.end_row();
                    }
                },
            );
        });
}

fn saved_traffic(ui: &mut egui::Ui, history: &[AppTraffic]) {
    section(ui, "Saved traffic", "All-time totals written periodically.");
    if history.is_empty() {
        apps::empty(
            ui,
            "No saved traffic yet",
            "Recorded traffic will appear here after it is saved.",
        );
        return;
    }
    table(
        ui,
        "traffic_history",
        &["Application", "Sent", "Received"],
        |ui| {
            for row in history {
                ui.label(RichText::new(row.app.as_str()).strong());
                ui.label(format::bytes(row.sent));
                ui.label(format::bytes(row.received));
                ui.end_row();
            }
        },
    );
}

fn metric(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::MUTED));
        ui.label(RichText::new(value).size(23.0).strong().color(theme::TEXT));
    });
}

fn section(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.add_space(20.0);
    ui.label(RichText::new(title).size(19.0).strong());
    ui.label(RichText::new(detail).color(theme::MUTED));
    ui.add_space(9.0);
}

fn table(ui: &mut egui::Ui, id: &str, columns: &[&str], rows: impl FnOnce(&mut egui::Ui)) {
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
