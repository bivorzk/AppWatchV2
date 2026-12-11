mod db;
mod process;
mod theme;

use eframe::egui;

struct App {
    db: db::Database,
    apps: Vec<process::ProcessInfo>,
}

impl App {
    fn refresh(&mut self) {
        let open = process::open_application_pids().unwrap_or_default();
        self.apps = process::list_processes()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| open.contains(&p.pid))
            .collect();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("AppWatch v2").font(theme::bold_font(18.0)).color(theme::ACCENT));
                if ui.button("Refresh").clicked() {
                    self.refresh();
                }
            });
            ui.separator();
            for p in &self.apps {
                ui.label(format!("{} [PID: {}]", p.name, p.pid));
            }
        });
        let _ = &self.db; // sessions tracking is the next step
    }
}

fn main() -> eframe::Result {
    let db = db::Database::open("appwatch.db").expect("open database");
    eframe::run_native(
        "AppWatch v2",
        eframe::NativeOptions::default(),
        Box::new(|cc| {
            theme::apply_theme(&cc.egui_ctx);
            let mut app = App { db, apps: Vec::new() };
            app.refresh();
            Ok(Box::new(app))
        }),
    )
}
