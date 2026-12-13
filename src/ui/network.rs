use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::{
    config::{CONNECTION_INACTIVITY, MAX_LISTED_CONNECTIONS},
    inspection::Inspection,
    network::{AppTraffic, Connection, Protocol},
    traffic::{TrafficSnapshot, UNATTRIBUTED},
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
                RichText::new(
                    "Observed from packets on this device and grouped by the application that owns each connection. \
                     Saved totals come from the local database.",
                )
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
                            RichText::new(
                                "Live figures are unavailable until capture works. \
                                 Saved traffic remains available below.",
                            )
                            .color(theme::MUTED),
                        );
                    });
                ui.add_space(12.0);
            }
            totals(ui, live);
            application_workspace(ui, live, search, selected_app, action_message);
            let mut dismiss = false;
            if let Some(message) = action_message.as_deref() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(message).color(theme::ACCENT));
                    dismiss = ui.small_button("Dismiss").clicked();
                });
            }
            if dismiss {
                *action_message = None;
            }
            http_activity(ui, inspection, search);
            saved_traffic(ui, history);
        });
}

fn totals(ui: &mut egui::Ui, live: &TrafficSnapshot) {
    let upload: i64 = live.apps.iter().map(|row| row.upload_rate).sum();
    let download: i64 = live.apps.iter().map(|row| row.download_rate).sum();
    let connections: usize = live.apps.iter().map(|row| row.connections).sum();
    // A dash, not zero: zero would claim the network is idle when nothing is being captured.
    let unavailable = live.error.is_some();
    let show = |value: String| if unavailable { "—".to_owned() } else { value };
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
                    &show(format!("{}/s", format::bytes(upload))),
                );
                metric(
                    &mut columns[1],
                    "Download",
                    &show(format!("{}/s", format::bytes(download))),
                );
                metric(
                    &mut columns[2],
                    "Active flows",
                    &show(connections.to_string()),
                );
            });
            ui.add_space(4.0);
            let note = if unavailable {
                "Live capture is not running, so no rates are shown.".to_owned()
            } else if live.apps.is_empty() {
                "No traffic observed yet. Figures appear once packets are captured.".to_owned()
            } else {
                format!(
                    "Totals across all applications. Rates are averaged between updates; \
                     a flow is a connection seen in the last {CONNECTION_INACTIVITY} s."
                )
            };
            ui.label(RichText::new(note).small().color(theme::MUTED));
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
        "Search and select an application; right-click one for actions. The list stays alphabetic while rates update.",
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
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Observed applications").strong());
                ui.add(
                    egui::TextEdit::singleline(search)
                        .hint_text("Search by name")
                        .desired_width(240.0),
                );
                if !query.is_empty() && ui.small_button("Clear").clicked() {
                    search.clear();
                }
                ui.label(
                    RichText::new(if query.is_empty() {
                        format!("{} applications", live.apps.len())
                    } else {
                        format!("{} of {} match", filtered.len(), live.apps.len())
                    })
                    .small()
                    .color(theme::MUTED),
                );
            });
            ui.add_space(12.0);
            let empty = RailEmpty {
                total: live.apps.len(),
                unavailable: live.error.is_some(),
                query: &query,
            };
            if ui.available_width() >= 900.0 {
                ui.columns(2, |columns| {
                    app_rail(
                        &mut columns[0],
                        &filtered,
                        &empty,
                        selected_app,
                        action_message,
                    );
                    app_detail(&mut columns[1], live, selected_for_detail.as_deref());
                });
            } else {
                app_rail(ui, &filtered, &empty, selected_app, action_message);
                ui.add_space(14.0);
                app_detail(ui, live, selected_for_detail.as_deref());
            }
        });
}

/// Why the application list may be empty, so each cause gets its own message.
struct RailEmpty<'a> {
    total: usize,
    unavailable: bool,
    query: &'a str,
}

fn app_rail(
    ui: &mut egui::Ui,
    rows: &[&crate::traffic::AppTrafficRow],
    empty: &RailEmpty,
    selected: &mut Option<String>,
    action_message: &mut Option<String>,
) {
    egui::ScrollArea::vertical()
        .id_salt("network_app_rail")
        .max_height(280.0)
        .show(ui, |ui| {
            if rows.is_empty() {
                if empty.total > 0 {
                    apps::empty(
                        ui,
                        &format!("No applications match “{}”", empty.query),
                        "Try another name, or clear the search.",
                    );
                } else if empty.unavailable {
                    apps::empty(
                        ui,
                        "No live data",
                        "Live capture is unavailable. Saved traffic is shown below.",
                    );
                } else {
                    apps::empty(
                        ui,
                        "No traffic observed yet",
                        "Applications appear here once their packets are captured.",
                    );
                }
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
                if process == UNATTRIBUTED {
                    response
                        .on_hover_text("Traffic that could not be matched to a running process");
                } else {
                    response.context_menu(|ui| {
                        if ui.button("Relaunch through proxy").clicked() {
                            *action_message = Some(
                                match crate::launch::relaunch_application_through_proxy(
                                    &process,
                                    &format!("http://{}", crate::inspection::ADDRESS),
                                ) {
                                    Ok(pid) => format!(
                                        "Relaunched {process} (PID {pid}) through the proxy."
                                    ),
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
                }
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
    if name == UNATTRIBUTED {
        ui.label(
            RichText::new("Packets that could not be matched to a process.")
                .small()
                .color(theme::MUTED),
        );
    }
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
            "Total since AppWatch started",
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
                .map_or(name == UNATTRIBUTED, |app| app.as_str() == name)
        })
        .collect();
    protocol_summary(ui, &connections);
    ui.add_space(6.0);
    if connections.is_empty() {
        if row.connections > 0 {
            apps::empty(
                ui,
                "Flows not listed",
                &format!(
                    "{} active flows exist, but only the latest {MAX_LISTED_CONNECTIONS} across all applications are listed.",
                    row.connections
                ),
            );
        } else {
            apps::empty(
                ui,
                "No active flows",
                &format!(
                    "No flows seen in the last {CONNECTION_INACTIVITY} s. The totals above still count earlier traffic."
                ),
            );
        }
    } else {
        let note = if connections.len() < row.connections {
            format!(
                "Showing {} of {} active flows: only the latest {MAX_LISTED_CONNECTIONS} across all applications are listed, \
                 so protocol totals cover listed flows only.",
                connections.len(),
                row.connections
            )
        } else {
            "Observed bytes per flow, newest first.".to_owned()
        };
        ui.label(RichText::new(note).small().color(theme::MUTED));
        // Per application, so a filter typed for one app never silently hides another's flows.
        let filter_id = egui::Id::new(("network_connection_filter", name));
        let mut filter = ui.data_mut(|data| data.get_temp::<String>(filter_id).unwrap_or_default());
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut filter).hint_text("Filter addresses or protocol"),
            );
            if !filter.is_empty() && ui.small_button("Clear").clicked() {
                filter.clear();
            }
        });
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
            apps::empty(
                ui,
                &format!("No flows match “{}”", filter.trim()),
                "Try another address or protocol, or clear the filter.",
            );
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
        (Protocol::Quic, _) => "QUIC (likely)",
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
            if entries.is_empty() {
                apps::empty(
                    ui,
                    "No HTTP requests captured",
                    "Only traffic sent through the local proxy appears here. Right-click an application above to relaunch it through the proxy.",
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
            if apps.is_empty() {
                apps::empty(
                    ui,
                    &format!("No requests from applications matching “{}”", search.trim()),
                    &format!(
                        "{} captured requests are hidden by the application search above.",
                        entries.len()
                    ),
                );
                return;
            }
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
                        &entries,
                        active_process.as_deref(),
                        &mut selected_app,
                    );
                    request_details(&mut columns[1], &entries, active_process.as_deref());
                });
            } else {
                request_app_list(
                    ui,
                    &apps,
                    &entries,
                    active_process.as_deref(),
                    &mut selected_app,
                );
                ui.add_space(12.0);
                request_details(ui, &entries, active_process.as_deref());
            }
        });
    ui.data_mut(|data| data.insert_temp(selection_id, selected_app));
}

fn request_app_list(
    ui: &mut egui::Ui,
    apps: &[String],
    entries: &[RequestSummary],
    active: Option<&str>,
    selected: &mut Option<String>,
) {
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    for entry in entries {
        *counts.entry(entry.process.as_str()).or_default() += 1;
    }
    egui::ScrollArea::vertical()
        .id_salt("network_http_apps")
        .max_height(240.0)
        .show(ui, |ui| {
            for app in apps {
                if ui
                    .selectable_label(active == Some(app.as_str()), RichText::new(app).strong())
                    .clicked()
                {
                    *selected = Some(app.clone());
                }
                let count = counts.get(app.as_str()).copied().unwrap_or_default();
                ui.label(
                    RichText::new(format!(
                        "{count} {}",
                        if count == 1 { "request" } else { "requests" }
                    ))
                    .small()
                    .color(theme::MUTED),
                );
                ui.add_space(5.0);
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
    ui.label(
        RichText::new(format!(
            "{} captured requests, newest first",
            matching.len()
        ))
        .color(theme::MUTED),
    );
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
                        match entry.status {
                            Some(status) if status >= 400 => {
                                ui.label(RichText::new(status.to_string()).color(theme::DANGER))
                            }
                            Some(status) => ui.label(status.to_string()),
                            None => ui
                                .label(RichText::new("Pending").color(theme::MUTED))
                                .on_hover_text("No response recorded yet"),
                        };
                        ui.end_row();
                    }
                },
            );
        });
}

fn saved_traffic(ui: &mut egui::Ui, history: &[AppTraffic]) {
    section(
        ui,
        "Saved traffic",
        "All-time totals from the local database. Live traffic is saved periodically, so the newest bytes may not appear yet.",
    );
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
