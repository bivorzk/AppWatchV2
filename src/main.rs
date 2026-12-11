#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clock;
mod config;
mod domain;
mod error;
mod monitor;
mod network;
mod platform;
mod ports;
mod storage;
mod tracker;
mod traffic;
mod traffic_monitor;
mod ui;
mod units;

use std::error::Error;

use clock::SystemClock;
use monitor::Monitor;
use platform::{
    EventLogBootEvents, IpHelperSocketOwners, WinDivertCapture, WindowsForeground, WindowsIdle, WindowsRunning,
};
use storage::SqliteStore;
use traffic::{SharedTraffic, TrafficSnapshot};
use traffic_monitor::TrafficMonitor;
use ui::AppWatchUi;

fn main() -> Result<(), Box<dyn Error>> {
    let database = config::database_path()?;
    Monitor::new(WindowsForeground, WindowsIdle, WindowsRunning, SystemClock, SqliteStore::open(&database)?)
        .spawn();

    let traffic = SharedTraffic::default();
    match WinDivertCapture::start() {
        Ok(source) => {
            let store = SqliteStore::open(&database)?;
            TrafficMonitor::new(source, IpHelperSocketOwners, SystemClock, store, traffic.clone()).spawn();
        }
        Err(error) => traffic.publish(TrafficSnapshot {
            error: Some(format!("Network capture unavailable (start AppWatch as administrator): {error}")),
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
            Ok(Box::new(AppWatchUi::new(ui_store, EventLogBootEvents, traffic, SystemClock)))
        }),
    )?;
    Ok(())
}
