use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, Vec2};

const CONSOLAS_PATH: &str = r"C:\Windows\Fonts\consola.ttf";
const CONSOLAS_NAME: &str = "consolas";

pub const BG: Color32 = Color32::from_rgb(7, 11, 22);
pub const PANEL: Color32 = Color32::from_rgb(14, 20, 37);
pub const PANEL_ALT: Color32 = Color32::from_rgb(10, 17, 32);
pub const SURFACE: Color32 = Color32::from_rgb(12, 19, 35);
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(17, 36, 57);
pub const LINE_SOFT: Color32 = Color32::from_rgb(25, 40, 70);
pub const TEXT: Color32 = Color32::from_rgb(237, 247, 255);
pub const MUTED: Color32 = Color32::from_rgb(169, 182, 203);
pub const ACCENT: Color32 = Color32::from_rgb(101, 217, 255);
pub const DANGER: Color32 = Color32::from_rgb(255, 107, 138);
pub const SUCCESS: Color32 = Color32::from_rgb(100, 232, 183);
pub const WARNING: Color32 = Color32::from_rgb(255, 207, 112);
const SELECTION_BG: Color32 = Color32::from_rgb(20, 61, 86);
const ACTIVE_BG: Color32 = Color32::from_rgb(25, 65, 88);

const BODY_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 12.0;
const BUTTON_SIZE: f32 = 12.0;
const HEADING_SIZE: f32 = 18.0;
const ITEM_SPACING: Vec2 = Vec2::new(8.0, 7.0);
const BUTTON_PADDING: Vec2 = Vec2::new(10.0, 6.0);
const MIN_INTERACT_HEIGHT: f32 = 28.0;
const BORDER_WIDTH: f32 = 1.0;

/// One type scale for every screen.
pub const TITLE_SIZE: f32 = 28.0;
pub const SECTION_SIZE: f32 = 19.0;
pub const METRIC_SIZE: f32 = 25.0;
/// Panels and cards never round more than this.
pub const CARD_RADIUS: u8 = 8;
const WIDGET_RADIUS: u8 = 6;
/// Hover and focus colour changes take this long: noticeable, never sluggish.
const ANIMATION_SECONDS: f32 = 0.12;

pub const GRID_SPACING: [f32; 2] = [32.0, 8.0];

pub fn apply(context: &egui::Context) {
    install_font(context);
    context.set_theme(egui::Theme::Dark);

    let mut style = (*context.style_of(egui::Theme::Dark)).clone();
    let visuals = &mut style.visuals;
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = PANEL_ALT;
    visuals.faint_bg_color = SURFACE;
    visuals.selection.bg_fill = SELECTION_BG;
    visuals.selection.stroke = Stroke::new(BORDER_WIDTH, ACCENT);
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(BORDER_WIDTH, LINE_SOFT);
    visuals.widgets.hovered.bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(BORDER_WIDTH, ACCENT);
    visuals.widgets.active.bg_fill = ACTIVE_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(BORDER_WIDTH, ACCENT);

    visuals.hyperlink_color = ACCENT;
    visuals.window_corner_radius = egui::CornerRadius::same(CARD_RADIUS);
    visuals.menu_corner_radius = egui::CornerRadius::same(CARD_RADIUS);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(WIDGET_RADIUS);
    }
    // A pressable thing grows a hair under the pointer and gives way when pressed.
    visuals.widgets.hovered.expansion = 1.0;
    visuals.widgets.active.expansion = -1.0;
    style.animation_time = ANIMATION_SECONDS;
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.spacing.item_spacing = ITEM_SPACING;
    style.spacing.button_padding = BUTTON_PADDING;
    style.spacing.interact_size.y = MIN_INTERACT_HEIGHT;
    for (text_style, size) in [
        (egui::TextStyle::Body, BODY_SIZE),
        (egui::TextStyle::Small, SMALL_SIZE),
        (egui::TextStyle::Button, BUTTON_SIZE),
        (egui::TextStyle::Heading, HEADING_SIZE),
    ] {
        style
            .text_styles
            .insert(text_style, FontId::new(size, FontFamily::Monospace));
    }
    context.set_style_of(egui::Theme::Dark, style);
}

/// Uses Consolas when installed; otherwise egui's built-in monospace font stays in place.
fn install_font(context: &egui::Context) {
    let Ok(bytes) = std::fs::read(CONSOLAS_PATH) else {
        return;
    };
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert(CONSOLAS_NAME.into(), Arc::new(FontData::from_owned(bytes)));
    for family in [FontFamily::Monospace, FontFamily::Proportional] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, CONSOLAS_NAME.into());
    }
    context.set_fonts(fonts);
}
