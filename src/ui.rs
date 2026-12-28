//! Muse-inspired palette and small animated widgets.
//!
//! Values follow `docs/ui-muse-reference.md`: 4-pt spacing, 18-pt cards,
//! 44-pt primary buttons with fully rounded ends, and short animations whose
//! ids stay stable across state changes.

use eframe::egui::{
    self, Align2, Color32, FontId, Id, Pos2, Rect, Response, Rounding, Sense, Stroke, Ui, Vec2,
};

use crate::tray::{TrayBadge, TrayStatus};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub background: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_pressed: Color32,
    pub edge: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_stop: Color32,
    pub primary: Color32,
    pub primary_hover: Color32,
    pub primary_pressed: Color32,
    pub focus: Color32,
    pub on_primary: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

fn color(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            background: color(0x181819),
            surface: color(0x28292B),
            surface_hover: color(0x313234),
            surface_pressed: color(0x242527),
            edge: color(0x343435),
            text: color(0xFFFFFF),
            muted: color(0xCECECF),
            accent: color(0x0074E8),
            accent_stop: color(0x1793FF),
            primary: color(0x0064D4),
            primary_hover: color(0x0074E8),
            primary_pressed: color(0x0058BA),
            focus: color(0x78B9FF),
            on_primary: color(0xFFFFFF),
            warning: color(0xE07800),
            danger: color(0xD31A38),
        }
    } else {
        Palette {
            dark,
            background: color(0xF5F6F8),
            surface: color(0xFFFFFF),
            surface_hover: color(0xF2F4F7),
            surface_pressed: color(0xE9ECF1),
            edge: color(0xE2E4E8),
            text: color(0x181819),
            muted: color(0x555A61),
            accent: color(0x0064D4),
            accent_stop: color(0x0074E8),
            primary: color(0x0064D4),
            primary_hover: color(0x0074E8),
            primary_pressed: color(0x0055B8),
            focus: color(0x0055B8),
            on_primary: color(0xFFFFFF),
            warning: color(0xE07800),
            danger: color(0xD31A38),
        }
    }
}

pub fn current_palette(ctx: &egui::Context) -> Palette {
    palette(ctx.style().visuals.dark_mode)
}

fn lerp_channel(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)).round() as u8
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        lerp_channel(a.r(), b.r(), t),
        lerp_channel(a.g(), b.g(), t),
        lerp_channel(a.b(), b.b(), t),
        lerp_channel(a.a(), b.a(), t),
    )
}

/// Keeps the OS light/dark choice while applying Muse's structure and type
/// scale. Safe to call when the theme changes; it does not force one theme.
pub fn apply_theme(ctx: &egui::Context) -> bool {
    let dark = ctx.style().visuals.dark_mode;
    let palette = palette(dark);
    let mut style = (*ctx.style()).clone();
    style.visuals.override_text_color = Some(palette.text);
    style.visuals.panel_fill = palette.background;
    style.visuals.window_fill = palette.background;
    style.visuals.window_stroke = Stroke::new(1.0_f32, palette.edge);
    style.visuals.extreme_bg_color = palette.surface;
    style.visuals.faint_bg_color = palette.surface;
    style.visuals.selection.bg_fill = palette.primary;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, palette.on_primary);
    style.visuals.widgets.noninteractive.bg_fill = palette.surface;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.edge);
    style.visuals.widgets.inactive.bg_fill = palette.surface;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.edge);
    style.visuals.widgets.hovered.bg_fill = palette.surface_hover;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.edge);
    style.visuals.widgets.active.bg_fill = palette.surface_pressed;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.edge);
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(20.0, 6.0);
    style.spacing.interact_size.y = 44.0;
    style.text_styles.insert(
        egui::TextStyle::Heading,
        FontId::new(24.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Body,
        FontId::new(15.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        FontId::new(15.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        FontId::new(13.0, egui::FontFamily::Proportional),
    );
    ctx.set_style(style);
    dark
}

/// Returns zero when motion is reduced through the egui style, otherwise the
/// requested duration. Widgets then switch state immediately instead of sliding.
pub fn motion_duration(ctx: &egui::Context, seconds: f32) -> f32 {
    if ctx.style().animation_time <= 0.0001 {
        0.0
    } else {
        seconds
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
}

pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    let width = ui.available_width();
    button_sized(ui, label, width, ButtonKind::Primary)
}

pub fn primary_button_sized(ui: &mut Ui, label: &str, width: f32) -> Response {
    button_sized(ui, label, width, ButtonKind::Primary)
}

pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    let width = ui.available_width();
    button_sized(ui, label, width, ButtonKind::Secondary)
}

pub fn secondary_button_sized(ui: &mut Ui, label: &str, width: f32) -> Response {
    button_sized(ui, label, width, ButtonKind::Secondary)
}

fn button_sized(ui: &mut Ui, label: &str, width: f32, kind: ButtonKind) -> Response {
    let palette = current_palette(ui.ctx());
    let desired = Vec2::new(width.max(72.0), 44.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));

    if ui.is_rect_visible(rect) {
        let hover = ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            enabled && response.hovered(),
            motion_duration(ui.ctx(), 0.10),
        );
        let press = ui.ctx().animate_bool_with_time(
            response.id.with("press"),
            enabled && response.is_pointer_button_down_on(),
            motion_duration(ui.ctx(), 0.07),
        );
        let (base, hover_color, pressed_color, text_color) = match kind {
            ButtonKind::Primary => (
                palette.primary,
                palette.primary_hover,
                palette.primary_pressed,
                palette.on_primary,
            ),
            ButtonKind::Secondary => (
                palette.surface,
                palette.surface_hover,
                palette.surface_pressed,
                palette.text,
            ),
        };
        let fill = lerp_color(lerp_color(base, hover_color, hover), pressed_color, press);
        let stroke = match kind {
            ButtonKind::Primary => Stroke::NONE,
            ButtonKind::Secondary => Stroke::new(1.0_f32, palette.edge),
        };
        let fill = if enabled {
            fill
        } else {
            lerp_color(fill, palette.background, 0.45)
        };
        ui.painter().rect_filled(rect, Rounding::same(22.0), fill);
        if stroke != Stroke::NONE {
            ui.painter().rect_stroke(rect, Rounding::same(22.0), stroke);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.expand(2.0),
                Rounding::same(24.0),
                Stroke::new(2.0_f32, palette.focus),
            );
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::new(15.0, egui::FontFamily::Proportional),
            text_color,
        );
    }
    response
}

/// The 40 x 24 switch from the design reference, with the 20-pt knob moving
/// 16 pt over 140 ms and a blue "on" track.
pub fn toggle_switch(ui: &mut Ui, id: Id, value: &mut bool) -> Response {
    let palette = current_palette(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            *value,
            crate::text::toggle_state_text(*value),
        )
    });
    if ui.is_rect_visible(rect) {
        let t = ui
            .ctx()
            .animate_bool_with_time(id, *value, motion_duration(ui.ctx(), 0.14));
        let hover = ui.ctx().animate_bool_with_time(
            id.with("hover"),
            response.hovered(),
            motion_duration(ui.ctx(), 0.10),
        );
        let track = lerp_color(
            lerp_color(palette.edge, palette.primary, t),
            palette.surface_hover,
            if *value { 0.0 } else { hover * 0.35 },
        );
        ui.painter().rect_filled(rect, Rounding::same(12.0), track);
        let knob_x = rect.left() + 12.0 + 16.0 * t;
        ui.painter()
            .circle_filled(Pos2::new(knob_x, rect.center().y), 10.0, palette.on_primary);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.expand(2.0),
                Rounding::same(14.0),
                Stroke::new(2.0_f32, palette.focus),
            );
        }
    }
    response
}

/// A card with the shared 18-pt radius, 1-pt edge, and 16-pt inner padding.
pub fn card_frame(palette: &Palette) -> egui::Frame {
    egui::Frame::none()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0_f32, palette.edge))
        .rounding(Rounding::same(18.0))
        .inner_margin(egui::Margin::same(16.0))
}

/// Static first-run illustration: a white paper-like card with a blue
/// waveform and a small soft shadow. Sized 152 x 96 per the design reference.
pub fn onboarding_illustration(ui: &mut Ui) -> Response {
    let palette = current_palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::new(152.0, 96.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let paper = lerp_color(
            palette.surface,
            Color32::WHITE,
            if palette.dark { 0.12 } else { 1.0 },
        );
        let shadow = Color32::from_black_alpha(if palette.dark { 42 } else { 20 });
        let card = Rect::from_min_size(rect.min + Vec2::new(8.0, 8.0), Vec2::new(136.0, 76.0));
        ui.painter().rect_filled(
            card.translate(Vec2::new(0.0, 4.0)),
            Rounding::same(16.0),
            shadow,
        );
        ui.painter().rect_filled(card, Rounding::same(16.0), paper);
        ui.painter().rect_stroke(
            card,
            Rounding::same(16.0),
            Stroke::new(1.0_f32, palette.edge),
        );
        let heights = [
            10.0, 20.0, 34.0, 22.0, 42.0, 26.0, 36.0, 18.0, 40.0, 24.0, 32.0, 16.0, 26.0, 14.0,
        ];
        let bar_width = 4.0;
        let gap = 4.0;
        let total = heights.len() as f32 * bar_width + (heights.len() - 1) as f32 * gap;
        let mut x = card.center().x - total / 2.0;
        for height in heights {
            let bar = Rect::from_center_size(
                Pos2::new(x + bar_width / 2.0, card.center().y),
                Vec2::new(bar_width, height),
            );
            ui.painter()
                .rect_filled(bar, Rounding::same(2.0), palette.primary);
            x += bar_width + gap;
        }
    }
    response
}

/// Small microphone glyph in a circle. Paused uses the two-line mark; a badge
/// is drawn at the lower right without replacing the base mark.
pub fn status_icon(ui: &mut Ui, palette: &Palette, status: TrayStatus, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        draw_status_icon(ui, &rect, palette, status);
    }
    response
}

pub fn draw_status_icon(ui: &Ui, rect: &Rect, palette: &Palette, status: TrayStatus) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.42;
    let paused = status == TrayStatus::Paused;
    let base = if paused { palette.muted } else { palette.text };
    ui.painter()
        .circle_filled(center, radius, palette.surface_hover);
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(1.5_f32, palette.edge));
    if paused {
        let half = radius * 0.28;
        ui.painter().rect_filled(
            Rect::from_center_size(
                center + Vec2::new(-half * 0.8, 0.0),
                Vec2::new(half.max(2.0), radius * 1.05),
            ),
            Rounding::same(1.5),
            base,
        );
        ui.painter().rect_filled(
            Rect::from_center_size(
                center + Vec2::new(half * 0.8, 0.0),
                Vec2::new(half.max(2.0), radius * 1.05),
            ),
            Rounding::same(1.5),
            base,
        );
    } else {
        // Microphone capsule and stand, 1.5-pt line style.
        let mic_w = radius * 0.52;
        let mic_h = radius * 0.92;
        let capsule = Rect::from_center_size(
            center + Vec2::new(0.0, -radius * 0.10),
            Vec2::new(mic_w, mic_h),
        );
        ui.painter().rect_stroke(
            capsule,
            Rounding::same(mic_w / 2.0),
            Stroke::new(1.5_f32, base),
        );
        let stand_y = center.y + radius * 0.28;
        ui.painter().line_segment(
            [
                Pos2::new(center.x, stand_y),
                Pos2::new(center.x, center.y + radius * 0.62),
            ],
            Stroke::new(1.5_f32, base),
        );
        ui.painter().line_segment(
            [
                Pos2::new(center.x - radius * 0.34, center.y + radius * 0.62),
                Pos2::new(center.x + radius * 0.34, center.y + radius * 0.62),
            ],
            Stroke::new(1.5_f32, base),
        );
    }

    match status.badge() {
        TrayBadge::None => {}
        TrayBadge::NeedsAttention | TrayBadge::Error => {
            let badge_center =
                Pos2::new(rect.right() - radius * 0.18, rect.bottom() - radius * 0.18);
            let badge_radius = (radius * 0.42).max(6.0);
            let badge_color = match status.badge() {
                TrayBadge::NeedsAttention => palette.warning,
                TrayBadge::Error => palette.danger,
                TrayBadge::None => unreachable!(),
            };
            ui.painter()
                .circle_filled(badge_center, badge_radius, badge_color);
            let mark = if status.badge() == TrayBadge::Error {
                "×"
            } else {
                "!"
            };
            ui.painter().text(
                badge_center,
                Align2::CENTER_CENTER,
                mark,
                FontId::new(badge_radius * 1.35, egui::FontFamily::Proportional),
                Color32::WHITE,
            );
        }
    }
}

/// Small live waveform for recording / status cards. It updates at most 30 fps
/// and stays static when motion is reduced or recording is inactive.
pub fn live_waveform(ui: &mut Ui, palette: &Palette, level: f32, active: bool) -> Response {
    let width = 72.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let motion = motion_duration(ui.ctx(), 0.034);
        let time = if active && motion > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
            ui.ctx().input(|input| input.time) as f32
        } else {
            0.0
        };
        let count = 9;
        let bar_width = 3.0;
        let gap = 5.0;
        let total = count as f32 * bar_width + (count - 1) as f32 * gap;
        let mut x = rect.center().x - total / 2.0;
        for index in 0..count {
            let base = if active {
                let phase = index as f32 * 0.8 + time * 5.0;
                let mut amplitude = (0.25 + 0.75 * (level.clamp(0.0, 1.0).sqrt()))
                    * 0.5
                    * (0.55 + 0.45 * (phase.sin() * 0.5 + 0.5));
                amplitude = amplitude.max(0.08);
                18.0 * amplitude
            } else {
                4.0
            };
            let bar = Rect::from_center_size(
                Pos2::new(x + bar_width / 2.0, rect.center().y),
                Vec2::new(bar_width, base.max(3.0)),
            );
            ui.painter().rect_filled(
                bar,
                Rounding::same(1.5),
                if active {
                    palette.primary
                } else {
                    palette.muted
                },
            );
            x += bar_width + gap;
        }
    }
    response
}

/// Slide-up/fade in helper: returns (vertical_offset, opacity). `visible=false`
/// returns the starting position so a closing screen can fade out over 120 ms.
pub fn appear(ctx: &egui::Context, id: Id, visible: bool, offset: f32) -> (f32, f32) {
    let motion = motion_duration(ctx, 0.16);
    let t = if motion <= 0.0 {
        if visible {
            1.0
        } else {
            0.0
        }
    } else {
        ctx.animate_bool_with_time_and_easing(
            id,
            visible,
            motion,
            egui::emath::easing::quadratic_out,
        )
    };
    ((1.0 - t) * offset, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_reference_values_and_contrast_helpers() {
        let dark = palette(true);
        assert_eq!(dark.background, color(0x181819));
        assert_eq!(dark.surface, color(0x28292B));
        assert_eq!(dark.edge, color(0x343435));
        assert_eq!(dark.primary, color(0x0064D4));
        let light = palette(false);
        assert_eq!(light.background, color(0xF5F6F8));
        assert_eq!(light.surface, color(0xFFFFFF));
        assert_eq!(light.edge, color(0xE2E4E8));
        assert_eq!(
            lerp_color(dark.primary, dark.primary_hover, 0.0),
            dark.primary
        );
        assert_eq!(
            lerp_color(dark.primary, dark.primary_hover, 1.0),
            dark.primary_hover
        );
        assert_eq!(dark.warning, color(0xE07800));
        assert_eq!(dark.danger, color(0xD31A38));
    }

    #[test]
    fn motion_is_instant_when_style_disables_animation() {
        let ctx = egui::Context::default();
        assert!(motion_duration(&ctx, 0.16) > 0.0);
        ctx.style_mut(|style| style.animation_time = 0.0);
        assert_eq!(motion_duration(&ctx, 0.16), 0.0);
        let (dy, opacity) = appear(&ctx, Id::new("screen"), false, 6.0);
        assert_eq!(dy, 6.0);
        assert_eq!(opacity, 0.0);
    }
}
