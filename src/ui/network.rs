use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::{
    common::config::{CONNECTION_INACTIVITY, MAX_LISTED_CONNECTIONS},
    inspection::Inspection,
    traffic::network::{AppTraffic, Connection},
    platform::ProcessEntry,
    traffic::{ConnectionRecord, TrafficSnapshot, UNATTRIBUTED},
};

use crate::presentation::processes::{
    PROCESS_SNAPSHOT_REFRESH, ProcessListRow, connections_for_process, merge_processes,
    process_matches, traffic_line,
};

use crate::presentation::{
    network::{connection_kind, protocol_totals},
    request_filter::{RequestGroups, RequestSummary, group_requests, validate_filter},
};

pub fn show(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    running: &[ProcessEntry],
    history: &[AppTraffic],
    connections: &[ConnectionRecord],
    inspection: &Inspection,
    vm: &mut crate::presentation::network::NetworkViewModel,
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
            // Storage trouble, not capture trouble: the packets are still being counted,
            // so this reads as a warning rather than the capture failure above.
            if let Some(warning) = &live.history_warning {
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::WARNING))
                    .corner_radius(6)
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Saved traffic is falling behind")
                                .strong()
                                .color(theme::WARNING),
                        );
                        ui.label(warning);
                        ui.label(
                            RichText::new(
                                "Live capture continues. Some history may be delayed or lost; \
                                 see the message above for details.",
                            )
                            .color(theme::MUTED),
                        );
                    });
                ui.add_space(12.0);
            }
            totals(ui, live);
            application_workspace(ui, live, &mut vm.search, &mut vm.selected_app, &mut vm.action_message, &mut vm.pending_relaunch);
            let mut dismiss = false;
            if let Some(message) = vm.action_message.as_deref() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(message).color(theme::ACCENT));
                    dismiss = ui.small_button("Dismiss").clicked();
                });
            }
            if dismiss {
                vm.action_message = None;
            }
            process_workspace(ui, live, running, &mut vm.process_search, &mut vm.selected_process);
            http_activity(ui, inspection, &vm.search, &mut vm.request_filter, &mut vm.request_app);
            saved_traffic(ui, history);
            saved_connections(ui, connections);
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
    pending: &mut String,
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
                        pending,
                    );
                    app_detail(&mut columns[1], live, selected_for_detail.as_deref());
                });
            } else {
                app_rail(ui, &filtered, &empty, selected_app, action_message, pending);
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
    pending: &mut String,
) {
    // Relaunching stops a running process, so the choice is confirmed before it is made.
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
                        if ui
                            .button(RichText::new("Relaunch through proxy…"))
                            .clicked()
                        {
                            *pending = process.clone();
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
    if !pending.is_empty() {
        egui::Frame::new()
            .fill(theme::PANEL)
            .stroke(egui::Stroke::new(1.0, theme::DANGER))
            .corner_radius(6)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!("Relaunch {pending} through the proxy?"))
                        .strong()
                        .color(theme::DANGER),
                );
                ui.label(
                    RichText::new(
                        "This force-closes the running process and starts it again through the \
                         proxy without its original arguments, so unsaved work is lost.",
                    )
                    .small()
                    .color(theme::MUTED),
                );
                ui.horizontal(|ui| {
                    if ui.button("Relaunch").clicked() {
                        *action_message =
                            Some(crate::presentation::network::relaunch_application(pending));
                        pending.clear();
                    }
                    if ui.button("Cancel").clicked() {
                        pending.clear();
                    }
                });
            });
    }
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
                flow_table(ui, "selected_app_connections_table", &connections)
            });
    }
}

/// The flow table shared by the application and per-process detail panes.
fn flow_table(ui: &mut egui::Ui, id: &str, connections: &[&Connection]) {
    table(
        ui,
        id,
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
}

/// The per-process view: every running process, plus processes observed transferring even
/// when the snapshot no longer lists them. One row per PID and executable.
fn process_workspace(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    running: &[ProcessEntry],
    search: &mut String,
    selection: &mut Option<(u32, String)>,
) {
    let rows = merge_processes(running, &live.processes);
    section(
        ui,
        "Processes",
        &format!(
            "Every process running on this device, refreshed at most every {} seconds, plus any \
             process observed transferring in the last {CONNECTION_INACTIVITY} s even if it has \
             since exited. Rates come from captured packets, so while live capture is down they \
             are shown as dashes rather than zeros. Connection records are saved locally.",
            PROCESS_SNAPSHOT_REFRESH.as_secs()
        ),
    );
    let mut filter = search.clone();
    let mut selected = selection.clone();
    let query = filter.trim().to_lowercase();
    let filtered: Vec<&ProcessListRow> = rows
        .iter()
        .filter(|row| process_matches(row.pid, &row.app, &query))
        .collect();
    // Observed rows keep the snapshot's busiest-first order, idle running rows follow it.
    if selected.as_ref().is_none_or(|(pid, app)| {
        !filtered
            .iter()
            .any(|row| row.pid == *pid && row.app == *app)
    }) {
        selected = filtered.first().map(|row| (row.pid, row.app.clone()));
    }
    let selected_for_detail = selected.clone();
    let unavailable = live.error.is_some();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Processes on this device").strong());
                ui.add(
                    egui::TextEdit::singleline(&mut filter)
                        .hint_text("Search by PID or app")
                        .desired_width(240.0),
                );
                if !filter.is_empty() && ui.small_button("Clear").clicked() {
                    filter.clear();
                }
                let transferring = rows.iter().filter(|row| row.traffic.is_some()).count();
                ui.label(
                    RichText::new(if query.is_empty() {
                        format!("{} processes · {} transferring", rows.len(), transferring)
                    } else {
                        format!("{} of {} match", filtered.len(), rows.len())
                    })
                    .small()
                    .color(theme::MUTED),
                );
            });
            ui.add_space(12.0);
            if rows.is_empty() {
                if live.error.is_some() {
                    apps::empty(
                        ui,
                        "No live data",
                        "Live capture is unavailable. Saved traffic is shown below.",
                    );
                } else {
                    apps::empty(
                        ui,
                        "No processes listed",
                        "Running processes appear here as soon as the process snapshot is taken.",
                    );
                }
                return;
            }
            if filtered.is_empty() {
                apps::empty(
                    ui,
                    &format!("No processes match “{}”", filter.trim()),
                    "Try a PID or an application name, or clear the search.",
                );
                return;
            }
            if ui.available_width() >= 900.0 {
                ui.columns(2, |columns| {
                    process_rail(&mut columns[0], &filtered, unavailable, &mut selected);
                    process_detail(&mut columns[1], live, &rows, selected_for_detail.as_ref());
                });
            } else {
                process_rail(ui, &filtered, unavailable, &mut selected);
                ui.add_space(14.0);
                process_detail(ui, live, &rows, selected_for_detail.as_ref());
            }
        });
    *search = filter;
    *selection = selected;
}

fn process_rail(
    ui: &mut egui::Ui,
    rows: &[&ProcessListRow],
    unavailable: bool,
    selected: &mut Option<(u32, String)>,
) {
    egui::ScrollArea::vertical()
        .id_salt("network_process_rail")
        .max_height(280.0)
        .show(ui, |ui| {
            for row in rows {
                let active = selected
                    .as_ref()
                    .is_some_and(|(pid, app)| *pid == row.pid && app == &row.app);
                let name = if row.running {
                    format!("{} · PID {}", row.app, row.pid)
                } else {
                    format!("{} · PID {} · not running", row.app, row.pid)
                };
                let response = ui
                    .horizontal(|ui| {
                        if let Some(icon) = super::process_icons::icon(ui.ctx(), row.pid, &row.app)
                        {
                            ui.image((icon.id(), egui::vec2(20.0, 20.0)));
                        } else {
                            ui.allocate_space(egui::vec2(20.0, 20.0));
                        }
                        ui.selectable_label(active, RichText::new(name).strong())
                    })
                    .inner;
                if response.clicked() {
                    *selected = Some((row.pid, row.app.clone()));
                }
                // Copying only: a process row is observational, so nothing here is acted on.
                response.context_menu(|ui| {
                    if ui.button("Copy PID").clicked() {
                        ui.ctx().copy_text(row.pid.to_string());
                        ui.close();
                    }
                    if ui.button("Copy process name").clicked() {
                        ui.ctx().copy_text(row.app.clone());
                        ui.close();
                    }
                });
                let line = ui.label(
                    RichText::new(traffic_line(row, unavailable))
                        .small()
                        .color(theme::MUTED),
                );
                if !row.running {
                    line.on_hover_text(
                        "Observed transferring, but absent from the latest process snapshot: it \
                         may have exited, or the snapshot may be up to 10 seconds old.",
                    );
                }
                ui.add_space(5.0);
            }
        });
}

fn process_detail(
    ui: &mut egui::Ui,
    live: &TrafficSnapshot,
    rows: &[ProcessListRow],
    selected: Option<&(u32, String)>,
) {
    let Some((pid, app)) = selected else {
        apps::empty(
            ui,
            "Select a process",
            "Live per-process details will appear here.",
        );
        return;
    };
    let Some(row) = rows.iter().find(|row| row.pid == *pid && row.app == *app) else {
        apps::empty(
            ui,
            "Process no longer listed",
            "It has neither traffic nor a place in the process list, so its live totals are no longer shown.",
        );
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{} · PID {}", row.app, pid))
                .size(20.0)
                .strong()
                .color(theme::ACCENT),
        );
        match row.traffic {
            Some(traffic) => ui.label(
                RichText::new(format!("{} active flows", traffic.connections)).color(theme::MUTED),
            ),
            None => ui.label(RichText::new("running").color(theme::MUTED)),
        }
    });
    if !row.running {
        ui.label(
            RichText::new(
                "Not in the latest process snapshot: it may have exited, or the snapshot may be \
                 up to 10 seconds old.",
            )
            .small()
            .color(theme::MUTED),
        );
    }
    let Some(traffic) = row.traffic else {
        ui.label(
            RichText::new(if live.error.is_some() {
                "Live capture is unavailable, so no traffic can be measured for this process."
            } else {
                "This process is running, but no packets have been attributed to it since \
                 AppWatch started."
            })
            .small()
            .color(theme::MUTED),
        );
        return;
    };
    ui.label(
        RichText::new(
            "Live traffic attributed to this process: totals cover only the time it has been \
             seen. Individual connection records are saved locally.",
        )
        .small()
        .color(theme::MUTED),
    );
    ui.add_space(7.0);
    // Dashes, not zeros: while capture is down a zero rate would claim the process is idle.
    let (upload, download) = if live.error.is_some() {
        ("—".to_owned(), "—".to_owned())
    } else {
        (
            format!("{}/s", format::bytes(traffic.upload_rate)),
            format!("{}/s", format::bytes(traffic.download_rate)),
        )
    };
    ui.columns(3, |columns| {
        metric(&mut columns[0], "Upload", &upload);
        metric(&mut columns[1], "Download", &download);
        metric(
            &mut columns[2],
            "Total while observed",
            &format::bytes(traffic.sent + traffic.received),
        );
    });
    let connections = connections_for_process(&live.connections, traffic);
    protocol_summary(ui, &connections);
    ui.add_space(6.0);
    if connections.is_empty() {
        if traffic.connections > 0 {
            apps::empty(
                ui,
                "Flows not listed",
                &format!(
                    "{} active flows exist, but only the latest {MAX_LISTED_CONNECTIONS} across all applications are listed.",
                    traffic.connections
                ),
            );
        } else {
            apps::empty(
                ui,
                "No active flows",
                &format!(
                    "No flows seen in the last {CONNECTION_INACTIVITY} s for this process. \
                     Totals above cover only what was observed while it was listed."
                ),
            );
        }
        return;
    }
    let note = if connections.len() < traffic.connections {
        format!(
            "Showing {} of {} active flows: only the latest {MAX_LISTED_CONNECTIONS} across all applications are listed, \
             so protocol totals cover listed flows only.",
            connections.len(),
            traffic.connections
        )
    } else {
        "Observed bytes per flow, newest first.".to_owned()
    };
    ui.label(RichText::new(note).small().color(theme::MUTED));
    egui::ScrollArea::vertical()
        .id_salt("selected_process_connections")
        .max_height(190.0)
        .show(ui, |ui| {
            flow_table(ui, "selected_process_connections_table", &connections)
        });
}

fn protocol_summary(ui: &mut egui::Ui, connections: &[&Connection]) {
    ui.horizontal_wrapped(|ui| {
        for (kind, totals) in protocol_totals(connections) {
            egui::Frame::new()
                .fill(theme::PANEL_ALT)
                .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
                .corner_radius(4)
                .inner_margin(7)
                .show(ui, |ui| {
                    ui.label(RichText::new(kind).strong().color(theme::ACCENT));
                    ui.label(
                        RichText::new(format!(
                            "{} flows · ↑ {} · ↓ {}",
                            totals.flows,
                            format::bytes(totals.sent),
                            format::bytes(totals.received)
                        ))
                        .small()
                        .color(theme::MUTED),
                    );
                });
        }
    });
}

fn http_activity(
    ui: &mut egui::Ui,
    inspection: &Inspection,
    search: &str,
    request_filter: &mut String,
    request_app: &mut Option<String>,
) {
    let mut selected_app = request_app.clone();
    let mut filter = request_filter.clone();
    let entries = crate::presentation::request_filter::snapshot(inspection);
    section(
        ui,
        "HTTP requests by application",
        "Requests captured by the local inspection proxy, grouped by the sending application. \
         Filter with process:, host:, method:, status:, protocol:, ip:, port: or ja4:; a plain \
         word matches any field. ip: only matches a host the request itself wrote as an address: \
         requests store no resolved remote IP.",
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
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut filter)
                        .hint_text("Filter: process:Discord.exe host:example.com status:500")
                        .desired_width(320.0),
                );
                if !filter.is_empty() && ui.small_button("Clear").clicked() {
                    filter.clear();
                }
            });
            if let Err(error) = validate_filter(&filter) {
                ui.label(RichText::new(error).small().color(theme::DANGER));
            }
            let RequestGroups {
                matched,
                apps,
                active: active_process,
                narrowed,
            } = group_requests(&entries, search, &filter, selected_app.as_deref());
            if matched.is_empty() {
                if !filter.trim().is_empty() {
                    apps::empty(
                        ui,
                        &format!("No requests match “{}”", filter.trim()),
                        "Try another field or value, or clear the filter.",
                    );
                } else {
                    apps::empty(
                        ui,
                        &format!("No requests from applications matching “{}”", search.trim()),
                        &format!(
                            "{} captured requests are hidden by the application search above.",
                            entries.len()
                        ),
                    );
                }
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} applications · {} of {} requests",
                        apps.len(),
                        matched.len(),
                        entries.len()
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
            if ui.available_width() >= 900.0 {
                ui.columns(2, |columns| {
                    request_app_list(
                        &mut columns[0],
                        &apps,
                        &matched,
                        active_process.as_deref(),
                        &mut selected_app,
                    );
                    request_details(
                        &mut columns[1],
                        &matched,
                        active_process.as_deref(),
                        narrowed,
                    );
                });
            } else {
                request_app_list(
                    ui,
                    &apps,
                    &matched,
                    active_process.as_deref(),
                    &mut selected_app,
                );
                ui.add_space(12.0);
                request_details(ui, &matched, active_process.as_deref(), narrowed);
            }
        });
    *request_filter = filter;
    *request_app = selected_app;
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

fn request_details(
    ui: &mut egui::Ui,
    entries: &[RequestSummary],
    process: Option<&str>,
    narrowed: bool,
) {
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
            "{} {}, newest first",
            matching.len(),
            if narrowed {
                "matching requests"
            } else {
                "captured requests"
            }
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

fn saved_connections(ui: &mut egui::Ui, connections: &[ConnectionRecord]) {
    section(
        ui,
        "Saved connections",
        "The latest connections saved by this and earlier runs, newest first. Totals are the last saved values.",
    );
    if connections.is_empty() {
        apps::empty(
            ui,
            "No saved connections yet",
            "Connections are saved while capture runs.",
        );
        return;
    }
    table(
        ui,
        "saved_connections",
        &["Started", "Application", "PID", "Protocol", "Remote", "Sent", "Received"],
        |ui| {
            for connection in connections {
                ui.label(format::local_time(connection.start));
                ui.label(RichText::new(connection.app.as_ref().map_or(UNATTRIBUTED, |app| app.as_str())).strong());
                ui.label(connection.pid.map_or_else(|| "—".to_owned(), |pid| pid.to_string()));
                ui.label(connection.protocol.label());
                ui.label(connection.remote.to_string());
                ui.label(format::bytes(connection.sent));
                ui.label(format::bytes(connection.received));
                ui.end_row();
            }
        },
    );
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
