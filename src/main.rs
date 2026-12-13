#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clock;
mod config;
mod domain;
mod error;
mod health;
mod inspection;
mod inspection_history;
mod launch;
mod monitor;
mod network;
mod platform;
mod ports;
mod storage;
mod tracker;
mod traffic;
mod traffic_monitor;
mod trust;
mod ui;
mod units;

use std::{env, error::Error, path::Path};

use clock::SystemClock;
use monitor::Monitor;
use platform::{
    EventLogAppCrashes, EventLogBootEvents, IpHelperSocketOwners, Tray, WinDivertCapture,
    WindowsForeground, WindowsIdle, WindowsRunning,
};
use storage::SqliteStore;
use traffic::{SharedTraffic, TrafficSnapshot};
use traffic_monitor::TrafficMonitor;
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
    match WinDivertCapture::start() {
        Ok(source) => {
            let store = SqliteStore::open(&database)?;
            TrafficMonitor::new(
                source,
                IpHelperSocketOwners::default(),
                SystemClock,
                store,
                traffic.clone(),
            )
            .spawn();
        }
        Err(error) => traffic.publish(TrafficSnapshot {
            error: Some(format!(
                "Network capture unavailable (start AppWatch as administrator): {error}"
            )),
            ..Default::default()
        }),
    }

    let ui_store = SqliteStore::open(&database)?;
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(config::APP_TITLE)
            .with_inner_size(config::WINDOW_SIZE),
        ..Default::default()
    };
    eframe::run_native(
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
            );
            // Without a tray icon a hidden window could never be reopened, so closing just exits.
            Ok(Box::new(match Tray::start() {
                Ok(tray) => app.with_window_control(tray),
                Err(error) => {
                    eprintln!("running without a tray icon: {error}");
                    app
                }
            }))
        }),
    )?;
    Ok(())
}

fn run_cli(arguments: &[String]) -> Result<(), String> {
    let proxy = format!("http://{}", inspection::ADDRESS);
    match arguments.first().map(String::as_str) {
        Some("launch") => {
            let executable = arguments.get(1).ok_or_else(usage)?;
            let pid = launch::launch_through_proxy(Path::new(executable), &arguments[2..], &proxy)?;
            println!("Launched {executable} through {proxy} (PID {pid}).");
            Ok(())
        }
        Some("relaunch") => {
            let pid: u32 = arguments
                .get(1)
                .ok_or_else(usage)?
                .parse()
                .map_err(|_| format!("relaunch expects a numeric PID\n\n{}", usage()))?;
            launch::relaunch_through_proxy(pid, &proxy)?;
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
