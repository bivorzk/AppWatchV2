use eframe::egui::{self, RichText, Sense, Stroke, vec2};

use super::{
    apps, format, theme,
    widgets::card,
};
use crate::{
    inspection::{ADDRESS, Inspection},
    presentation::requests::{RequestRow, RequestsSnapshot, RequestsViewModel},
};

pub fn show(ui: &mut egui::Ui, inspection: &Inspection, vm: &mut RequestsViewModel) {
    let RequestsSnapshot {
        running,
        error,
        history_error,
        cert_path,
        entries,
    } = crate::presentation::requests::snapshot(inspection);
    let entries = vm.visible_rows(entries);
    let paused = vm.is_paused();
    let mut pause_clicked = false;
    let RequestsViewModel {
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
        ui.add_space(18.0);

        card(ui, theme::LINE_SOFT, 18, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.5, if running { theme::SUCCESS } else { theme::MUTED });
                ui.label(RichText::new(if running { "Proxy starting or running" } else { "Proxy stopped" }).strong().size(15.0));
                chip(ui, ADDRESS, theme::ACCENT);
                if ui.small_button("Copy address").clicked() {
                    ui.ctx().copy_text(ADDRESS.to_owned());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if running {
                        if ui.button("Stop proxy").clicked() { inspection.stop(); }
                    } else if ui.button("Start proxy").clicked() {
                        if let Err(error) = crate::presentation::requests::start_proxy(inspection) { *message = Some(error); }
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Point an app's HTTP proxy at this address. For HTTPS, trust the certificate in that app or in Windows.").color(theme::MUTED));
            if let Some(path) = &cert_path {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Certificate").color(theme::MUTED));
                    ui.label(RichText::new(path.display().to_string()).small());
                    if ui.small_button("Copy path").clicked() { ui.ctx().copy_text(path.display().to_string()); }
                    if ui.small_button("Trust HTTPS certificate…").clicked() { confirm_trust = true; }
                });
            }
            if let Some(result) = crate::presentation::requests::result_message(trust_result) { ui.label(RichText::new(result).color(theme::ACCENT)); }
            if let Some(message) = message.as_deref() { ui.label(RichText::new(message).color(theme::ACCENT)); }
            if let Some(error) = &error { ui.colored_label(theme::DANGER, format!("Proxy error: {error}")); }
            if let Some(error) = &history_error { ui.colored_label(theme::DANGER, error); }
            ui.add_space(6.0);
            ui.label(RichText::new("URLs and other request metadata are saved on this device. Headers and body previews stay in memory and may contain sensitive data.").small().color(theme::MUTED));
        });

        ui.add_space(22.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Requests").size(theme::SECTION_SIZE).strong());
            chip(ui, &format!("{}", entries.len()), theme::MUTED);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Clear").on_hover_text("Empties this list. Saved history is kept.").clicked() {
                    inspection.clear_requests();
                    *selected = None;
                }
                ui.checkbox(hide_ja4_differences, "Hide JA4 differences");
                if ui.button(if paused { "Resume list" } else { "Pause list" }).on_hover_text("Freezes the list; capture and saving continue.").clicked() {
                    pause_clicked = true;
                }
            });
        });
        ui.label(RichText::new("Newest first. Select a request to inspect it.").color(theme::MUTED));
        ui.add_space(10.0);
        let detail = crate::presentation::requests::selected_entry(inspection, *selected);
        // Stacked, never side by side: the list needs the full width to show a whole URL.
        request_list(ui, &entries, selected);
        if !entries.is_empty() {
            ui.add_space(12.0);
            request_details(ui, detail.as_ref());
        }

        ui.add_space(22.0);
        egui::CollapsingHeader::new(RichText::new("Launch or relaunch an app through the proxy").size(theme::SECTION_SIZE).strong())
            .id_salt("launch_tools")
            .show(ui, |ui| {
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
            });
        ui.add_space(8.0);
        egui::CollapsingHeader::new(RichText::new("Saved request history").size(theme::SECTION_SIZE).strong())
            .id_salt("saved_history")
            .show(ui, |ui| saved_history(ui, saved, saved_requested));
        ui.add_space(20.0);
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

fn chip(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
}

/// The colour a status reads as: success, redirect, client error, server error.
fn status_color(status: Option<u16>) -> egui::Color32 {
    match status {
        Some(200..=299) => theme::SUCCESS,
        Some(300..=399) => theme::ACCENT,
        Some(400..=499) => theme::WARNING,
        Some(_) => theme::DANGER,
        None => theme::MUTED,
    }
}

fn status_label(status: Option<u16>, websocket: bool) -> RichText {
    RichText::new(status.map_or_else(
        || if websocket { "Upgrade".to_owned() } else { "Pending".to_owned() },
        |status| status.to_string(),
    ))
    .color(status_color(status))
}

fn request_list(ui: &mut egui::Ui, entries: &[RequestRow], selected: &mut Option<u64>) {
    if entries.is_empty() {
        apps::empty(
            ui,
            "No requests captured",
            "Configure an application to use the proxy above, or launch one through it. Its requests appear here.",
        );
        return;
    }
    card(ui, theme::LINE_SOFT, 12, |ui| {
        ui.set_min_width(ui.available_width());
        egui::ScrollArea::both()
            .id_salt("request_list")
            .max_height(360.0)
            .show(ui, |ui| {
                egui::Grid::new("inspection_requests")
                    .striped(true)
                    .spacing([18.0, 8.0])
                    .show(ui, |ui| {
                        for label in ["Time", "Process", "Method", "Status", "Duration", "JA4", "URL"] {
                            ui.label(RichText::new(label).small().color(theme::MUTED));
                        }
                        ui.end_row();
                        for entry in entries.iter().rev() {
                            ui.label(format::local_time(entry.at));
                            ui.label(&entry.process);
                            ui.label(RichText::new(&entry.method).color(theme::ACCENT));
                            ui.label(status_label(entry.status, entry.websocket));
                            ui.label(duration_label(entry.duration_ms));
                            ui.label(RichText::new(entry.ja4.as_deref().unwrap_or("—")).color(
                                if entry.ja4_outlier { theme::WARNING } else { theme::MUTED },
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
    });
}

fn request_details(ui: &mut egui::Ui, entry: Option<&crate::inspection::Entry>) {
    let Some(entry) = entry else {
        apps::empty(ui, "No request selected", "Select a request to see its headers and body.");
        return;
    };
    card(ui, theme::ACCENT.gamma_multiply(0.45), 16, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&entry.method).strong().color(theme::ACCENT));
            ui.label(status_label(entry.status, entry.websocket).strong());
            ui.label(RichText::new(duration_label(entry.duration_ms)).color(theme::MUTED));
        });
        ui.label(RichText::new(&entry.url).color(theme::TEXT));
        ui.add_space(8.0);
        connection_details(ui, entry);
        if entry.websocket {
            websocket_messages(ui, entry);
        }
        ui.add_space(12.0);
        ui.label(RichText::new("Request headers").size(15.0).strong());
        headers_grid(ui, "inspection_headers", &entry.headers);
        body_preview(ui, "Request body", "inspection_body", &entry.body, entry.body_truncated);
        ui.add_space(16.0);
        ui.label(RichText::new("Response headers").size(15.0).strong());
        headers_grid(ui, "inspection_response_headers", &entry.response_headers);
        body_preview(ui, "Response body", "inspection_response_body", &entry.response_body, entry.response_body_truncated);
    });
}

fn websocket_messages(ui: &mut egui::Ui, entry: &crate::inspection::Entry) {
    ui.add_space(12.0);
    ui.label(RichText::new("WebSocket messages").size(15.0).strong());
    ui.label(RichText::new("Text and binary message previews are kept in memory only. They may contain sensitive data.").small().color(theme::MUTED));
    if entry.websocket_messages_dropped > 0 {
        ui.label(RichText::new(format!("{} older messages removed", entry.websocket_messages_dropped)).small().color(theme::MUTED));
    }
    if entry.websocket_messages.is_empty() {
        ui.label(RichText::new("No messages observed yet.").color(theme::MUTED));
    }
    egui::ScrollArea::vertical().id_salt(("websocket_messages", entry.id)).max_height(240.0).show(ui, |ui| {
        for message in &entry.websocket_messages {
            ui.separator();
            ui.label(RichText::new(format!("{} · {} · {} bytes", format::local_time(message.at), if message.outgoing { "Sent" } else { "Received" }, message.length)).small().color(theme::MUTED));
            if message.binary {
                let hex = message.preview.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" ");
                ui.monospace(hex);
            } else {
                ui.monospace(String::from_utf8_lossy(&message.preview));
            }
            if message.length > message.preview.len() { ui.label(RichText::new("Preview truncated.").small().color(theme::MUTED)); }
        }
    });
}

fn connection_details(ui: &mut egui::Ui, entry: &crate::inspection::Entry) {
    egui::Grid::new("inspection_connection")
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            let mut row = |key: &str, value: String, color: egui::Color32| {
                ui.label(RichText::new(key).small().color(theme::MUTED));
                ui.label(RichText::new(value).small().color(color));
                ui.end_row();
            };
            row(
                "Process",
                match entry.pid {
                    Some(pid) => format!("{} (PID {pid})", entry.process),
                    None => format!("{} (PID unknown)", entry.process),
                },
                theme::TEXT,
            );
            row("Client socket", entry.client.to_string(), theme::TEXT);
            row(
                "Transport",
                if entry.tls { "TLS, decrypted by the proxy" } else { "Plain HTTP" }.to_owned(),
                theme::TEXT,
            );
            row(
                "JA4",
                match (&entry.ja4, entry.ja4_outlier) {
                    (Some(ja4), true) => format!("{ja4}  (differs from this client's first one)"),
                    (Some(ja4), false) => ja4.clone(),
                    (None, _) => "Unavailable: not TLS, or the tunnel was passed through".to_owned(),
                },
                if entry.ja4_outlier { theme::WARNING } else { theme::TEXT },
            );
        });
}

/// Requests saved by earlier runs too, loaded on demand from the request store.
fn saved_history(
    ui: &mut egui::Ui,
    saved: &Option<Result<Vec<crate::common::domain::RequestMetadata>, String>>,
    requested: &mut bool,
) {
    ui.label(
        RichText::new("Metadata kept on disk across runs; headers and bodies are never saved.")
            .color(theme::MUTED),
    );
    ui.add_space(6.0);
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
            ui.add_space(8.0);
            egui::ScrollArea::both()
                .id_salt("saved_requests")
                .max_height(240.0)
                .show(ui, |ui| {
                    egui::Grid::new("saved_requests_grid")
                        .striped(true)
                        .spacing([18.0, 8.0])
                        .show(ui, |ui| {
                            for label in ["Time", "Process", "Method", "Status", "Duration", "JA4", "URL"] {
                                ui.label(RichText::new(label).small().color(theme::MUTED));
                            }
                            ui.end_row();
                            for item in items {
                                ui.label(format::local_time(item.at));
                                ui.label(&item.process);
                                ui.label(RichText::new(&item.method).color(theme::ACCENT));
                                ui.label(status_label(item.status, false));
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
        ui.label(RichText::new("No headers recorded.").color(theme::MUTED));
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
    ui.add_space(12.0);
    ui.label(RichText::new(title).size(15.0).strong());
    if body.is_empty() {
        ui.label(RichText::new("No body captured.").color(theme::MUTED));
        return;
    }
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        ui.monospace(String::from_utf8_lossy(&body[..body.len().min(PREVIEW_BYTES)]));
    });
    if truncated || body.len() > PREVIEW_BYTES {
        ui.label(
            RichText::new("Showing the first 64 KiB as text; up to 1 MiB is captured. Binary or compressed data may not be readable.")
                .small()
                .color(theme::MUTED),
        );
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
