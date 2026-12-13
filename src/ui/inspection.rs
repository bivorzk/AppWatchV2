use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::inspection::{ADDRESS, Inspection};

pub fn show(
    ui: &mut egui::Ui,
    inspection: &Inspection,
    selected: &mut Option<u64>,
    executable: &mut String,
    arguments: &mut String,
    pid: &mut String,
    message: &mut Option<String>,
) {
    let trust_confirm_id = egui::Id::new("inspection_trust_confirm");
    let trust_result_id = egui::Id::new("inspection_trust_result");
    let relaunch_all_id = egui::Id::new("inspection_relaunch_all_confirm");
    let relaunch_all_result_id = egui::Id::new("inspection_relaunch_all_result");
    let mut confirm_relaunch_all = ui.data_mut(|data| data.get_temp::<bool>(relaunch_all_id).unwrap_or(false));
    let relaunch_all_result = ui.data_mut(|data| {
        data.get_temp::<Arc<Mutex<Option<String>>>>(relaunch_all_result_id).unwrap_or_else(|| {
            let result = Arc::new(Mutex::new(None));
            data.insert_temp(relaunch_all_result_id, result.clone());
            result
        })
    });
    let mut confirm_trust = ui.data_mut(|data| data.get_temp::<bool>(trust_confirm_id).unwrap_or(false));
    let trust_result = ui.data_mut(|data| {
        data.get_temp::<Arc<Mutex<Option<String>>>>(trust_result_id).unwrap_or_else(|| {
            let result = Arc::new(Mutex::new(None));
            data.insert_temp(trust_result_id, result.clone());
            result
        })
    });
    let (running, error, history_error, cert_path, entries) = {
        let state = inspection.state.lock().unwrap_or_else(|e| e.into_inner());
        (
            state.running,
            state.message.clone(),
            state.history_error.clone(),
            state.cert_path.clone(),
            state.entries.clone(),
        )
    };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.label(RichText::new("Request inspection").size(28.0).strong());
        ui.label(RichText::new("Inspect HTTP and HTTPS requests sent through the local proxy.").color(theme::MUTED));
        ui.add_space(20.0);
        egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT)).corner_radius(6).inner_margin(18).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(if running { "Proxy starting or running" } else { "Proxy stopped" }).strong().color(if running { theme::ACCENT } else { theme::MUTED }));
                ui.add_space(16.0);
                if running {
                    if ui.button("Stop proxy").clicked() { inspection.stop(); }
                } else if ui.button("Start proxy").clicked() {
                    if let Some(base) = dirs::data_local_dir() { inspection.start(base.join("AppWatch")); }
                }
                if ui.button("Clear requests").clicked() {
                    inspection.state.lock().unwrap_or_else(|e| e.into_inner()).entries.clear();
                    *selected = None;
                }
            });
            ui.add_space(8.0);
            ui.label(format!("Proxy address: {ADDRESS}"));
            ui.label(RichText::new("Configure an app to use this HTTP proxy. For HTTPS, trust the certificate in that app or Windows.").color(theme::MUTED));
            if let Some(path) = &cert_path {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("CA certificate: {}", path.display()));
                    if ui.button("Copy certificate path").clicked() { ui.ctx().copy_text(path.display().to_string()); }
                    if ui.button("Trust HTTPS certificate…").clicked() { confirm_trust = true; }
                });
            }
            if let Some(result) = trust_result.lock().unwrap_or_else(|e| e.into_inner()).as_deref() { ui.label(result); }
            ui.label(RichText::new("Request metadata, including URLs, is saved locally. Headers and body previews stay in memory and may contain sensitive data.").small().color(theme::MUTED));
            if let Some(error) = &history_error { ui.colored_label(theme::DANGER, error); }
        });
        ui.add_space(12.0);
        egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT)).corner_radius(6).inner_margin(18).show(ui, |ui| {
            let confirm_id = egui::Id::new("inspection_relaunch_confirm");
            ui.label(RichText::new("Launch through proxy").size(19.0).strong());
            ui.label(RichText::new("The proxy must be running. Browser runtimes receive their native proxy flags automatically.").color(theme::MUTED));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(executable).hint_text("Executable path").desired_width(360.0));
                ui.add(egui::TextEdit::singleline(arguments).hint_text("Arguments").desired_width(220.0));
                if ui.button("Launch").clicked() {
                    let args = arguments.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
                    *message = Some(match crate::launch::launch_through_proxy(std::path::Path::new(executable.trim()), &args, &format!("http://{ADDRESS}")) {
                        Ok(child) => format!("Started process {child} through the proxy."),
                        Err(error) => error,
                    });
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(pid).hint_text("PID to relaunch").desired_width(150.0));
                if ui.button("Relaunch").clicked() {
                    match pid.trim().parse::<u32>() {
                        Ok(value) => { ui.data_mut(|data| data.insert_temp(confirm_id, value)); }
                        Err(_) => *message = Some("Enter a numeric process ID.".to_owned()),
                    }
                }
                if ui.button("Relaunch all open apps…").clicked() { confirm_relaunch_all = true; }
            });
            if let Some(result) = relaunch_all_result.lock().unwrap_or_else(|e| e.into_inner()).as_deref() { ui.label(result); }
            if let Some(value) = ui.data(|data| data.get_temp::<u32>(confirm_id)) {
                ui.colored_label(theme::WARNING, format!("Relaunching PID {value} force-closes it and starts it again through the proxy without its original arguments. Unsaved work in that process is lost."));
                ui.horizontal(|ui| {
                    if ui.button("Force close and relaunch").clicked() {
                        ui.data_mut(|data| data.remove::<u32>(confirm_id));
                        *message = Some(crate::launch::relaunch_through_proxy(value, &format!("http://{ADDRESS}")).map(|()| format!("Relaunched PID {value} through the proxy.")).unwrap_or_else(|error| error));
                    }
                    if ui.button("Cancel").clicked() { ui.data_mut(|data| data.remove::<u32>(confirm_id)); }
                });
            }
            if let Some(message) = message.as_deref() { ui.label(RichText::new(message).color(theme::ACCENT)); }
        });
        if let Some(error) = error {
            ui.add_space(10.0);
            ui.colored_label(theme::DANGER, format!("Proxy error: {error}"));
        }
        if ui.available_width() >= 900.0 {
            ui.columns(2, |columns| {
                request_list(&mut columns[0], &entries, selected);
                request_details(&mut columns[1], &entries, *selected);
            });
        } else {
            request_list(ui, &entries, selected);
            request_details(ui, &entries, *selected);
        }

    });
    if confirm_trust {
        egui::Window::new("Trust AppWatch certificate?")
            .collapsible(false).resizable(false).show(ui.ctx(), |ui| {
                ui.label("This adds the AppWatch certificate to your Windows user account’s trusted roots. It permits HTTPS interception on this device. Trust it only on a device you control; remove it from the Windows certificate store when finished.");
                ui.horizontal(|ui| {
                    if ui.button("Trust certificate").clicked() {
                        if let Some(path) = cert_path.clone() {
                            let result = trust_result.clone();
                            let context = ui.ctx().clone();
                            *result.lock().unwrap_or_else(|e| e.into_inner()) = Some("Installing certificate…".into());
                            std::thread::spawn(move || {
                                let message = crate::trust::trust_user_root(&path).map(|()| "Certificate trusted for this Windows user.".to_owned()).unwrap_or_else(|error| error);
                                *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
                                context.request_repaint();
                            });
                        }
                        confirm_trust = false;
                    }
                    if ui.button("Cancel").clicked() { confirm_trust = false; }
                });
            });
    }
    if confirm_relaunch_all {
        egui::Window::new("Relaunch all open apps?")
            .collapsible(false).resizable(false).show(ui.ctx(), |ui| {
                ui.label("This force-closes processes with visible windows and restarts them through the proxy without their original arguments. Unsaved work may be lost, and games with anti-cheat may object to proxying. Save your work first.");
                ui.horizontal(|ui| {
                    if ui.button("Force close and relaunch all").clicked() {
                        let result = relaunch_all_result.clone();
                        let context = ui.ctx().clone();
                        *result.lock().unwrap_or_else(|e| e.into_inner()) = Some("Relaunching open applications…".into());
                        std::thread::spawn(move || {
                            let message = crate::launch::relaunch_open_apps_through_proxy(&format!("http://{ADDRESS}"))
                                .map(|(ok, failed)| format!("Relaunched {ok} applications; {failed} failed."))
                                .unwrap_or_else(|error| error);
                            *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
                            context.request_repaint();
                        });
                        confirm_relaunch_all = false;
                    }
                    if ui.button("Cancel").clicked() { confirm_relaunch_all = false; }
                });
            });
    }
    ui.data_mut(|data| data.insert_temp(trust_confirm_id, confirm_trust));
    ui.data_mut(|data| data.insert_temp(relaunch_all_id, confirm_relaunch_all));
}

fn request_list(
    ui: &mut egui::Ui,
    entries: &std::collections::VecDeque<crate::inspection::Entry>,
    selected: &mut Option<u64>,
) {
    ui.add_space(22.0);
    ui.label(RichText::new("Requests").size(19.0).strong());
    ui.label(
        RichText::new("Most recent first. Select a request to inspect its headers.")
            .color(theme::MUTED),
    );
    ui.add_space(10.0);
    if entries.is_empty() {
        apps::empty(
            ui,
            "No requests captured",
            "Start the proxy and configure an application to send traffic through it.",
        );
    } else {
        egui::ScrollArea::both()
            .id_salt("request_list")
            .max_height(240.0)
            .show(ui, |ui| {
                egui::Grid::new("inspection_requests")
                    .striped(true)
                    .spacing([20.0, 8.0])
                    .show(ui, |ui| {
                        for label in ["Time", "Process", "Method", "Status", "Duration", "JA4", "URL"] {
                            ui.label(RichText::new(label).small().color(theme::MUTED));
                        }
                        ui.end_row();
                        for entry in entries.iter().rev() {
                            ui.label(format::local_time(entry.at));
                            ui.label(&entry.process);
                            ui.label(RichText::new(&entry.method).color(theme::ACCENT));
                            ui.label(entry.status.map_or_else(
                                || {
                                    if entry.websocket {
                                        "Upgrade".to_owned()
                                    } else {
                                        "Pending".to_owned()
                                    }
                                },
                                |status| status.to_string(),
                            ));
                            ui.label(duration_label(entry.duration_ms));
                            ui.label(RichText::new(entry.ja4.as_deref().unwrap_or("—")).color(
                                if entry.ja4_outlier {
                                    theme::WARNING
                                } else {
                                    theme::MUTED
                                },
                            ));
                            if ui
                                .selectable_label(*selected == Some(entry.id), &entry.url)
                                .clicked()
                            {
                                *selected = Some(entry.id);
                            }
                            ui.end_row();
                        }
                    });
            });
    }
}

fn request_details(
    ui: &mut egui::Ui,
    entries: &std::collections::VecDeque<crate::inspection::Entry>,
    selected: Option<u64>,
) {
    if let Some(entry) = entries.iter().find(|entry| Some(entry.id) == selected) {
        ui.add_space(22.0);
        ui.label(RichText::new("Request headers").size(19.0).strong());
        ui.label(RichText::new(&entry.url).color(theme::MUTED));
        if let Some(ja4) = &entry.ja4 {
            ui.label(
                RichText::new(if entry.ja4_outlier {
                    format!("JA4: {ja4}  ·  differs from this client baseline")
                } else {
                    format!("JA4: {ja4}")
                })
                .color(if entry.ja4_outlier {
                    theme::WARNING
                } else {
                    theme::MUTED
                }),
            );
        }
        ui.label(RichText::new(format!(
            "Status: {}  ·  Duration: {}",
            entry.status.map_or_else(|| "Pending".to_owned(), |status| status.to_string()),
            duration_label(entry.duration_ms),
        )).color(theme::MUTED));
        ui.add_space(8.0);
        headers_grid(ui, "inspection_headers", &entry.headers);
        body_preview(ui, "Request body preview", "inspection_body", &entry.body, entry.body_truncated);
        ui.add_space(16.0);
        ui.label(RichText::new("Response headers").size(19.0).strong());
        ui.add_space(8.0);
        headers_grid(ui, "inspection_response_headers", &entry.response_headers);
        body_preview(ui, "Response body preview", "inspection_response_body", &entry.response_body, entry.response_body_truncated);
    } else {
        ui.add_space(22.0);
        apps::empty(
            ui,
            "Select a request",
            "Select a request to view its headers and body.",
        );
    }
}

fn headers_grid(ui: &mut egui::Ui, id: &str, headers: &[(String, String)]) {
    if headers.is_empty() {
        ui.label("No headers recorded.");
    }
    egui::ScrollArea::horizontal()
        .id_salt((id, "scroll"))
        .show(ui, |ui| {
            egui::Grid::new(id).striped(true).spacing([24.0, 8.0]).show(ui, |ui| {
                for (name, value) in headers {
                    ui.label(RichText::new(name).color(theme::ACCENT));
                    ui.label(value);
                    ui.end_row();
                }
            });
        });
}

fn body_preview(ui: &mut egui::Ui, title: &str, id: &str, body: &[u8], truncated: bool) {
    ui.add_space(16.0);
    ui.label(RichText::new(title).size(19.0).strong());
    ui.label(
        RichText::new("Up to 16 KiB, shown as text. Binary or compressed data may not be readable.")
            .color(theme::MUTED),
    );
    if body.is_empty() {
        ui.label("No body captured.");
        return;
    }
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        ui.monospace(String::from_utf8_lossy(body));
    });
    if truncated {
        ui.label(RichText::new("Body preview truncated.").color(theme::MUTED));
    }
}

fn duration_label(milliseconds: Option<u64>) -> String {
    match milliseconds {
        None => "—".to_owned(),
        Some(ms) if ms < 1000 => format!("{ms} ms"),
        Some(ms) => format!("{:.2} s", ms as f64 / 1000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::duration_label;

    #[test]
    fn duration_is_pending_milliseconds_or_seconds() {
        assert_eq!(duration_label(None), "—");
        assert_eq!(duration_label(Some(999)), "999 ms");
        assert_eq!(duration_label(Some(1500)), "1.50 s");
    }
}
