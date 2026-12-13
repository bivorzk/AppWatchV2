use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::{
    config::{CONNECTION_INACTIVITY, MAX_LISTED_CONNECTIONS},
    inspection::{Entry, Inspection},
    network::{AppTraffic, Connection, Protocol},
    traffic::{TrafficSnapshot, UNATTRIBUTED},
};

#[derive(Clone)]
struct RequestSummary {
    at: i64,
    process: String,
    method: String,
    url: String,
    status: Option<u16>,
    /// Host part of the request target: the URL authority, or the Host header when the URL has none.
    host: String,
    /// The port written on the request, or the default for its scheme.
    port: Option<u16>,
    /// Lowercase scheme: the URL's when it carries one, otherwise the connection's.
    protocol: String,
    ja4: Option<String>,
}

impl From<&Entry> for RequestSummary {
    fn from(entry: &Entry) -> Self {
        let (host, port, protocol) = request_target(
            &entry.url,
            &entry.headers,
            entry.websocket,
            entry.tls,
        );
        Self {
            at: entry.at,
            process: entry.process.clone(),
            method: entry.method.clone(),
            url: entry.url.clone(),
            status: entry.status,
            host,
            port,
            protocol,
            ja4: entry.ja4.clone(),
        }
    }
}

/// Host, port and scheme of a captured request: from the URL when it carries an authority,
/// from the Host header when it does not, and from the connection when neither does.
fn request_target(
    url: &str,
    headers: &[(String, String)],
    websocket: bool,
    tls: bool,
) -> (String, Option<u16>, String) {
    let scheme = url_scheme(url).unwrap_or_default();
    let (url_host, url_port) = url_authority(url).map(split_authority).unwrap_or_default();
    let (header_host, header_port) = header_value(headers, "host")
        .or_else(|| header_value(headers, ":authority"))
        .map(|value| split_authority(value.trim()))
        .unwrap_or_default();
    let host = if url_host.is_empty() {
        header_host
    } else {
        url_host
    };
    let protocol = protocol_for(&scheme, websocket, tls);
    let port = url_port.or(header_port).or_else(|| default_port(&protocol));
    (host, port, protocol)
}

fn url_scheme(url: &str) -> Option<&str> {
    let (scheme, _) = url.split_once("://")?;
    let valid = !scheme.is_empty()
        && scheme.starts_with(|character: char| character.is_ascii_alphabetic())
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        });
    valid.then_some(scheme)
}

fn url_authority(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    (!authority.is_empty()).then_some(authority)
}

/// Splits `user@host:port`, with bracketed IPv6, into a host and an explicit port.
fn split_authority(authority: &str) -> (String, Option<u16>) {
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, tail)| tail);
    if let Some(rest) = host_port.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').unwrap_or((rest, ""));
        return (
            host.to_owned(),
            tail.strip_prefix(':').and_then(|port| port.parse().ok()),
        );
    }
    match host_port.split_once(':') {
        Some((host, port)) => (host.to_owned(), port.parse().ok()),
        None => (host_port.to_owned(), None),
    }
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// The scheme of a tunnelled or origin-form request, which carries no URL scheme of its own:
/// the TLS handshake proves HTTPS, and an upgrade header proves a websocket.
fn protocol_for(scheme: &str, websocket: bool, tls: bool) -> String {
    let base = if scheme.is_empty() {
        if tls { "https" } else { "http" }
    } else {
        scheme
    };
    let base = base.to_lowercase();
    if websocket {
        return match base.as_str() {
            "https" | "wss" => "wss",
            _ => "ws",
        }
        .to_owned();
    }
    base
}

fn default_port(protocol: &str) -> Option<u16> {
    match protocol {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

/// Fields the request filter understands, in the order they are offered.
const FILTER_KEYS: [&str; 8] = [
    "process", "host", "method", "status", "protocol", "ip", "port", "ja4",
];

/// Rejects a filter the request list cannot honour, so a typo is reported instead of hiding everything.
fn validate_filter(filter: &str) -> Result<(), String> {
    for token in filter
        .split_whitespace()
        .filter(|token| token.contains(':'))
    {
        let (key, value) = token.split_once(':').unwrap_or_default();
        if !FILTER_KEYS.contains(&key.to_lowercase().as_str()) {
            let keys = FILTER_KEYS
                .iter()
                .map(|key| format!("{key}:"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("Unknown filter ‘{key}’. Try {keys}."));
        }
        if matches!(key.to_lowercase().as_str(), "status" | "port") && value.parse::<u16>().is_err()
        {
            return Err(format!("‘{value}’ is not a valid {key} number."));
        }
    }
    Ok(())
}

/// Every whitespace-separated term must hold; a term without a field searches the whole request.
fn matches_filter(entry: &RequestSummary, filter: &str) -> bool {
    if filter.trim().is_empty() {
        return true;
    }
    let status = entry
        .status
        .map_or_else(String::new, |status| status.to_string());
    let searchable = format!(
        "{} {} {} {} {} {} {}",
        entry.process,
        entry.method,
        entry.url,
        entry.host,
        entry.protocol,
        status,
        entry.ja4.as_deref().unwrap_or_default()
    )
    .to_lowercase();
    filter.split_whitespace().all(|token| {
        let token = token.to_lowercase();
        let Some((key, value)) = token.split_once(':') else {
            return searchable.contains(&token);
        };
        match key {
            "process" => entry.process.to_lowercase().contains(value),
            "host" => entry.host.to_lowercase().contains(value),
            "method" => entry.method.eq_ignore_ascii_case(value),
            "status" => entry
                .status
                .is_some_and(|status| status.to_string() == value),
            "protocol" => entry.protocol.contains(value),
            // Only hosts written as addresses can be matched as addresses.
            "ip" => {
                entry.host.parse::<std::net::IpAddr>().is_ok()
                    && entry.host.to_lowercase().contains(value)
            }
            "port" => entry.port.is_some_and(|port| port.to_string() == value),
            "ja4" => entry
                .ja4
                .as_ref()
                .is_some_and(|ja4| ja4.to_lowercase().contains(value)),
            _ => false,
        }
    })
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
    // Relaunching stops a running process, so the choice is confirmed before it is made.
    let pending_id = egui::Id::new("network_relaunch_pending");
    let mut pending = ui
        .data_mut(|data| data.get_temp::<String>(pending_id))
        .unwrap_or_default();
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
                            pending = process.clone();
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
                        *action_message = Some(
                            match crate::launch::relaunch_application_through_proxy(
                                &pending,
                                &format!("http://{}", crate::inspection::ADDRESS),
                            ) {
                                Ok(_) => format!("Relaunched {pending} through the proxy."),
                                Err(error) => error,
                            },
                        );
                        pending.clear();
                    }
                    if ui.button("Cancel").clicked() {
                        pending.clear();
                    }
                });
            });
    }
    ui.data_mut(|data| data.insert_temp(pending_id, pending));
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
    let filter_id = egui::Id::new("network_http_filter");
    let mut selected_app = ui.data_mut(|data| {
        data.get_temp::<Option<String>>(selection_id)
            .unwrap_or_default()
    });
    let mut filter = ui.data_mut(|data| data.get_temp::<String>(filter_id).unwrap_or_default());
    let entries: Vec<RequestSummary> = inspection
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .entries
        .iter()
        .filter(|entry| !entry.method.is_empty())
        .map(RequestSummary::from)
        .collect();
    section(
        ui,
        "HTTP requests by application",
        "Requests captured by the local inspection proxy, grouped by the sending application. \
         Filter with process:, host:, method:, status:, protocol:, ip:, port: or ja4:; a plain \
         word matches any field.",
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
            let query = search.trim().to_lowercase();
            let matched: Vec<RequestSummary> = entries
                .iter()
                .filter(|entry| {
                    entry.process.to_lowercase().contains(&query) && matches_filter(entry, &filter)
                })
                .cloned()
                .collect();
            ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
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
            let mut apps: Vec<String> = matched
                .iter()
                .map(|entry| entry.process.clone())
                .collect();
            apps.sort();
            apps.dedup();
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
            let active_process = selected_app
                .as_deref()
                .filter(|selected| apps.iter().any(|app| app == selected))
                .map(str::to_owned)
                .or_else(|| apps.first().cloned());
            let narrowed = !query.is_empty() || !filter.trim().is_empty();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn summary() -> RequestSummary {
        let (host, port, protocol) = request_target(
            "https://example.com:8443/api?v=1",
            &headers(&[("host", "example.com:8443")]),
            false,
            true,
        );
        RequestSummary {
            at: 1_700_000_000,
            process: "Discord.exe".to_owned(),
            method: "GET".to_owned(),
            url: "https://example.com:8443/api?v=1".to_owned(),
            status: Some(200),
            host,
            port,
            protocol,
            ja4: Some("t13d1516h2_0123_4567".to_owned()),
        }
    }

    #[test]
    fn request_target_reads_the_url_authority_and_falls_back_to_the_host_header() {
        let (host, port, protocol) =
            request_target("https://user@example.com:8443/a?b=1", &[], false, true);
        assert_eq!(host, "example.com");
        assert_eq!(port, Some(8443));
        assert_eq!(protocol, "https");

        // An origin-form request carries neither scheme nor authority in its URL.
        let (host, port, protocol) = request_target(
            "/api",
            &headers(&[("Host", "example.com:8080")]),
            false,
            false,
        );
        assert_eq!(host, "example.com");
        assert_eq!(port, Some(8080));
        assert_eq!(protocol, "http");

        // Without an explicit port, the scheme's default is the port that was dialled.
        let (host, port, protocol) =
            request_target("/api", &headers(&[("host", "example.com")]), false, true);
        assert_eq!(host, "example.com");
        assert_eq!(port, Some(443));
        assert_eq!(protocol, "https");

        let (host, port, protocol) = request_target("http://[::1]/x", &[], false, false);
        assert_eq!(host, "::1");
        assert_eq!(port, Some(80));
        assert_eq!(protocol, "http");
    }

    #[test]
    fn protocol_falls_back_to_the_connection_when_the_url_has_no_scheme() {
        assert_eq!(protocol_for("", false, true), "https");
        assert_eq!(protocol_for("", true, true), "wss");
        assert_eq!(protocol_for("", true, false), "ws");
        assert_eq!(protocol_for("", false, false), "http");
        assert_eq!(protocol_for("https", true, true), "wss");
    }

    #[test]
    fn filter_combines_field_terms_and_rejects_unusable_ones() {
        let entry = summary();
        assert!(validate_filter("process:Discord.exe method:get status:200").is_ok());
        let unknown = validate_filter("owner:me").unwrap_err();
        assert!(unknown.contains("Unknown filter"));
        assert!(unknown.contains("ja4:"));
        assert!(validate_filter("status:not-a-number").is_err());
        assert!(validate_filter("port:not-a-number").is_err());

        assert!(matches_filter(
            &entry,
            "process:discord method:get status:200 port:8443 protocol:https host:example ja4:t13"
        ));
        assert!(!matches_filter(&entry, "method:post"));
        assert!(!matches_filter(&entry, "status:500"));
        assert!(!matches_filter(&entry, "port:443"));
        assert!(!matches_filter(&entry, "owner:me"));
        // A term without a field searches the request as a whole.
        assert!(matches_filter(&entry, "discord.exe"));
        assert!(matches_filter(&entry, "/api"));
        assert!(matches_filter(&entry, ""));
    }

    #[test]
    fn ip_filter_matches_only_hosts_written_as_addresses() {
        let mut entry = summary();
        assert!(!matches_filter(&entry, "ip:93.184"));
        entry.host = "93.184.216.34".to_owned();
        assert!(matches_filter(&entry, "ip:93.184"));
        assert!(!matches_filter(&entry, "ip:192.168"));
    }

    #[test]
    fn pending_status_matches_no_status_filter() {
        let mut entry = summary();
        entry.status = None;
        assert!(!matches_filter(&entry, "status:200"));
        assert!(!matches_filter(&entry, "status:"));
        entry.status = Some(503);
        assert!(matches_filter(&entry, "status:503"));
    }
}
