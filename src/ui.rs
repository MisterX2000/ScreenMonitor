use std::time::Duration;

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::app::ScreenMonitorApp;
use crate::config::{AppConfig, MAX_OPACITY, REFRESH_PRESETS, SCALE_STEP};
use crate::crop::CropRect;
use crate::platform;

pub(crate) const STATUS_BAR_HEIGHT: f32 = 24.0;
const TOAST_DURATION: Duration = Duration::from_secs(3);
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_URL: &str = "https://github.com/MisterX2000/ScreenMonitor/releases";

pub(crate) struct ThemePalette {
    pub(crate) bar_bg: Color32,
    pub(crate) bar_border: Color32,
    pub(crate) text: Color32,
    pub(crate) muted: Color32,
    pub(crate) accent: Color32,
    pub(crate) preview_bg: Color32,
    pub(crate) help_bg: Color32,
    pub(crate) help_key: Color32,
    pub(crate) help_hint: Color32,
}

impl ThemePalette {
    pub(crate) fn from_theme(is_dark: bool, opacity: f32) -> Self {
        let text_alpha = (opacity.max(0.35) * 255.0).round() as u8;
        let bg_alpha = (opacity * 255.0).round() as u8;
        if is_dark {
            Self {
                bar_bg: Color32::from_rgba_unmultiplied(
                    20,
                    20,
                    26,
                    (opacity * 235.0).round() as u8,
                ),
                bar_border: Color32::from_rgba_unmultiplied(
                    255,
                    255,
                    255,
                    (opacity * 28.0).round() as u8,
                ),
                text: Color32::from_rgba_unmultiplied(225, 228, 235, text_alpha),
                muted: Color32::from_rgba_unmultiplied(150, 158, 172, text_alpha),
                accent: Color32::from_rgba_unmultiplied(110, 190, 255, text_alpha),
                preview_bg: Color32::from_rgba_unmultiplied(10, 10, 14, bg_alpha),
                help_bg: Color32::from_rgba_unmultiplied(18, 20, 26, 238),
                help_key: Color32::from_rgb(130, 200, 255),
                help_hint: Color32::from_gray(165),
            }
        } else {
            Self {
                bar_bg: Color32::from_rgba_unmultiplied(
                    242,
                    243,
                    247,
                    (opacity * 242.0).round() as u8,
                ),
                bar_border: Color32::from_rgba_unmultiplied(
                    0,
                    0,
                    0,
                    (opacity * 28.0).round() as u8,
                ),
                text: Color32::from_rgba_unmultiplied(32, 36, 44, text_alpha),
                muted: Color32::from_rgba_unmultiplied(108, 116, 130, text_alpha),
                accent: Color32::from_rgba_unmultiplied(10, 102, 210, text_alpha),
                preview_bg: Color32::from_rgba_unmultiplied(232, 234, 240, bg_alpha),
                help_bg: Color32::from_rgba_unmultiplied(248, 249, 252, 244),
                help_key: Color32::from_rgb(10, 102, 210),
                help_hint: Color32::from_gray(110),
            }
        }
    }
}

pub(crate) fn render_status_bar(
    app: &mut ScreenMonitorApp,
    ui: &mut egui::Ui,
    palette: &ThemePalette,
) {
    let ctx = ui.ctx().clone();

    egui::Panel::bottom("status_bar")
        .exact_size(STATUS_BAR_HEIGHT)
        .frame(
            egui::Frame::NONE
                .fill(palette.bar_bg)
                .inner_margin(egui::Margin::symmetric(8, 2))
                .stroke(Stroke::new(1.0, palette.bar_border)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let normal = palette.text;
                let accent = palette.accent;
                let muted = palette.muted;

                // Screen chip
                let total = app.monitors.len().max(1);
                let screen_label = format!("Screen: {}/{total}", app.active_monitor_idx + 1);
                let screen_resp = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(screen_label).size(12.0).color(normal),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Left-click: Next screen (→)\nRight-click: Previous screen (←)");
                if screen_resp.clicked() {
                    app.cycle_monitor(&ctx, 1);
                } else if screen_resp.secondary_clicked() {
                    app.cycle_monitor(&ctx, -1);
                }

                // Scale chip
                let scale_resp = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(format!("Scale: {:.1}", app.config.scale))
                                .size(12.0)
                                .color(normal),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text(
                        "Left-click: Larger (↑ / Scroll Up)\nRight-click: Smaller (↓ / Scroll Down)",
                    );
                if scale_resp.clicked() {
                    app.adjust_scale(&ctx, -SCALE_STEP);
                } else if scale_resp.secondary_clicked() {
                    app.adjust_scale(&ctx, SCALE_STEP);
                }

                // Rate chip
                let rate_str = app.config.refresh_preset().label;
                let rate_resp = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(format!("Rate: {rate_str}"))
                                .size(12.0)
                                .color(normal),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text(format!(
                        "Left-click: Faster (PgDn)\nRight-click: Slower (PgUp)\nActual: {:.1} fps",
                        app.actual_fps
                    ));
                if rate_resp.clicked() {
                    app.cycle_refresh_rate(&ctx, -1);
                } else if rate_resp.secondary_clicked() {
                    app.cycle_refresh_rate(&ctx, 1);
                }

                if app.is_cropped() {
                    let crop_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new("Cropped").size(12.0).color(accent),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Click or press Esc / double-click preview to reset crop");
                    if crop_resp.clicked() {
                        app.reset_crop(&ctx);
                    }
                }

                if app.config.top_most {
                    let top_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new("TopMost").size(12.0).color(accent),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Click or press T to toggle TopMost");
                    if top_resp.clicked() {
                        app.toggle_top_most(&ctx);
                    }
                }

                if app.config.lock_aspect_ratio {
                    let aspect_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new("Aspect").size(12.0).color(accent),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Aspect ratio locked — click or press A to unlock");
                    if aspect_resp.clicked() {
                        app.toggle_aspect_lock(&ctx);
                    }
                }

                if app.config.opacity < MAX_OPACITY - 0.005 {
                    let op_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "{}%",
                                    (app.config.opacity * 100.0).round() as u32
                                ))
                                .size(12.0)
                                .color(accent),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Click to reset opacity to 100% ([ / ] to adjust)");
                    if op_resp.clicked() {
                        app.set_opacity(&ctx, MAX_OPACITY);
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let help_btn = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new("?").size(12.0).strong().color(
                                    if app.show_help { accent } else { normal },
                                ),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Keyboard & mouse shortcuts (H / ?)");
                    if help_btn.clicked() {
                        app.show_help = !app.show_help;
                    }

                    let version_label = format!("v{APP_VERSION}");
                    let version_btn = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(version_label).size(11.0).color(muted),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "ScreenMonitor v{APP_VERSION}\nClick to open GitHub Releases"
                        ));
                    if version_btn.clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(RELEASES_URL));
                    }
                });
            });
        });
}

fn render_context_menu(app: &mut ScreenMonitorApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.set_min_width(190.0);

    ui.menu_button("Monitors", |ui| {
        if app.monitors.is_empty() {
            ui.label("No monitors detected");
        } else {
            let monitors = app.monitors.clone();
            for (idx, m) in monitors.iter().enumerate() {
                let selected = idx == app.active_monitor_idx;
                if ui
                    .selectable_label(selected, m.display_label(idx))
                    .clicked()
                {
                    app.select_monitor(ctx, idx);
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui.button("Refresh Monitors (R)").clicked() {
            app.worker.refresh_monitors();
            ui.close();
        }
    });

    ui.menu_button("Refresh Rate", |ui| {
        for (idx, preset) in REFRESH_PRESETS.iter().enumerate() {
            let selected = idx == app.config.refresh_index;
            if ui.selectable_label(selected, preset.menu_label).clicked() {
                app.set_refresh_index(ctx, idx);
                ui.close();
            }
        }
    });

    ui.menu_button("Window Scale", |ui| {
        if ui.button("Scale Up (↑)").clicked() {
            app.adjust_scale(ctx, -SCALE_STEP);
        }
        if ui.button("Scale Down (↓)").clicked() {
            app.adjust_scale(ctx, SCALE_STEP);
        }
        ui.separator();
        for preset in [1.0, 2.0, 3.0, 4.0, 5.0] {
            let selected = (app.config.scale - preset).abs() < 0.05;
            if ui
                .selectable_label(selected, format!("Scale {:.1}", preset))
                .clicked()
            {
                app.set_scale(ctx, preset);
                ui.close();
            }
        }
    });

    ui.separator();

    if ui
        .button(if app.crop_mode {
            "Cancel Crop Mode (Esc)"
        } else {
            "Crop Region… (C / Shift+Drag)"
        })
        .clicked()
    {
        app.crop_mode = !app.crop_mode;
        app.crop_drag_start = None;
        app.crop_drag_current = None;
        ui.close();
    }
    if ui
        .add_enabled(app.is_cropped(), egui::Button::new("Reset Crop (Esc)"))
        .clicked()
    {
        app.reset_crop(ctx);
        ui.close();
    }

    ui.separator();

    let mut top_most = app.config.top_most;
    if ui.checkbox(&mut top_most, "TopMost (T)").clicked() {
        app.toggle_top_most(ctx);
        ui.close();
    }
    let mut borderless = app.config.borderless;
    if ui.checkbox(&mut borderless, "Borderless PiP (B)").clicked() {
        app.toggle_borderless(ctx);
        ui.close();
    }
    let mut lock_aspect = app.config.lock_aspect_ratio;
    if ui
        .checkbox(&mut lock_aspect, "Lock Aspect Ratio (A)")
        .clicked()
    {
        app.toggle_aspect_lock(ctx);
        ui.close();
    }
    let mut click_through = app.click_through;
    if ui
        .checkbox(&mut click_through, "Click-through (X)")
        .clicked()
    {
        app.set_click_through(ctx, !app.click_through);
        ui.close();
    }

    ui.separator();

    let mut opacity_pct = (app.config.opacity * 100.0).round() as u32;
    if ui
        .add(
            egui::Slider::new(&mut opacity_pct, 15..=100)
                .text("Opacity")
                .suffix("%"),
        )
        .changed()
    {
        app.set_opacity(ctx, opacity_pct as f32 / 100.0);
    }

    ui.separator();

    let mut save_enabled = app.can_save();
    let config_hint = AppConfig::config_path()
        .map(|p| {
            if app.session_no_save {
                format!(
                    "Disabled via --no-save for this session\nConfig file: {}",
                    p.display()
                )
            } else {
                format!("Config file: {}", p.display())
            }
        })
        .unwrap_or_else(|| "Persist settings between launches".to_string());
    if ui
        .checkbox(&mut save_enabled, "Save Settings")
        .on_hover_text(config_hint)
        .clicked()
    {
        app.set_save_settings(ctx, save_enabled);
        ui.close();
    }
    let reset_label = if cfg!(target_os = "macos") {
        "Reset Settings (⌘⇧R)"
    } else {
        "Reset Settings (Ctrl+Shift+R)"
    };
    if ui.button(reset_label).clicked() {
        app.reset_settings(ctx);
        ui.close();
    }

    ui.separator();

    if ui.button("Keyboard Shortcuts (?)").clicked() {
        app.show_help = true;
        ui.close();
    }
}

pub(crate) fn render_preview(
    app: &mut ScreenMonitorApp,
    ui: &mut egui::Ui,
    palette: &ThemePalette,
) {
    let ctx = ui.ctx().clone();
    let opacity = app.render_opacity();
    let bg_alpha = (opacity * 255.0).round() as u8;

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(palette.preview_bg))
        .show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());

            // Right-click context menu
            let mut action_menu = false;
            resp.context_menu(|ui| {
                action_menu = true;
                render_context_menu(app, ui, &ctx);
            });

            // Scroll-wheel scaling
            let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
            if resp.hovered() && !action_menu && scroll_y.abs() > 1.0 {
                if scroll_y > 0.0 {
                    app.adjust_scale(&ctx, -SCALE_STEP);
                } else {
                    app.adjust_scale(&ctx, SCALE_STEP);
                }
            }

            let crop = app.current_crop();
            let ppp = ctx.pixels_per_point().max(1.0);
            let fit_rect = if let Some(tex) = &app.texture {
                let [fw, fh] = app.frame_size;
                let aspect = crop.aspect_ratio(fw, fh);
                let fit = fit_aspect(avail, aspect);
                let target_w = (fit.width() * ppp).round().max(1.0) as u32;
                let target_h = (fit.height() * ppp).round().max(1.0) as u32;
                app.worker.set_capture_target([target_w, target_h], crop);
                let tint = Color32::from_rgba_unmultiplied(255, 255, 255, bg_alpha);
                ui.painter()
                    .image(tex.id(), fit, crop.uv_within(app.texture_crop), tint);
                Some(fit)
            } else {
                let target_w = (avail.width() * ppp).round().max(1.0) as u32;
                let target_h = (avail.height() * ppp).round().max(1.0) as u32;
                app.worker.set_capture_target([target_w, target_h], crop);
                let msg = app
                    .last_error
                    .as_deref()
                    .unwrap_or("Waiting for screen capture…");
                ui.painter().text(
                    avail.center(),
                    egui::Align2::CENTER_CENTER,
                    msg,
                    egui::FontId::proportional(13.0),
                    palette.text,
                );
                None
            };

            // Handle inline error banner when texture is stale/failing
            if app.texture.is_some()
                && let Some(err) = &app.last_error
            {
                let banner_rect = Rect::from_min_max(
                    avail.left_top() + Vec2::new(8.0, 8.0),
                    Pos2::new(avail.right() - 8.0, avail.top() + 56.0),
                );
                ui.painter().rect_filled(
                    banner_rect,
                    6.0,
                    Color32::from_rgba_unmultiplied(120, 28, 28, 220),
                );
                ui.painter().text(
                    banner_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    err,
                    egui::FontId::proportional(11.5),
                    Color32::WHITE,
                );
            }

            // Crop mode / Shift+Drag interaction
            let shift_held = ctx.input(|i| i.modifiers.shift);
            let wants_crop = app.crop_mode || shift_held;

            if wants_crop && fit_rect.is_some() {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
            }

            if let Some(fit) = fit_rect {
                let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
                let pressed = ctx.input(|i| i.pointer.primary_pressed());
                let down = ctx.input(|i| i.pointer.primary_down());
                let released = ctx.input(|i| i.pointer.primary_released());

                if wants_crop && pressed && resp.hovered() {
                    if let Some(pos) = pointer_pos {
                        let clamped = clamp_pos_to_rect(pos, fit);
                        app.crop_drag_start = Some(clamped);
                        app.crop_drag_current = Some(clamped);
                    }
                } else if app.crop_drag_start.is_some() && down {
                    if let Some(pos) = pointer_pos {
                        app.crop_drag_current = Some(clamp_pos_to_rect(pos, fit));
                    }
                } else if app.crop_drag_start.is_some()
                    && released
                    && let (Some(a), Some(b)) =
                        (app.crop_drag_start.take(), app.crop_drag_current.take())
                {
                    let rel = CropRect {
                        min_x: (a.x - fit.min.x) / fit.width().max(1.0),
                        min_y: (a.y - fit.min.y) / fit.height().max(1.0),
                        max_x: (b.x - fit.min.x) / fit.width().max(1.0),
                        max_y: (b.y - fit.min.y) / fit.height().max(1.0),
                    };
                    if let Some(new_crop) = crop.sub_crop(rel) {
                        app.config.crop = Some(new_crop);
                        app.crop_mode = false;
                        app.apply_scale_resize(&ctx);
                        app.update_title(&ctx);
                        app.mark_dirty();
                        app.show_toast(&ctx, "Region cropped (Esc or double-click to reset)");
                    }
                }

                // Draw active crop selection rectangle
                if let (Some(a), Some(b)) = (app.crop_drag_start, app.crop_drag_current) {
                    let sel = Rect::from_two_pos(a, b);
                    ui.painter().rect_filled(
                        sel,
                        0.0,
                        Color32::from_rgba_unmultiplied(110, 190, 255, 45),
                    );
                    ui.painter().rect_stroke(
                        sel,
                        0.0,
                        Stroke::new(1.5, Color32::from_rgb(110, 190, 255)),
                        StrokeKind::Inside,
                    );
                }
            }

            // Double-click resets crop
            if resp.double_clicked() && app.is_cropped() && !wants_crop {
                app.reset_crop(&ctx);
            }

            // Borderless PiP drag & edge resize
            if app.config.borderless && !wants_crop && app.crop_drag_start.is_none() {
                let vp_rect = ctx.content_rect();
                let hovered_pos = ctx.input(|i| i.pointer.hover_pos());
                let resizing = hovered_pos
                    .is_some_and(|p| platform::handle_borderless_resize(&ctx, p, vp_rect));
                if !resizing && resp.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                // Subtle hover pill near bottom edge of frameless PiP window
                if let Some(p) = hovered_pos
                    && p.y > vp_rect.max.y - 44.0
                {
                    let pill_text = format!(
                        "Screen {} • {} • B Exit PiP • ?",
                        app.active_monitor_idx + 1,
                        app.config.refresh_preset().label
                    );
                    let galley = ui.painter().layout_no_wrap(
                        pill_text,
                        egui::FontId::proportional(11.0),
                        Color32::from_gray(235),
                    );
                    let pill_size = galley.size() + Vec2::new(16.0, 8.0);
                    let pill_rect = Rect::from_center_size(
                        Pos2::new(avail.center().x, avail.max.y - 18.0),
                        pill_size,
                    );
                    ui.painter().rect_filled(
                        pill_rect,
                        10.0,
                        Color32::from_rgba_unmultiplied(15, 15, 20, 205),
                    );
                    ui.painter().galley(
                        pill_rect.min + Vec2::new(8.0, 4.0),
                        galley,
                        Color32::WHITE,
                    );
                }
            }

            // Crop-mode indicator pill
            if app.crop_mode && app.crop_drag_start.is_none() {
                let label = "Crop Mode: Drag to select (Esc to cancel)";
                let galley = ui.painter().layout_no_wrap(
                    label.to_string(),
                    egui::FontId::proportional(11.5),
                    Color32::WHITE,
                );
                let pill_size = galley.size() + Vec2::new(18.0, 8.0);
                let pill_rect = Rect::from_center_size(
                    Pos2::new(avail.center().x, avail.min.y + 20.0),
                    pill_size,
                );
                ui.painter().rect_filled(
                    pill_rect,
                    10.0,
                    Color32::from_rgba_unmultiplied(30, 100, 175, 225),
                );
                ui.painter()
                    .galley(pill_rect.min + Vec2::new(9.0, 4.0), galley, Color32::WHITE);
            }

            // Fading toast notification
            if let Some((msg, created)) = &app.toast {
                let elapsed = created.elapsed();
                if elapsed < TOAST_DURATION {
                    let remain = (TOAST_DURATION - elapsed).as_secs_f32();
                    let fade = (remain / 0.5).clamp(0.0, 1.0);
                    let bg_a = (fade * 210.0) as u8;
                    let fg_a = (fade * 245.0) as u8;
                    let galley = ui.painter().layout_no_wrap(
                        msg.clone(),
                        egui::FontId::proportional(11.5),
                        Color32::from_rgba_unmultiplied(245, 247, 250, fg_a),
                    );
                    let pill_size = galley.size() + Vec2::new(18.0, 8.0);
                    let pill_rect = Rect::from_center_size(
                        Pos2::new(avail.center().x, avail.max.y - 24.0),
                        pill_size,
                    );
                    ui.painter().rect_filled(
                        pill_rect,
                        10.0,
                        Color32::from_rgba_unmultiplied(18, 20, 26, bg_a),
                    );
                    ui.painter().galley(
                        pill_rect.min + Vec2::new(9.0, 4.0),
                        galley,
                        Color32::WHITE,
                    );
                    ctx.request_repaint_after(Duration::from_millis(50));
                } else {
                    app.toast = None;
                }
            }
        });
}

pub(crate) fn render_help_overlay(
    app: &mut ScreenMonitorApp,
    ctx: &egui::Context,
    palette: &ThemePalette,
) {
    if !app.show_help {
        return;
    }
    egui::Window::new("Shortcuts & Controls")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(palette.help_bg)
                .inner_margin(egui::Margin::same(14)),
        )
        .show(ctx, |ui| {
            egui::Grid::new("help_grid")
                .num_columns(2)
                .spacing([18.0, 4.0])
                .show(ui, |ui| {
                    let rows = [
                        ("→ / ←", "Next / previous screen"),
                        ("↑ / ↓", "Scale window up / down"),
                        ("PgUp / PgDn", "Slower / faster refresh rate"),
                        ("T", "Toggle TopMost"),
                        ("B", "Toggle borderless PiP"),
                        ("A", "Toggle aspect ratio lock"),
                        ("X", "Toggle click-through (re-focus to exit)"),
                        ("[ / ]", "Decrease / increase opacity"),
                        ("C / Shift+Drag", "Select crop region"),
                        ("Esc / Double-click", "Reset crop (or close overlay)"),
                        ("R", "Refresh monitor list"),
                        ("Cmd/Ctrl+Shift+R", "Reset settings to defaults"),
                        ("Scroll wheel", "Scale window up / down"),
                        ("Right-click", "Open context menu"),
                        ("H / ?", "Toggle this help overlay"),
                    ];
                    for (key, desc) in rows {
                        ui.label(
                            egui::RichText::new(key)
                                .monospace()
                                .size(12.0)
                                .color(palette.help_key),
                        );
                        ui.label(egui::RichText::new(desc).size(12.0));
                        ui.end_row();
                    }
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Press Esc, H, or ? to close")
                        .size(11.0)
                        .color(palette.help_hint),
                );
            });
        });
}

fn fit_aspect(bounds: Rect, aspect: f32) -> Rect {
    if bounds.width() <= 0.0 || bounds.height() <= 0.0 || aspect <= 0.0 {
        return bounds;
    }
    let bounds_aspect = bounds.width() / bounds.height();
    let (w, h) = if bounds_aspect > aspect {
        (bounds.height() * aspect, bounds.height())
    } else {
        (bounds.width(), bounds.width() / aspect)
    };
    Rect::from_center_size(bounds.center(), Vec2::new(w, h))
}

fn clamp_pos_to_rect(pos: Pos2, rect: Rect) -> Pos2 {
    Pos2::new(
        pos.x.clamp(rect.min.x, rect.max.x),
        pos.y.clamp(rect.min.y, rect.max.y),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_aspect_letterboxes_and_pillarboxes() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));

        // Wider aspect than 4:3 bounds -> full width, centered vertically.
        let wide = fit_aspect(bounds, 2.0);
        assert!((wide.width() - 800.0).abs() < 1e-3);
        assert!((wide.height() - 400.0).abs() < 1e-3);
        assert!((wide.center().x - bounds.center().x).abs() < 1e-3);
        assert!((wide.center().y - bounds.center().y).abs() < 1e-3);

        // Taller aspect than 4:3 bounds -> full height, centered horizontally.
        let tall = fit_aspect(bounds, 1.0);
        assert!((tall.width() - 600.0).abs() < 1e-3);
        assert!((tall.height() - 600.0).abs() < 1e-3);
        assert!((tall.center().x - bounds.center().x).abs() < 1e-3);
    }

    #[test]
    fn clamp_pos_keeps_point_inside_rect() {
        let rect = Rect::from_min_max(Pos2::new(10.0, 20.0), Pos2::new(110.0, 220.0));
        assert_eq!(
            clamp_pos_to_rect(Pos2::new(-5.0, 300.0), rect),
            Pos2::new(10.0, 220.0)
        );
        assert_eq!(
            clamp_pos_to_rect(Pos2::new(50.0, 80.0), rect),
            Pos2::new(50.0, 80.0)
        );
    }
}
