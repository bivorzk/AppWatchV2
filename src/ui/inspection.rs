use eframe::egui::{self, RichText};

use super::{apps, format, theme};
use crate::inspection::{ADDRESS, Inspection};

pub fn show(
    ui: &mut egui::Ui,
    inspection: &Inspection,
    vm: &mut crate::presentation::requests::RequestsViewModel,
) {
    let crate::presentation::requests::RequestsSnapshot {
        running,
        error,
        history_error,
        cert_path,
        entries,
    } = crate::presentation::requests::snapshot(inspection);
    let entries = vm.visible_rows(entries);
    let paused = vm.is_paused();
    let mut pause_clicked = false;
    let crate::presentation::requests::RequestsViewModel {
        selected,
        executable,
        arguments,
        pid,
        message,
        confirm_pid,
        confirm_trust: trust_state,
        confirm_relaunch_all: relaunch_all_state,
        trust_result,
        relaunch_all_result,
        hide_ja4_differences,
        saved_requested,
        saved,
        ..
    } = vm;
    let mut confirm_relaunch_all = *relaunch_all_state;
    let mut confirm_trust = *trust_state;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        super::widgets::page_title(ui, "Request inspection");
        ui.label(RichText::new("Inspect HTTP and HTTPS requests sent through the local proxy.").color(theme::MUTED));
        ui.add_space(20.0);
        egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT)).corner_radius(theme::CARD_RADIUS).inner_margin(18).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(if running { "Proxy starting or running" } else { "Proxy stopped" }).strong().color(if running { theme::ACCENT } else { theme::MUTED }));
                ui.add_space(16.0);
                if running {
                    if ui.button("Stop proxy").clicked() { inspection.stop(); }
                } else if ui.button("Start proxy").clicked() {
                    if let Err(error) = crate::presentation::requests::start_proxy(inspection) { *message = Some(error); }
                }
                if ui.button(if paused { "Resume list" } else { "Pause list" }).on_hover_text("Freezes the list below; capture and saving continue.").clicked() {
                    pause_clicked = true;
                }
                ui.checkbox(hide_ja4_differences, "Hide JA4 differences");
                if ui.button("Clear requests").clicked() {
                    inspection.clear_requests();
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
            if let Some(result) = crate::presentation::requests::result_message(trust_result) { ui.label(result); }
            ui.label(RichText::new("Request metadata, including URLs, is saved locally. Headers and body previews stay in memory and may contain sensitive data.").small().color(theme::MUTED));
            if let Some(error) = &history_error { ui.colored_label(theme::DANGER, error); }
        });
        ui.add_space(12.0);
        egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT)).corner_radius(theme::CARD_RADIUS).inner_margin(18).show(ui, |ui| {
            ui.label(RichText::new("Launch through proxy").size(19.0).strong());
            ui.label(RichText::new("The proxy must be running. Browser runtimes receive their native proxy flags automatically.").color(theme::MUTED));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(executable).hint_text("Executable path").desired_width(360.0));
                ui.add(egui::TextEdit::singleline(arguments).hint_text("Arguments").desired_width(220.0));
                if ui.button("Launch").clicked() {
                    *message = Some(crate::presentation::requests::launch(executable, arguments));
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(pid).hint_text("PID to relaunch").desired_width(150.0));
                if ui.button("Relaunch").clicked() {
                    match pid.trim().parse::<u32>() {
                        Ok(value) => { *confirm_pid = Some(value); }
                        Err(_) => *message = Some("Enter a numeric process ID.".to_owned()),
                    }
                }
                if ui.button("Relaunch all open apps…").clicked() { confirm_relaunch_all = true; }
            });
            if let Some(result) = crate::presentation::requests::result_message(relaunch_all_result) { ui.label(result); }
            if let Some(value) = *confirm_pid {
                ui.colored_label(theme::WARNING, format!("Relaunching PID {value} force-closes it and starts it again through the proxy without its original arguments. Unsaved work in that process is lost."));
                ui.horizontal(|ui| {
                    if ui.button("Force close and relaunch").clicked() {
                        *confirm_pid = None;
                        *message = Some(crate::presentation::requests::relaunch(value));
                    }
                    if ui.button("Cancel").clicked() { *confirm_pid = None; }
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
                let detail = crate::presentation::requests::selected_entry(inspection, *selected);
                request_details(&mut columns[1], detail.as_ref());
            });
        } else {
            request_list(ui, &entries, selected);
            let detail = crate::presentation::requests::selected_entry(inspection, *selected);
            request_details(ui, detail.as_ref());
        }
        saved_history(ui, saved, saved_requested);

    });
    if confirm_trust {
        egui::Window::new("Trust AppWatch certificate?")
            .collapsible(false).resizable(false).show(ui.ctx(), |ui| {
                ui.label("This adds the AppWatch certificate to your Windows user account’s trusted roots. It permits HTTPS interception on this device. Trust it only on a device you control; remove it from the Windows certificate store when finished.");
                ui.horizontal(|ui| {
                    if ui.button("Trust certificate").clicked() {
                        if let Some(path) = cert_path.clone() {
                            let context = ui.ctx().clone();
                            crate::presentation::requests::run_background(trust_result.clone(), "Installing certificate…", move || crate::presentation::requests::trust_certificate(&path), move || context.request_repaint());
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
                        let context = ui.ctx().clone();
                        crate::presentation::requests::run_background(relaunch_all_result.clone(), "Relaunching open applications…", crate::presentation::requests::relaunch_all, move || context.request_repaint());
                        confirm_relaunch_all = false;
                    }
                    if ui.button("Cancel").clicked() { confirm_relaunch_all = false; }
                });
            });
    }
    *trust_state = confirm_trust;
    *relaunch_all_state = confirm_relaunch_all;
    if pause_clicked {
        vm.toggle_pause(&crate::presentation::requests::snapshot(inspection).entries);
    }
}

fn request_list(
    ui: &mut egui::Ui,
    entries: &[crate::presentation::requests::RequestRow],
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
                        for label in [
                            "Time", "Process", "Method", "Status", "Duration", "JA4", "URL",
                        ] {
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

fn request_details(ui: &mut egui::Ui, entry: Option<&crate::inspection::Entry>) {
    if let Some(entry) = entry {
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
        ui.label(
            RichText::new(format!(
                "Status: {}  ·  Duration: {}",
                entry
                    .status
                    .map_or_else(|| "Pending".to_owned(), |status| status.to_string()),
                duration_label(entry.duration_ms),
            ))
            .color(theme::MUTED),
        );
        connection_details(ui, entry);
        ui.add_space(8.0);
        headers_grid(ui, "inspection_headers", &entry.headers);
        body_preview(
            ui,
            "Request body preview",
            "inspection_body",
            &entry.body,
            entry.body_truncated,
        );
        ui.add_space(16.0);
        ui.label(RichText::new("Response headers").size(19.0).strong());
        ui.add_space(8.0);
        headers_grid(ui, "inspection_response_headers", &entry.response_headers);
        body_preview(
            ui,
            "Response body preview",
            "inspection_response_body",
            &entry.response_body,
            entry.response_body_truncated,
        );
    } else {
        ui.add_space(22.0);
        apps::empty(
            ui,
            "Select a request",
            "Select a request to view its headers and body.",
        );
    }
}

fn connection_details(ui: &mut egui::Ui, entry: &crate::inspection::Entry) {
    ui.label(
        RichText::new(format!(
            "Process: {}  ·  PID: {}  ·  Client socket: {}  ·  {}",
            entry.process,
            entry.pid.map_or_else(|| "unknown".to_owned(), |pid| pid.to_string()),
            entry.client,
            if entry.tls { "TLS (decrypted by the proxy)" } else { "plain HTTP" },
        ))
        .color(theme::MUTED),
    );
    ui.label(
        RichText::new(if entry.ja4.is_some() {
            "Fingerprint: JA4 of this client's TLS handshake."
        } else {
            "Fingerprint: unavailable (not TLS, or the tunnel was passed through)."
        })
        .color(theme::MUTED),
    );
}

/// Requests saved by earlier runs too, loaded on demand from the request store.
fn saved_history(
    ui: &mut egui::Ui,
    saved: &Option<Result<Vec<crate::common::domain::RequestMetadata>, String>>,
    requested: &mut bool,
) {
    ui.add_space(22.0);
    ui.label(RichText::new("Saved request history").size(19.0).strong());
    ui.label(
        RichText::new("Metadata kept on disk across runs; headers and bodies are never saved.")
            .color(theme::MUTED),
    );
    if ui.button("Load latest saved requests").clicked() {
        *requested = true;
    }
    match saved {
        None => {}
        Some(Err(error)) => {
            ui.colored_label(theme::DANGER, format!("Could not read request history: {error}"));
        }
        Some(Ok(items)) if items.is_empty() => {
            ui.label("No saved requests yet.");
        }
        Some(Ok(items)) => {
            egui::ScrollArea::both()
                .id_salt("saved_requests")
                .max_height(240.0)
                .show(ui, |ui| {
                    egui::Grid::new("saved_requests_grid")
                        .striped(true)
                        .spacing([20.0, 8.0])
                        .show(ui, |ui| {
                            for label in ["Time", "Process", "Method", "Status", "Duration", "JA4", "URL"] {
                                ui.label(RichText::new(label).small().color(theme::MUTED));
                            }
                            ui.end_row();
                            for item in items {
                                ui.label(format::local_time(item.at));
                                ui.label(&item.process);
                                ui.label(RichText::new(&item.method).color(theme::ACCENT));
                                ui.label(item.status.map_or_else(|| "—".to_owned(), |status| status.to_string()));
                                ui.label(duration_label(item.duration_ms));
                                ui.label(item.fingerprint.as_deref().unwrap_or("—"));
                                ui.label(&item.url);
                                ui.end_row();
                            }
                        });
                });
        }
    }
}

fn headers_grid(ui: &mut egui::Ui, id: &str, headers: &[(String, String)]) {
    if headers.is_empty() {
        ui.label("No headers recorded.");
    }
    egui::ScrollArea::horizontal()
        .id_salt((id, "scroll"))
        .show(ui, |ui| {
            egui::Grid::new(id)
                .striped(true)
                .spacing([24.0, 8.0])
                .show(ui, |ui| {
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
        RichText::new(
            "Up to 1 MiB captured, the first 64 KiB shown as text. Binary or compressed data may not be readable.",
        )
        .color(theme::MUTED),
    );
    if body.is_empty() {
        ui.label("No body captured.");
        return;
    }
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        ui.monospace(String::from_utf8_lossy(&body[..body.len().min(PREVIEW_BYTES)]));
    });
    if truncated || body.len() > PREVIEW_BYTES {
        ui.label(RichText::new("Body preview truncated.").color(theme::MUTED));
    }
}

/// Drawing a megabyte of monospace text every frame is too slow.
const PREVIEW_BYTES: usize = 64 * 1024;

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
