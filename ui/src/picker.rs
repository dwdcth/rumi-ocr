//! picker —— 内置冻结帧选择器（独立全屏无边框窗口）与 xcap 窗口列表对话框。
//!
//! 迁移到 CPUI 0.4.3 后：
//! - Wayland 下无法 `hide_window()`，因此进入冻结帧选区时先关闭 `Window::MAIN`、
//!   抓全屏帧后打开独立全屏无边框 `picker_window()`；取消或完成时关闭该窗口并
//!   重新打开 `Window::MAIN`（全部业务状态保存在 `RumiApp` 中，不丢失）；
//! - 使用 `Ui::custom_area` + `Frame::pixels_scaled` 直接绘制内存 RGBA 帧，
//!   无 PNG/base64 往返，拖选坐标同步取自 `ui.pointer()` + `resp.rect()`。

use cpui::{Appearance, Color, Frame as PaintFrame, Key, Options, Rect, Sizing, Theme, Ui, Window};
use rumi_capture::{Capturer, Frame, WindowInfo};

use crate::bus::{AppMsg, UiBus};
use crate::i18n;
use crate::ocr_flow;

pub const TAG_PICKER: u32 = 2;

/// 冻结帧全屏选择窗口标识
pub fn picker_window() -> Window {
    Window::named("picker")
}

/// 冻结帧选择窗口选项（macOS 避免原生 `fullscreen(true)` 触发 Mission Control 全屏 Space）。
pub fn picker_window_options(
    appearance: Appearance,
    themes: (Theme, Theme),
    macos_area: Option<Rect>,
) -> Options {
    picker_window_options_for(appearance, themes, cfg!(target_os = "macos"), macos_area)
}

fn picker_window_options_for(
    appearance: Appearance,
    themes: (Theme, Theme),
    is_macos: bool,
    macos_area: Option<Rect>,
) -> Options {
    let base = Options::new("Rumi OCR Picker")
        .app_id(crate::tray::APP_ID)
        .decorations(false)
        .appearance(appearance)
        .themes(themes.0, themes.1)
        .icon(crate::icon::window_bitmap());
    if is_macos {
        let overlay = base.always_on_top(true).resizable(false);
        if let Some(r) = macos_area.filter(|r| r.w >= 320.0 && r.h >= 240.0) {
            overlay.position(r.x, r.y).size(r.w, r.h)
        } else {
            overlay.size(1280.0, 800.0).centered()
        }
    } else {
        base.fullscreen(true)
    }
}

/// 将自然尺寸 `(nat_w, nat_h)` 等比缩放居中放入 `container`（防截图拉伸失真）。
pub fn fit_rect(container: Rect, nat_w: u32, nat_h: u32) -> Rect {
    if nat_w == 0 || nat_h == 0 || container.w < 1.0 || container.h < 1.0 {
        return Rect::new(container.x, container.y, 0.0, 0.0);
    }
    let sx = container.w / nat_w as f32;
    let sy = container.h / nat_h as f32;
    let s = sx.min(sy);
    let w = nat_w as f32 * s;
    let h = nat_h as f32 * s;
    Rect::new(
        container.x + (container.w - w) * 0.5,
        container.y + (container.h - h) * 0.5,
        w,
        h,
    )
}

/// 绘制矩形边框（4 条 `frame.rect`，避免跨版本依赖 `StrokeStyle` 细节）。
pub fn draw_rect_border(frame: &mut PaintFrame<'_>, r: Rect, thickness: f32, color: Color) {
    let t = thickness.max(1.0);
    frame.rect(Rect::new(r.x, r.y, r.w, t), color);
    frame.rect(Rect::new(r.x, (r.bottom() - t).max(r.y), r.w, t), color);
    frame.rect(Rect::new(r.x, r.y, t, r.h), color);
    frame.rect(Rect::new((r.right() - t).max(r.x), r.y, t, r.h), color);
}

/// 选择器单帧交互结果
pub enum PickerAction {
    None,
    Cancel,
    Commit(Frame),
}

/// 冻结帧选择器状态
#[derive(Default)]
pub struct PickerState {
    pub frame: Option<Frame>,
    pub frame_gen: u64,
    pub scaled_cache: Option<(u64, u32, u32, Vec<u8>)>,
    pub drag_start: Option<(f32, f32)>,
    pub drag_cur: (f32, f32),
    pub canvas_rev: u64,
    pub last_img_rect: Rect,
}

impl PickerState {
    pub fn reset(&mut self, frame: Option<Frame>) {
        self.frame = frame;
        self.frame_gen = self.frame_gen.wrapping_add(1);
        self.scaled_cache = None;
        self.drag_start = None;
        self.drag_cur = (0.0, 0.0);
        self.last_img_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.bump();
    }

    pub fn bump(&mut self) {
        self.canvas_rev = self.canvas_rev.wrapping_add(1);
    }

    fn size_label(&self) -> String {
        let Some(f) = &self.frame else {
            return String::new();
        };
        let Some(start) = self.drag_start else {
            return String::new();
        };
        let r = self.last_img_rect;
        if r.w < 1.0 || r.h < 1.0 {
            return String::new();
        }
        let rw = (self.drag_cur.0 - start.0).abs();
        let rh = (self.drag_cur.1 - start.1).abs();
        format!(
            "{} × {}",
            (rw * f.width as f32 / r.w).round() as u32,
            (rh * f.height as f32 / r.h).round() as u32
        )
    }
}

/// 绘制全屏冻结帧选择器 UI（在 `picker_window()` 中调用）。
pub fn draw_picker_ui(ui: &mut Ui<'_>, state: &mut PickerState) -> PickerAction {
    if ui.key_pressed(Key::Escape) {
        return PickerAction::Cancel;
    }

    let mut cancel_clicked = false;
    let size_label = state.size_label();
    let mut action = PickerAction::None;

    ui.column().fill().children(|ui| {
        ui.row().w_fill().p(10).gap(12).bg_surface().children(|ui| {
            ui.text(i18n::tt(i18n::k::PICKER_HINT)).font_semibold();
            if !size_label.is_empty() {
                ui.text(&size_label).muted();
            }
            ui.spacer();
            if ui.button(i18n::tt(i18n::k::PICKER_CANCEL)).small().clicked() {
                cancel_clicked = true;
            }
        });

        let resp = ui
            .custom_area(TAG_PICKER, Sizing::FILL, Sizing::FILL)
            .revision(state.canvas_rev)
            .track_pointer()
            .opaque()
            .response();

        let area_rect = resp.rect();
        if let Some((nat_w, nat_h)) = state.frame.as_ref().map(|f| (f.width, f.height)) {
            let img_rect = fit_rect(area_rect, nat_w, nat_h);
            if img_rect.w >= 1.0 && img_rect.h >= 1.0 {
                state.last_img_rect = img_rect;
                let local_ptr = ui.pointer().map(|(px, py)| {
                    (
                        (px - img_rect.x).clamp(0.0, img_rect.w),
                        (py - img_rect.y).clamp(0.0, img_rect.h),
                    )
                });
                if resp.pressed() {
                    if let Some(p) = local_ptr {
                        if state.drag_start.is_none() {
                            state.drag_start = Some(p);
                            state.drag_cur = p;
                            state.bump();
                        } else if (state.drag_cur.0 - p.0).abs() > 0.5
                            || (state.drag_cur.1 - p.1).abs() > 0.5
                        {
                            state.drag_cur = p;
                            state.bump();
                        }
                    }
                }
                if resp.released() {
                    if let Some(start) = state.drag_start.take() {
                        let end = local_ptr.unwrap_or(state.drag_cur);
                        state.drag_cur = end;
                        let rect = (start.0 as f64, start.1 as f64, end.0 as f64, end.1 as f64);
                        let disp = (img_rect.w as f64, img_rect.h as f64);
                        action = match state
                            .frame
                            .as_ref()
                            .and_then(|f| ocr_flow::crop_frame_region(f, disp, rect))
                        {
                            Some(cropped) => PickerAction::Commit(cropped),
                            None => PickerAction::Cancel,
                        };
                        state.bump();
                    }
                }
            }
        }
    });

    if cancel_clicked {
        PickerAction::Cancel
    } else {
        action
    }
}

/// 在 `App::paint` 中绘制冻结帧与实时拖选框（2× 目标尺寸缓存，拖选 4K 帧免逐帧重采样）。
pub fn paint_picker(state: &mut PickerState, frame: &mut PaintFrame<'_>, rect: Rect) {
    frame.within(rect, |frame| {
        frame.rect(rect, Color::hex(0x0f1322));
        let Some(img) = &state.frame else {
            return;
        };
        let img_rect = fit_rect(rect, img.width, img.height);
        if img_rect.w < 1.0 || img_rect.h < 1.0 {
            return;
        }
        let dst_w = (img_rect.w * 2.0).round().max(1.0) as u32;
        let dst_h = (img_rect.h * 2.0).round().max(1.0) as u32;
        if img.width > dst_w || img.height > dst_h {
            let valid = state
                .scaled_cache
                .as_ref()
                .is_some_and(|(g, cw, ch, _)| *g == state.frame_gen && *cw == dst_w && *ch == dst_h);
            if !valid {
                if let Some(view) =
                    image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(img.width, img.height, &img.rgba)
                {
                    let resized = image::imageops::resize(
                        &view,
                        dst_w,
                        dst_h,
                        image::imageops::FilterType::Triangle,
                    );
                    state.scaled_cache = Some((state.frame_gen, dst_w, dst_h, resized.into_raw()));
                }
            }
            if let Some((_, cw, ch, buf)) = &state.scaled_cache {
                frame.pixels_scaled(img_rect, *cw, *ch, buf, img_rect);
            } else {
                frame.pixels_scaled(img_rect, img.width, img.height, &img.rgba, img_rect);
            }
        } else {
            frame.pixels_scaled(img_rect, img.width, img.height, &img.rgba, img_rect);
        }

        if let Some(start) = state.drag_start {
            let sx = img_rect.x + start.0.min(state.drag_cur.0);
            let sy = img_rect.y + start.1.min(state.drag_cur.1);
            let sw = (state.drag_cur.0 - start.0).abs();
            let sh = (state.drag_cur.1 - start.1).abs();
            let sel = Rect::new(sx, sy, sw, sh);

            // 四周半透明遮罩突出选区
            let shade = Color::hex(0x000000).alpha(0.35);
            if sel.y > img_rect.y {
                frame.rect(
                    Rect::new(img_rect.x, img_rect.y, img_rect.w, sel.y - img_rect.y),
                    shade,
                );
            }
            if img_rect.bottom() > sel.bottom() {
                frame.rect(
                    Rect::new(
                        img_rect.x,
                        sel.bottom(),
                        img_rect.w,
                        img_rect.bottom() - sel.bottom(),
                    ),
                    shade,
                );
            }
            if sel.x > img_rect.x && sel.h > 0.0 {
                frame.rect(Rect::new(img_rect.x, sel.y, sel.x - img_rect.x, sel.h), shade);
            }
            if img_rect.right() > sel.right() && sel.h > 0.0 {
                frame.rect(
                    Rect::new(sel.right(), sel.y, img_rect.right() - sel.right(), sel.h),
                    shade,
                );
            }

            if sel.w > 0.5 && sel.h > 0.5 {
                frame.rect(sel, Color::hex(0x3f5be0).alpha(0.14));
                draw_rect_border(frame, sel, 2.0, Color::hex(0x5b7bfa));
            }
        }
    });
}

// ── xcap 窗口列表选择对话框 ──────────────────────────────────────────────────

#[derive(Default)]
pub struct WindowPickerState {
    pub open: bool,
    pub need_open_dialog: bool,
    pub loading: bool,
    pub windows: Vec<WindowInfo>,
}

/// 枚举窗口列表（xcap 平台；Wayland 后端正常情况下按钮已被 caps 隐藏）。
pub fn spawn_list_windows(bus: UiBus) {
    bus.spawn(|bus| {
        let res = futures::executor::block_on(async {
            let c = Capturer::shared().await?;
            c.list_windows().await
        })
        .map_err(|e| e.to_string());
        bus.send(AppMsg::WindowsListed(res));
    });
}

/// 抓取指定窗口帧并走统一 OCR 识别管线。
pub fn spawn_capture_window(bus: UiBus, w: WindowInfo) {
    let id = w.id;
    let label = i18n::fill(i18n::tt(i18n::k::WIN_LABEL_TPL), &w.title);
    bus.spawn(move |bus| {
        let res = futures::executor::block_on(async {
            let c = Capturer::shared().await?;
            c.window_by_id(id).await
        });
        match res {
            Ok(frame) => bus.send(AppMsg::FrameCaptured { frame, label }),
            Err(e) => bus.send(AppMsg::CaptureFailed(i18n::filln(
                i18n::tt(i18n::k::STA_CAP_FAIL),
                &[&label, &e],
            ))),
        }
    });
}

/// 绘制窗口列表选择对话框（使用 `ui.dialog("win-picker")`）。
pub fn draw_window_picker_dialog(
    ui: &mut Ui<'_>,
    state: &mut WindowPickerState,
    bus: &UiBus,
    busy: &mut bool,
    status: &mut String,
) {
    if !state.open {
        return;
    }
    if state.need_open_dialog {
        state.need_open_dialog = false;
        ui.open_dialog("win-picker");
    }
    let mut picked: Option<WindowInfo> = None;
    let mut close_now = false;

    ui.dialog("win-picker")
        .title(i18n::tt(i18n::k::WINPICK_TITLE))
        .children(|ui| {
            if state.loading {
                ui.text(i18n::tt(i18n::k::STA_PROBING)).muted();
            } else if state.windows.is_empty() {
                ui.text(i18n::tt(i18n::k::WINPICK_EMPTY)).muted();
            } else {
                ui.scroll().h(320).w(460).children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for w in &state.windows {
                            ui.key(w.id, |ui| {
                                if ui
                                    .button(format!("{}  (id {})", w.title, w.id))
                                    .w_fill()
                                    .ghost()
                                    .clicked()
                                {
                                    picked = Some(w.clone());
                                }
                            });
                        }
                    });
                });
            }
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button(i18n::tt(i18n::k::PICKER_CANCEL)).small().clicked() {
                    close_now = true;
                }
            });
        });

    if ui.dialog_dismissed("win-picker") {
        state.open = false;
        state.loading = false;
    }
    if close_now {
        state.open = false;
        state.loading = false;
        ui.close_dialog("win-picker");
    }
    if let Some(w) = picked {
        state.open = false;
        state.loading = false;
        ui.close_dialog("win-picker");
        if !*busy {
            *busy = true;
            let label = i18n::fill(i18n::tt(i18n::k::WIN_LABEL_TPL), &w.title);
            *status = i18n::fill(i18n::tt(i18n::k::STA_CAPTURING), &label);
            spawn_capture_window(bus.clone(), w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_picker_avoids_native_fullscreen_space() {
        let themes = (Theme::light(), Theme::dark());
        let opts = picker_window_options_for(
            Appearance::Dark,
            themes.clone(),
            true,
            Some(Rect::new(0.0, 25.0, 1512.0, 910.0)),
        );
        assert!(!opts.fullscreen);
        assert!(opts.always_on_top);
        assert!(!opts.decorations);
        assert!(!opts.resizable);
        assert_eq!(opts.position, Some((0.0, 25.0)));
        assert_eq!(opts.size, (1512.0, 910.0));

        for fallback in [None, Some(Rect::new(0.0, 0.0, 10.0, 10.0))] {
            let opts = picker_window_options_for(Appearance::Light, themes.clone(), true, fallback);
            assert!(!opts.fullscreen);
            assert!(opts.centered);
            assert_eq!(opts.position, None);
            assert_eq!(opts.size, (1280.0, 800.0));
        }
    }

    #[test]
    fn non_macos_picker_uses_fullscreen() {
        let opts = picker_window_options_for(
            Appearance::Dark,
            (Theme::light(), Theme::dark()),
            false,
            Some(Rect::new(0.0, 0.0, 1920.0, 1080.0)),
        );
        assert!(opts.fullscreen);
        assert!(!opts.decorations);
        assert!(!opts.always_on_top);
    }
}
