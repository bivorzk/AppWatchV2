use std::collections::HashMap;

use eframe::egui::{self, Rect, RichText, Sense, Vec2, pos2};

use super::{apps, theme};
use crate::{
    config::{MAX_TIMELINE_LANES, TIMELINE_WINDOW},
    domain::{AppName, Session},
    units::Timestamp,
};

const LABEL_WIDTH: f32 = 160.0;
const LANE_HEIGHT: f32 = 22.0;
const BAR_ROUNDING: f32 = 2.0;
/// Keeps very short sessions visible.
const MIN_BAR_WIDTH: f32 = 2.0;

pub fn show(ui: &mut egui::Ui, sessions: &[Session], now: Timestamp) {
    ui.label(RichText::new("Activity timeline").size(28.0).strong());
    ui.label(
        RichText::new("Foreground sessions over the last 24 hours, for your most active apps.")
            .color(theme::MUTED),
    );
    ui.add_space(24.0);
    let lanes = busiest_apps(sessions);
    if lanes.is_empty() {
        apps::empty(
            ui,
            "No recent activity",
            "Your foreground sessions from the last 24 hours will appear here.",
        );
        return;
    }
    let window_start = now - TIMELINE_WINDOW;
    ui.horizontal(|ui| {
        ui.add_space(LABEL_WIDTH + ui.spacing().item_spacing.x);
        ui.label(RichText::new("24 hours ago").small().color(theme::MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("Now").small().color(theme::MUTED));
        });
    });
    ui.add_space(8.0);
    for app in lanes {
        ui.horizontal(|ui| {
            ui.add_sized(
                [LABEL_WIDTH, LANE_HEIGHT],
                egui::Label::new(app.as_str()).truncate(),
            );
            let size = Vec2::new(ui.available_width(), LANE_HEIGHT);
            let (lane, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().rect_filled(lane, BAR_ROUNDING, theme::SURFACE);
            for session in sessions.iter().filter(|session| session.app == app) {
                let bar = Rect::from_min_max(
                    pos2(x_at(lane, session.start, window_start), lane.top()),
                    pos2(x_at(lane, session.end, window_start), lane.bottom()),
                );
                let bar = bar.with_max_x(
                    bar.right()
                        .max(bar.left() + MIN_BAR_WIDTH)
                        .min(lane.right()),
                );
                ui.painter().rect_filled(bar, BAR_ROUNDING, theme::ACCENT);
            }
        });
    }
}

/// Maps a timestamp onto the lane, clamped to the visible window.
fn x_at(lane: Rect, timestamp: Timestamp, window_start: Timestamp) -> f32 {
    let fraction = (timestamp - window_start) as f32 / TIMELINE_WINDOW as f32;
    lane.left() + lane.width() * fraction.clamp(0.0, 1.0)
}

fn busiest_apps(sessions: &[Session]) -> Vec<AppName> {
    let mut totals: HashMap<&AppName, i64> = HashMap::new();
    for session in sessions {
        *totals.entry(&session.app).or_default() += session.active_seconds;
    }
    let mut apps: Vec<_> = totals.into_iter().collect();
    apps.sort_by_key(|&(_, total)| std::cmp::Reverse(total));
    apps.into_iter()
        .take(MAX_TIMELINE_LANES)
        .map(|(app, _)| app.clone())
        .collect()
}
