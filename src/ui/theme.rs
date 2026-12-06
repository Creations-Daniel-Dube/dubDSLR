use egui::{Color32, CornerRadius, Stroke, Style, Visuals};

/// Dark, high-contrast theme for a camera control tool.
pub fn apply(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.window_fill = Color32::from_rgb(18, 20, 24);
    visuals.panel_fill = Color32::from_rgb(24, 27, 33);
    visuals.extreme_bg_color = Color32::from_rgb(12, 14, 18);
    visuals.faint_bg_color = Color32::from_rgb(32, 36, 44);
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(28, 32, 40);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(36, 41, 52);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 56, 70);
    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 66, 84);
    visuals.selection.bg_fill = Color32::from_rgb(42, 98, 140);
    visuals.hyperlink_color = Color32::from_rgb(110, 180, 230);
    visuals.warn_fg_color = Color32::from_rgb(230, 180, 80);
    visuals.error_fg_color = Color32::from_rgb(230, 90, 90);
    visuals.widgets.noninteractive.fg_stroke =
        Stroke::new(1.0_f32, Color32::from_rgb(210, 214, 220));
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(220, 224, 230));
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    let mut style = Style {
        visuals,
        ..Style::default()
    };
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_style(style);
}

pub const ACCENT: Color32 = Color32::from_rgb(56, 140, 200);
pub const OK: Color32 = Color32::from_rgb(80, 180, 120);
pub const MUTED: Color32 = Color32::from_rgb(140, 148, 160);
