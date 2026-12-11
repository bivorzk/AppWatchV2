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
    let (running, error, cert_path, entries) = {
        let state = inspection.state.lock().unwrap_or_else(|e| e.into_inner());
        (
            state.running,
            state.message.clone(),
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
            if let Some(path) = cert_path {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("CA certificate: {}", path.display()));
                    if ui.button("Copy certificate path").clicked() { ui.ctx().copy_text(path.display().to_string()); }
                });
            }
            ui.label(RichText::new("Requests stay in memory. Common credential headers are redacted; URLs and body previews may contain sensitive data.").small().color(theme::MUTED));
        });
        ui.add_space(12.0);
        egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT)).corner_radius(6).inner_margin(18).show(ui, |ui| {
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
                    *message = Some(match pid.trim().parse::<u32>() {
                        Ok(value) => crate::launch::relaunch_through_proxy(value, &format!("http://{ADDRESS}")).map(|()| format!("Relaunched PID {value} through the proxy.")).unwrap_or_else(|error| error),
                        Err(_) => "Enter a numeric process ID.".to_owned(),
                    });
                }
            });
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
                        for label in ["Time", "Process", "Method", "Status", "JA4", "URL"] {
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
        ui.add_space(8.0);
        if entry.headers.is_empty() {
            ui.label("No headers recorded.");
        }
        egui::ScrollArea::horizontal()
            .id_salt("inspection_headers_scroll")
            .show(ui, |ui| {
                egui::Grid::new("inspection_headers")
                    .striped(true)
                    .spacing([24.0, 8.0])
                    .show(ui, |ui| {
                        for (name, value) in &entry.headers {
                            ui.label(RichText::new(name).color(theme::ACCENT));
                            ui.label(value);
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(16.0);
        ui.label(RichText::new("Request body preview").size(19.0).strong());
        ui.label(
            RichText::new("Up to 16 KiB, shown as text. Binary data may not be readable.")
                .color(theme::MUTED),
        );
        if entry.body.is_empty() {
            ui.label("No body captured.");
        } else {
            egui::ScrollArea::horizontal()
                .id_salt("inspection_body_scroll")
                .show(ui, |ui| {
                    ui.monospace(String::from_utf8_lossy(&entry.body));
                });
            if entry.body_truncated {
                ui.label(RichText::new("Body preview truncated.").color(theme::MUTED));
            }
        }
    } else {
        ui.add_space(22.0);
        apps::empty(
            ui,
            "Select a request",
            "Select a request to view its headers and body.",
        );
    }
}
