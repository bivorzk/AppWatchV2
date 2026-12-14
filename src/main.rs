#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod common;
mod inspection;
mod platform;
mod presentation;
mod storage;
mod traffic;
mod ui;

use std::{env, error::Error, path::Path, sync::Arc};

use activity::monitor::Monitor;
use common::{
    clock::SystemClock,
    config,
    ports::{RequestRepository, RequestStoreFactory},
};
use platform::{
    EventLogAppCrashes, EventLogBootEvents, IpHelperSocketOwners, Tray, WinDivertCapture,
    WindowsForeground, WindowsIdle, WindowsRunning,
};
use storage::SqliteStore;
use traffic::{SharedTraffic, TrafficSnapshot};
use traffic::monitor::TrafficMonitor;
use ui::AppWatchUi;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if !arguments.is_empty() {
        return run_cli(&arguments).map_err(Into::into);
    }
    let database = config::database_path()?;
    Monitor::new(
        WindowsForeground,
        WindowsIdle,
        WindowsRunning,
        SystemClock,
        SqliteStore::open(&database)?,
    )
    .spawn();

    let traffic = SharedTraffic::default();
    let traffic_worker = match WinDivertCapture::start() {
        Ok(source) => {
            let store = SqliteStore::open(&database)?;
            Some(
                TrafficMonitor::new(
                    source,
                    IpHelperSocketOwners::default(),
                    SystemClock,
                    store,
                    traffic.clone(),
                )
                .spawn(),
            )
        }
        Err(error) => {
            traffic.publish(TrafficSnapshot {
                error: Some(format!(
                    "Network capture unavailable (start AppWatch as administrator): {error}"
                )),
                ..Default::default()
            });
            None
        }
    };

    let ui_store = SqliteStore::open(&database)?;
    let request_database = database.clone();
    let request_store: RequestStoreFactory = Arc::new(move || {
        Ok(Box::new(SqliteStore::open(&request_database)?) as Box<dyn RequestRepository>)
    });
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(config::APP_TITLE)
            .with_inner_size(config::WINDOW_SIZE),
        ..Default::default()
    };
    let ui_result = eframe::run_native(
        config::APP_TITLE,
        options,
        Box::new(|context| {
            ui::apply_theme(&context.egui_ctx);
            let app = AppWatchUi::new(
                ui_store,
                EventLogBootEvents,
                EventLogAppCrashes,
                traffic,
                SystemClock,
                request_store,
            )
            .with_proxy_started();
            // Without a tray icon a hidden window could never be reopened, so closing just exits.
            Ok(Box::new(match Tray::start() {
                Ok(tray) => app.with_window_control(tray),
                Err(error) => {
                    eprintln!("running without a tray icon: {error}");
                    app
                }
            }))
        }),
    );
    if let Some(worker) = traffic_worker {
        worker.stop_and_join();
    }
    ui_result?;
    Ok(())
}

fn run_cli(arguments: &[String]) -> Result<(), String> {
    let proxy = format!("http://{}", inspection::ADDRESS);
    match arguments.first().map(String::as_str) {
        Some("launch") => {
            let executable = arguments.get(1).ok_or_else(usage)?;
            let pid = inspection::launch::launch_through_proxy(Path::new(executable), &arguments[2..], &proxy)?;
            println!("Launched {executable} through {proxy} (PID {pid}).");
            Ok(())
        }
        Some("relaunch") => {
            let pid: u32 = arguments
                .get(1)
                .ok_or_else(usage)?
                .parse()
                .map_err(|_| format!("relaunch expects a numeric PID\n\n{}", usage()))?;
            inspection::launch::relaunch_through_proxy(pid, &proxy)?;
            println!("Relaunched PID {pid} through {proxy}.");
            Ok(())
        }
        Some("help") | Some("-h") | Some("--help") => {
            println!("{}", usage());
            Ok(())
        }
        Some(other) => Err(format!("unknown command '{other}'\n\n{}", usage())),
        None => unreachable!(),
    }
}

fn usage() -> String {
    format!(
        "Usage:\n  AppWatchV2.exe                      Start the AppWatch GUI\n  AppWatchV2.exe launch <exe> [args]  Launch an executable through {}\n  AppWatchV2.exe relaunch <pid>       Restart a process through {}",
        inspection::ADDRESS,
        inspection::ADDRESS
    )
}
