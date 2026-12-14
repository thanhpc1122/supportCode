use eframe::egui::{self, Color32, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle};

use crate::core::models::{DiffLine, DiffLineKind, PatchStatus, SideBySideRow, ThemeMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffViewMode {
    #[default]
    Unified,
    SideBySide,
}

#[derive(Debug, Clone)]
pub struct ToastNotification {
    pub id: u64,
    pub level: LogLevel,
    pub message: String,
    pub action_label: Option<String>,
    pub action_open_wwtxt: bool,
    pub created_at: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct StudioPalette {
    pub is_dark: bool,
    pub bg_canvas: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_elevated: Color32,
    pub border: Color32,
    pub border_soft: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_bg: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub teal: Color32,
    pub teal_bg: Color32,
    pub diff_add_bg: Color32,
    pub diff_add_fg: Color32,
    pub diff_del_bg: Color32,
    pub diff_del_fg: Color32,
    pub diff_hunk_bg: Color32,
    pub diff_hunk_fg: Color32,
    pub diff_gutter_bg: Color32,
}

impl StudioPalette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                is_dark: true,
                bg_canvas: Color32::from_rgb(13, 18, 30),
                bg_panel: Color32::from_rgb(18, 24, 39),
                bg_card: Color32::from_rgb(24, 32, 50),
                bg_elevated: Color32::from_rgb(33, 44, 68),
                border: Color32::from_rgb(51, 65, 92),
                border_soft: Color32::from_rgb(38, 49, 72),
                text_primary: Color32::from_rgb(241, 245, 249),
                text_secondary: Color32::from_rgb(203, 213, 225),
                text_muted: Color32::from_rgb(148, 163, 184),
                accent: Color32::from_rgb(99, 102, 241),
                accent_bg: Color32::from_rgb(30, 35, 74),
                success: Color32::from_rgb(52, 211, 153),
                success_bg: Color32::from_rgb(15, 56, 46),
                warning: Color32::from_rgb(251, 191, 36),
                warning_bg: Color32::from_rgb(64, 47, 19),
                danger: Color32::from_rgb(248, 113, 113),
                danger_bg: Color32::from_rgb(68, 26, 36),
                teal: Color32::from_rgb(45, 212, 191),
                teal_bg: Color32::from_rgb(17, 56, 59),
                diff_add_bg: Color32::from_rgb(17, 50, 40),
                diff_add_fg: Color32::from_rgb(134, 239, 172),
                diff_del_bg: Color32::from_rgb(60, 24, 34),
                diff_del_fg: Color32::from_rgb(252, 165, 165),
                diff_hunk_bg: Color32::from_rgb(24, 40, 72),
                diff_hunk_fg: Color32::from_rgb(165, 180, 252),
                diff_gutter_bg: Color32::from_rgb(17, 23, 38),
            },
            ThemeMode::Light => Self {
                is_dark: false,
                bg_canvas: Color32::from_rgb(246, 248, 252),
                bg_panel: Color32::from_rgb(255, 255, 255),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_elevated: Color32::from_rgb(241, 245, 249),
                border: Color32::from_rgb(203, 213, 225),
                border_soft: Color32::from_rgb(226, 232, 240),
                text_primary: Color32::from_rgb(15, 23, 42),
                text_secondary: Color32::from_rgb(51, 65, 85),
                text_muted: Color32::from_rgb(100, 116, 139),
                accent: Color32::from_rgb(79, 70, 229),
                accent_bg: Color32::from_rgb(238, 242, 255),
                success: Color32::from_rgb(5, 150, 105),
                success_bg: Color32::from_rgb(209, 250, 229),
                warning: Color32::from_rgb(180, 83, 9),
                warning_bg: Color32::from_rgb(254, 243, 199),
                danger: Color32::from_rgb(220, 38, 38),
                danger_bg: Color32::from_rgb(254, 226, 226),
                teal: Color32::from_rgb(13, 148, 136),
                teal_bg: Color32::from_rgb(204, 251, 241),
                diff_add_bg: Color32::from_rgb(230, 251, 239),
                diff_add_fg: Color32::from_rgb(6, 95, 70),
                diff_del_bg: Color32::from_rgb(254, 234, 234),
                diff_del_fg: Color32::from_rgb(153, 27, 27),
                diff_hunk_bg: Color32::from_rgb(238, 242, 255),
                diff_hunk_fg: Color32::from_rgb(67, 56, 202),
                diff_gutter_bg: Color32::from_rgb(248, 250, 252),
            },
        }
    }
}

pub fn apply_studio_theme(ctx: &egui::Context, mode: ThemeMode) {
    let p = StudioPalette::for_mode(mode);
    let mut visuals = if p.is_dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.override_text_color = Some(p.text_primary);
    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_panel;
    visuals.extreme_bg_color = if p.is_dark {
        Color32::from_rgb(10, 14, 25)
    } else {
        Color32::from_rgb(248, 250, 252)
    };
    visuals.faint_bg_color = p.bg_elevated;
    visuals.code_bg_color = p.bg_elevated;
    visuals.window_rounding = Rounding::same(10.0);
    visuals.menu_rounding = Rounding::same(8.0);
    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.selection.bg_fill = p.accent_bg;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);
    visuals.hyperlink_color = p.accent;

    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.weak_bg_fill = p.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_soft);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_secondary);
    visuals.widgets.noninteractive.rounding = Rounding::same(7.0);

    visuals.widgets.inactive.bg_fill = p.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = p.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_soft);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.rounding = Rounding::same(7.0);

    visuals.widgets.hovered.bg_fill = if p.is_dark {
        Color32::from_rgb(44, 57, 86)
    } else {
        Color32::from_rgb(226, 232, 240)
    };
    visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.rounding = Rounding::same(7.0);

    visuals.widgets.active.bg_fill = p.accent_bg;
    visuals.widgets.active.weak_bg_fill = p.accent_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.rounding = Rounding::same(7.0);

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.5);
    style.spacing.window_margin = Margin::same(14.0);
    style.spacing.indent = 16.0;
    style.text_styles = [
        (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.3, FontFamily::Monospace)),
        (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
    ]
    .into();

    ctx.set_style(style);
}

pub fn card_frame(p: &StudioPalette) -> egui::Frame {
    egui::Frame::default()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.border_soft))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(12.0, 10.0))
}

pub fn subcard_frame(p: &StudioPalette, selected: bool) -> egui::Frame {
    egui::Frame::default()
        .fill(if selected { p.accent_bg } else { p.bg_card })
        .stroke(Stroke::new(
            if selected { 1.4_f32 } else { 1.0_f32 },
            if selected { p.accent } else { p.border_soft },
        ))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
}

pub fn status_pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::default()
        .fill(bg)
        .stroke(Stroke::new(0.8_f32, fg.gamma_multiply(0.45)))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(8.0, 2.5))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).small().strong().color(fg));
        });
}

pub fn cta_button(
    text: &str,
    enabled: bool,
    fill: Color32,
    p: &StudioPalette,
) -> egui::Button<'static> {
    let btn_fill = if enabled { fill } else { p.bg_elevated };
    let txt_color = if enabled { Color32::WHITE } else { p.text_muted };
    egui::Button::new(egui::RichText::new(text.to_owned()).strong().color(txt_color))
        .fill(btn_fill)
        .stroke(Stroke::new(
            1.0_f32,
            if enabled { fill } else { p.border_soft },
        ))
        .rounding(Rounding::same(7.0))
}

pub fn log_level_color(level: LogLevel, p: &StudioPalette) -> Color32 {
    match level {
        LogLevel::Info => p.accent,
        LogLevel::Success => p.success,
        LogLevel::Warning => p.warning,
        LogLevel::Error => p.danger,
    }
}

pub fn log_level_bg(level: LogLevel, p: &StudioPalette) -> Color32 {
    match level {
        LogLevel::Info => p.accent_bg,
        LogLevel::Success => p.success_bg,
        LogLevel::Warning => p.warning_bg,
        LogLevel::Error => p.danger_bg,
    }
}

pub fn patch_status_colors(status: &PatchStatus, p: &StudioPalette) -> (Color32, Color32) {
    match status {
        PatchStatus::FullFileReady => (p.accent, p.accent_bg),
        PatchStatus::PatchExactReady => (p.success, p.success_bg),
        PatchStatus::AlreadyApplied => (p.teal, p.teal_bg),
        PatchStatus::ReviewRequired | PatchStatus::StaleSource => (p.warning, p.warning_bg),
        PatchStatus::FailedNoFile | PatchStatus::Failed => (p.danger, p.danger_bg),
    }
}

pub fn ext_badge_color(ext: &str, p: &StudioPalette) -> Color32 {
    match ext {
        ".rs" | ".toml" | ".go" | ".java" | ".kt" => p.warning,
        ".ts" | ".tsx" | ".js" | ".jsx" | ".mts" | ".cts" | ".mjs" | ".cjs" | ".vue"
        | ".svelte" => p.accent,
        ".py" | ".pyw" | ".sh" | ".ps1" | ".bat" | ".cmd" | ".vbs" => p.success,
        ".json" | ".yaml" | ".yml" | ".sql" | ".prisma" | ".graphql" | ".proto" | ".csv"
        | ".tsv" | ".env" | ".conf" | ".properties" | ".dockerfile" | ".gitignore" | "(cfg)" => {
            p.teal
        }
        ".css" | ".scss" | ".sass" | ".less" | ".html" | ".md" | ".mdx" => p.danger,
        ".log" | ".txt" | "(none)" => p.text_secondary,
        _ => p.text_muted,
    }
}

pub fn draw_health_bar(
    ui: &mut egui::Ui,
    fraction: f32,
    fill: Color32,
    p: &StudioPalette,
    width: f32,
) {
    let desired = egui::vec2(width.max(40.0), 8.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let rounding = Rounding::same(4.0);
    ui.painter().rect_filled(rect, rounding, p.bg_elevated);
    let clamped = fraction.clamp(0.0, 1.0);
    if clamped > 0.0 {
        let mut fill_rect = rect;
        fill_rect.max.x = rect.min.x + (rect.width() * clamped).max(6.0).min(rect.width());
        ui.painter().rect_filled(fill_rect, rounding, fill);
    }
}

pub fn render_cached_diff(
    ui: &mut egui::Ui,
    p: &StudioPalette,
    lines: &[DiffLine],
    sbs: &[SideBySideRow],
    mode: DiffViewMode,
    scroll_id: &str,
    scroll_to_row: Option<usize>,
) {
    if lines.is_empty() {
        card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                status_pill(ui, "SYNCED", p.teal, p.teal_bg);
                ui.label(
                    egui::RichText::new("Nội dung giống hệt 100% — không có thay đổi nào.")
                        .color(p.text_secondary),
                );
            });
        });
        return;
    }

    let row_height = 20.0_f32;
    let avail_w = (ui.available_width() - 16.0).max(400.0);

    egui::Frame::default()
        .fill(p.diff_gutter_bg)
        .stroke(Stroke::new(1.0_f32, p.border_soft))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(4.0))
        .show(ui, |ui| {
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(scroll_id)
                .auto_shrink([false, false]);
            if let Some(target_row) = scroll_to_row {
                scroll = scroll.vertical_scroll_offset((target_row as f32) * row_height);
            }

            match mode {
                DiffViewMode::Unified => {
                    scroll.show_rows(ui, row_height, lines.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let line = &lines[idx];
                            let (row_bg, fg, sign) = match line.kind {
                                DiffLineKind::Hunk => (p.diff_hunk_bg, p.diff_hunk_fg, "@"),
                                DiffLineKind::Added => (p.diff_add_bg, p.diff_add_fg, "+"),
                                DiffLineKind::Removed => (p.diff_del_bg, p.diff_del_fg, "-"),
                                DiffLineKind::Context => {
                                    (Color32::TRANSPARENT, p.text_primary, " ")
                                }
                            };
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(avail_w, row_height),
                                egui::Sense::hover(),
                            );
                            if row_bg != Color32::TRANSPARENT {
                                ui.painter().rect_filled(rect, Rounding::ZERO, row_bg);
                            }

                            let text_pos = rect.min + egui::vec2(6.0, 2.5);
                            let clip = ui.painter().with_clip_rect(rect);
                            if line.kind == DiffLineKind::Hunk {
                                clip.text(
                                    text_pos,
                                    egui::Align2::LEFT_TOP,
                                    &line.text,
                                    FontId::monospace(12.0),
                                    fg,
                                );
                            } else {
                                let old_s = line
                                    .old_line
                                    .map(|n| format!("{:>4}", n))
                                    .unwrap_or_else(|| "    ".into());
                                let new_s = line
                                    .new_line
                                    .map(|n| format!("{:>4}", n))
                                    .unwrap_or_else(|| "    ".into());
                                let gutter = format!("{} {} │ ", old_s, new_s);
                                clip.text(
                                    text_pos,
                                    egui::Align2::LEFT_TOP,
                                    &gutter,
                                    FontId::monospace(11.5),
                                    p.text_muted,
                                );
                                clip.text(
                                    text_pos + egui::vec2(92.0, 0.0),
                                    egui::Align2::LEFT_TOP,
                                    format!("{} {}", sign, line.text),
                                    FontId::monospace(12.0),
                                    fg,
                                );
                            }
                        }
                    });
                }
                DiffViewMode::SideBySide => {
                    let half_w = (avail_w * 0.5).max(180.0);
                    scroll.show_rows(ui, row_height, sbs.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let row = &sbs[idx];
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(avail_w, row_height),
                                egui::Sense::hover(),
                            );

                            if row.is_hunk {
                                ui.painter().rect_filled(rect, Rounding::ZERO, p.diff_hunk_bg);
                                ui.painter().with_clip_rect(rect).text(
                                    rect.min + egui::vec2(8.0, 2.5),
                                    egui::Align2::LEFT_TOP,
                                    &row.hunk_text,
                                    FontId::monospace(12.0),
                                    p.diff_hunk_fg,
                                );
                                continue;
                            }

                            let left_rect = egui::Rect::from_min_size(
                                rect.min,
                                egui::vec2(half_w - 1.0, row_height),
                            );
                            let right_rect = egui::Rect::from_min_size(
                                egui::pos2(rect.min.x + half_w + 1.0, rect.min.y),
                                egui::vec2((avail_w - half_w - 1.0).max(120.0), row_height),
                            );

                            let (l_bg, l_fg) = match row.left_kind {
                                DiffLineKind::Removed => (p.diff_del_bg, p.diff_del_fg),
                                _ => (Color32::TRANSPARENT, p.text_primary),
                            };
                            let (r_bg, r_fg) = match row.right_kind {
                                DiffLineKind::Added => (p.diff_add_bg, p.diff_add_fg),
                                _ => (Color32::TRANSPARENT, p.text_primary),
                            };

                            if l_bg != Color32::TRANSPARENT {
                                ui.painter().rect_filled(left_rect, Rounding::ZERO, l_bg);
                            }
                            if r_bg != Color32::TRANSPARENT {
                                ui.painter().rect_filled(right_rect, Rounding::ZERO, r_bg);
                            }
                            ui.painter().line_segment(
                                [
                                    egui::pos2(rect.min.x + half_w, rect.min.y),
                                    egui::pos2(rect.min.x + half_w, rect.max.y),
                                ],
                                Stroke::new(1.0_f32, p.border_soft),
                            );

                            let l_clip = ui.painter().with_clip_rect(left_rect);
                            if let Some(ln) = row.left_line {
                                l_clip.text(
                                    left_rect.min + egui::vec2(4.0, 2.5),
                                    egui::Align2::LEFT_TOP,
                                    format!("{:>4} ", ln),
                                    FontId::monospace(11.3),
                                    p.text_muted,
                                );
                                l_clip.text(
                                    left_rect.min + egui::vec2(42.0, 2.5),
                                    egui::Align2::LEFT_TOP,
                                    &row.left_text,
                                    FontId::monospace(11.8),
                                    l_fg,
                                );
                            }

                            let r_clip = ui.painter().with_clip_rect(right_rect);
                            if let Some(rn) = row.right_line {
                                r_clip.text(
                                    right_rect.min + egui::vec2(4.0, 2.5),
                                    egui::Align2::LEFT_TOP,
                                    format!("{:>4} ", rn),
                                    FontId::monospace(11.3),
                                    p.text_muted,
                                );
                                r_clip.text(
                                    right_rect.min + egui::vec2(42.0, 2.5),
                                    egui::Align2::LEFT_TOP,
                                    &row.right_text,
                                    FontId::monospace(11.8),
                                    r_fg,
                                );
                            }
                        }
                    });
                }
            }
        });
}
