//! app —— `RumiApp` 主状态机、壳层布局、生命周期与关窗释放内存闭环。
//!
//! 均衡模式关窗释内存策略：
//! - `×`、`⌘W`/`Alt+F4`、`Esc` 全部统一走 `ui.request_close()` → `App::close_requested`；
//! - `close_requested` 返回 `true` 销毁 `View`/`Renderer`/`FontSystem`/`Context`，
//!   清理业务 UI/图像派生缓存，并置位 `trim_heap_pending` / `release_models_pending`；
//! - 延迟到 `Runner::remove` 之后的 `App::update` 主循环执行 `platform::trim_heap()`，
//!   并在后台线程卸载离线翻译 CTranslate2 模型与公式/版面模型（`unload_all` / `unload_structured`），
//!   同时**保留基础文字 `PP-OCRv6` 热驻留**以保障全局热键截图即时响应。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use cpui::{App, AppControl, Color, IconName, Key, Options, Rect, Shortcut, Ui, Window};
use cpui_desktop::{Event as ShortcutEvent, SingleInstance, Tray, TrayEvent};
use cpui_notify::{Notification, Notifications};
use rumi_capture::{Caps, Frame};

use crate::bus::{AppMsg, UiBus};
use crate::hotkey::{HotkeyManager, StatusTone};
use crate::ocr_flow::{EngineState, HistoryItem, Kind, OcrOpts, ProcKind, UiLine};
use crate::views::modals::ScreenPermWaitState;
use crate::views::settings_tab::SettingsForm;
use crate::{
    batch, i18n, icon, logger, ocr_flow, picker, platform, plugins_ui, settings, theme,
    translate_ui, tray, views,
};

pub(crate) const TAB_MAIN: usize = 0;
pub(crate) const TAB_PLUGINS: usize = 1;
pub(crate) const TAB_SETTINGS: usize = 2;
pub(crate) const TAB_BATCH: usize = 3;
pub(crate) const TAB_TRANSLATE: usize = 4;

pub(crate) const TAG_PREVIEW: u32 = 1;

const DEFAULT_WIN: (f32, f32) = (1000.0, 760.0);
const MIN_WIN: (f32, f32) = (720.0, 520.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Success,
    Warning,
    Danger,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingCapture {
    Kind(Kind),
    WindowList,
}

/// 读取逻辑窗口尺寸并写入 `settings.window`（Wayland 无可靠位置，沿用旧 x/y）。
fn save_window_state(size: (f32, f32)) {
    let (lw, lh) = (size.0.round() as u32, size.1.round() as u32);
    if lw < 300 || lh < 200 {
        return;
    }
    let prev = settings::get().window;
    let st = settings::WindowState {
        x: prev.map(|p| p.x).unwrap_or(0),
        y: prev.map(|p| p.y).unwrap_or(0),
        w: lw,
        h: lh,
    };
    let _ = settings::update(|s| {
        s.window = Some(st);
        Ok(())
    });
    logger::info("window", format!("[window] 几何已保存(逻辑) {st:?}"));
}

fn format_caps(c: Caps) -> String {
    format!(
        "fullscreen={} region_native={} active_window={} picker={} win_list={}",
        c.fullscreen, c.region_native, c.active_window, c.builtin_picker_needs, c.window_list
    )
}

/// 应用主状态（跨窗口关闭/重开常驻内存，即时模式自然保留全部业务状态）。
pub(crate) struct RumiApp {
    // ── 全局生命周期与平台集成 ──
    pub(crate) tx: mpsc::Sender<AppMsg>,
    pub(crate) rx: mpsc::Receiver<AppMsg>,
    pub(crate) bus: Option<UiBus>,
    pub(crate) instance: Option<SingleInstance>,
    pub(crate) tray: Option<Tray>,
    pub(crate) tray_tried: bool,
    pub(crate) hotkeys: Option<HotkeyManager>,
    pub(crate) notifications: Option<Notifications>,
    pub(crate) notify_tried: bool,
    pub(crate) startup_dispatched: bool,
    pub(crate) should_quit: bool,
    pub(crate) background_hold: bool,
    pub(crate) hidden_to_tray: bool,
    pub(crate) esc_hiding_to_tray: bool,
    pub(crate) esc_consumed: bool,
    pub(crate) trim_heap_pending: bool,
    pub(crate) release_models_pending: bool,
    pub(crate) in_tray_resident: bool,
    pub(crate) tray_release_gen: Arc<AtomicU64>,
    pub(crate) popup_on_recognize: bool,
    pub(crate) last_idle_sweep: Instant,
    pub(crate) reopen_main: bool,
    pub(crate) reopen_main_token: Option<String>,
    pub(crate) reopen_from_macos_event: bool,
    pub(crate) pending_macos_activate: bool,
    pub(crate) pending_macos_activate_allow_open: bool,
    pub(crate) picker_capturing: bool,
    pub(crate) picker_window_open: bool,
    pub(crate) native_capture_hidden: bool,
    pub(crate) last_normal_size: (f32, f32),
    pub(crate) last_monitor_bounds: Option<Rect>,
    pub(crate) last_picker_area: Option<Rect>,
    pub(crate) hotkey_capture_pending: bool,
    pub(crate) reopen_main_after_close: bool,
    pub(crate) applied_title_lang: String,

    // ── 外观与导航 ──
    pub(crate) tab: usize,
    pub(crate) theme: String,
    pub(crate) lang: String,
    pub(crate) close_to_tray: bool,
    pub(crate) session: String,

    // ── 后端 / 引擎 / 热键状态 ──
    pub(crate) backend: String,
    pub(crate) caps: Option<Caps>,
    pub(crate) caps_text: String,
    pub(crate) engine_st: EngineState,
    pub(crate) engine_text: String,
    pub(crate) hotkey_hint: String,
    pub(crate) hotkey_paused: bool,
    pub(crate) busy: bool,

    // ── 识别页状态 ──
    pub(crate) status: String,
    pub(crate) shot_frame: Option<Frame>,
    pub(crate) shot_frame_gen: u64,
    /// `(frame_gen, history_at, disk_png_path)`：关窗释内存时卸载未压缩 `shot_frame`，重开按路径回载。
    pub(crate) shot_frame_disk_path: Option<(u64, u64, PathBuf)>,
    pub(crate) reload_shot_frame_on_open: bool,
    pub(crate) preview_scaled: Option<(u64, u32, u32, Vec<u8>)>,
    pub(crate) preview_fallback: Option<cpui::Bitmap>,
    pub(crate) preview_rev: u64,
    pub(crate) last_img_rect: Rect,
    pub(crate) drag_start: Option<(f32, f32)>,
    pub(crate) drag_cur: (f32, f32),
    pub(crate) edit_regions: bool,
    pub(crate) ignore_regions: Vec<[f32; 4]>,
    pub(crate) show_all_boxes: bool,
    pub(crate) layout_sel: String,
    pub(crate) formula_sel: bool,
    pub(crate) raw: Option<(Vec<rumi_ocr::OcrLine>, ProcKind)>,
    pub(crate) lines: Vec<UiLine>,
    pub(crate) texts: Vec<String>,
    pub(crate) result_filter: String,
    pub(crate) locate: Option<(usize, [f32; 4])>,
    pub(crate) history: Vec<HistoryItem>,
    pub(crate) hist_missing: BTreeSet<u64>,
    pub(crate) hist_expanded: bool,
    pub(crate) hist_filter: String,
    pub(crate) copied_tag: String,

    // ── 子视图 / 弹窗状态 ──
    pub(crate) picker_state: picker::PickerState,
    pub(crate) win_picker: picker::WindowPickerState,
    pub(crate) perm_wait: ScreenPermWaitState,
    pub(crate) shortcuts_help_open: bool,
    pub(crate) need_open_shortcuts_dialog: bool,
    pub(crate) pending_toasts: Vec<(String, ToastKind)>,
    pub(crate) batch: batch::BatchState,
    pub(crate) translate: translate_ui::TranslateState,
    pub(crate) plugins: plugins_ui::PluginsState,
    pub(crate) form: SettingsForm,
    pub(crate) page_status: String,
    pub(crate) settings_status: String,
}

impl RumiApp {
    pub(crate) fn new(instance: Option<SingleInstance>) -> Self {
        let s = settings::get();
        let (tx, rx) = mpsc::channel();
        let initial_tab = std::env::var("RUMI_START_TAB")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v <= TAB_TRANSLATE)
            .unwrap_or(TAB_MAIN);

        let initial_size = s
            .window
            .filter(|w| (400..=2560).contains(&w.w) && (300..=1600).contains(&w.h))
            .map(|w| (w.w as f32, w.h as f32))
            .unwrap_or(DEFAULT_WIN);

        Self {
            tx,
            rx,
            bus: None,
            instance,
            tray: None,
            tray_tried: false,
            hotkeys: None,
            notifications: None,
            notify_tried: false,
            startup_dispatched: false,
            should_quit: false,
            background_hold: false,
            hidden_to_tray: false,
            esc_hiding_to_tray: false,
            esc_consumed: false,
            trim_heap_pending: false,
            release_models_pending: false,
            in_tray_resident: false,
            tray_release_gen: Arc::new(AtomicU64::new(0)),
            popup_on_recognize: false,
            last_idle_sweep: Instant::now(),
            reopen_main: false,
            reopen_main_token: None,
            reopen_from_macos_event: false,
            pending_macos_activate: false,
            pending_macos_activate_allow_open: false,
            picker_capturing: false,
            picker_window_open: false,
            native_capture_hidden: false,
            last_normal_size: initial_size,
            last_monitor_bounds: None,
            last_picker_area: None,
            hotkey_capture_pending: false,
            reopen_main_after_close: false,
            applied_title_lang: s.lang.clone(),

            tab: initial_tab,
            theme: s.theme.clone(),
            lang: s.lang.clone(),
            close_to_tray: s.close_to_tray,
            session: std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),

            backend: i18n::tt(i18n::k::STA_PROBING).to_string(),
            caps: None,
            caps_text: "…".to_string(),
            engine_st: EngineState::Init,
            engine_text: s.engine.clone(),
            hotkey_hint: s.hotkey.clone(),
            hotkey_paused: s.hotkey_paused,
            busy: false,

            status: i18n::tt(i18n::k::STATUS_READY).to_string(),
            shot_frame: None,
            shot_frame_gen: 0,
            shot_frame_disk_path: None,
            reload_shot_frame_on_open: false,
            preview_scaled: None,
            preview_fallback: None,
            preview_rev: 1,
            last_img_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            drag_start: None,
            drag_cur: (0.0, 0.0),
            edit_regions: false,
            ignore_regions: s.ignore_regions.clone(),
            show_all_boxes: true,
            layout_sel: s.layout.clone(),
            formula_sel: s.formula_mode,
            raw: None,
            lines: Vec::new(),
            texts: Vec::new(),
            result_filter: String::new(),
            locate: None,
            history: Vec::new(),
            hist_missing: BTreeSet::new(),
            hist_expanded: true,
            hist_filter: String::new(),
            copied_tag: String::new(),

            picker_state: picker::PickerState::default(),
            win_picker: picker::WindowPickerState::default(),
            perm_wait: ScreenPermWaitState::default(),
            shortcuts_help_open: false,
            need_open_shortcuts_dialog: false,
            pending_toasts: Vec::new(),
            batch: batch::BatchState::default(),
            translate: translate_ui::TranslateState::from_settings(&s.translate),
            plugins: plugins_ui::PluginsState::new(),
            form: SettingsForm::from_settings(),
            page_status: i18n::ts(&s.lang, i18n::k::PLUGINS_HINT_INIT).to_string(),
            settings_status: String::new(),
        }
    }

    pub(crate) fn push_toast(&mut self, msg: impl Into<String>, kind: ToastKind) {
        self.pending_toasts.push((msg.into(), kind));
    }

    pub(crate) fn clear_current_result(&mut self) {
        self.shot_frame = None;
        self.shot_frame_gen = self.shot_frame_gen.wrapping_add(1);
        self.shot_frame_disk_path = None;
        self.reload_shot_frame_on_open = false;
        self.preview_scaled = None;
        self.preview_fallback = None;
        self.drag_start = None;
        self.edit_regions = false;
        self.raw = None;
        self.lines.clear();
        self.texts.clear();
        self.result_filter.clear();
        self.locate = None;
        self.copied_tag.clear();
        self.status = i18n::ts(&self.lang, i18n::k::STATUS_READY).to_string();
        self.bump_preview();
        let msg = i18n::ts(&self.lang, i18n::k::TOAST_CLEARED).to_string();
        self.push_toast(msg, ToastKind::Info);
    }

    /// 关窗进入托盘驻留时释放全部纯 UI 与图像派生缓存（保留识别文本/设置/历史索引）。
    pub(crate) fn clear_ui_caches_for_tray(&mut self) {
        self.preview_scaled = None;
        self.preview_fallback = None;
        self.batch.release_heavy_caches_for_tray();
        self.translate.clear_ui_caches();
        self.form.log_text.clear();
        self.form.log_show = false;
        self.win_picker.windows.clear();
        self.picker_state.reset(None);
        self.pending_toasts.clear();
        self.drag_start = None;
        if !self.busy
            && let Some((frame_gen, _, ref path)) = self.shot_frame_disk_path
            && frame_gen == self.shot_frame_gen
            && path.is_file()
        {
            self.shot_frame = None;
            self.reload_shot_frame_on_open = true;
            self.bump_preview();
        }
    }

    fn maybe_reload_shot_frame(&mut self) {
        if !self.reload_shot_frame_on_open {
            return;
        }
        self.reload_shot_frame_on_open = false;
        if self.shot_frame.is_some() {
            return;
        }
        if let Some((frame_gen, at, path)) = self.shot_frame_disk_path.clone()
            && frame_gen == self.shot_frame_gen
            && let Some(bus) = self.bus.clone()
        {
            ocr_flow::spawn_load_history_full(bus, at, path, true);
        }
    }

    pub(crate) fn main_window_options(&self) -> Options {
        let (w, h) = self.last_normal_size;
        Options::new(platform::app_display_name_for(&self.lang))
            .app_id(tray::APP_ID)
            .size(w, h)
            .min_size(MIN_WIN.0, MIN_WIN.1)
            .appearance(theme::appearance_from_theme(&self.theme))
            .themes(theme::rumi_light_theme(), theme::rumi_dark_theme())
            .icon(icon::window_bitmap())
    }

    pub(crate) fn bump_preview(&mut self) {
        self.preview_rev = self.preview_rev.wrapping_add(1);
    }

    pub(crate) fn refresh_tray(&self) {
        if let Some(t) = &self.tray {
            tray::refresh(t, &self.hotkey_hint, self.hotkey_paused);
        }
    }

    pub(crate) fn request_open_main(&mut self, token: Option<String>) {
        self.reopen_main = true;
        if token.is_some() {
            self.reopen_main_token = token;
        }
    }

    /// 截图完成后切回识别页并主动弹出主窗（Wayland 下若主窗已开，经 close→reopen 置顶）。
    fn request_popup_main(&mut self, app: &AppControl<'_>) {
        self.tab = TAB_MAIN;
        if !app.windows().contains(&Window::MAIN) {
            self.request_open_main(None);
        } else if self.hotkey_capture_pending {
            self.reopen_main_after_close = true;
        } else {
            self.request_open_main(None);
        }
    }

    pub(crate) fn set_preview_frame(&mut self, frame: Option<Frame>) {
        self.shot_frame = frame;
        self.shot_frame_gen = self.shot_frame_gen.wrapping_add(1);
        self.shot_frame_disk_path = None;
        self.reload_shot_frame_on_open = false;
        self.preview_scaled = None;
        self.preview_fallback = None;
        self.bump_preview();
    }

    pub(crate) fn dispatch_capture_now(&mut self, kind: Kind) {
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.busy = true;
        self.status = i18n::fill(i18n::tt(i18n::k::STA_CAPTURING), kind.label());
        ocr_flow::spawn_capture(bus, kind);
    }

    fn dispatch_window_list_now(&mut self) {
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.tab = TAB_MAIN;
        self.win_picker.open = true;
        self.win_picker.need_open_dialog = true;
        self.win_picker.loading = true;
        self.win_picker.windows.clear();
        picker::spawn_list_windows(bus);
    }

    pub(crate) fn dispatch_pending_capture(&mut self, pending: PendingCapture) {
        match pending {
            PendingCapture::Kind(kind) => self.dispatch_capture_now(kind),
            PendingCapture::WindowList => self.dispatch_window_list_now(),
        }
    }

    pub(crate) fn start_window_list_capture(&mut self) {
        if self.busy
            || self.picker_capturing
            || self.picker_window_open
            || self.native_capture_hidden
            || self.perm_wait.open
        {
            return;
        }
        if !self.ensure_screen_permission_or_wait(PendingCapture::WindowList) {
            return;
        }
        self.dispatch_window_list_now();
    }

    pub(crate) fn start_capture(&mut self, kind: Kind) {
        if self.busy
            || self.picker_capturing
            || self.picker_window_open
            || self.native_capture_hidden
            || self.perm_wait.open
        {
            return;
        }
        if !self.ensure_screen_permission_or_wait(PendingCapture::Kind(kind)) {
            return;
        }
        self.dispatch_capture_now(kind);
    }

    pub(crate) fn start_paste_ocr(&mut self) {
        if self.busy {
            return;
        }
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.busy = true;
        self.status = i18n::tt(i18n::k::STA_CLIP_READING).to_string();
        ocr_flow::spawn_paste_ocr(bus);
    }

    pub(crate) fn start_recognize_frame(&mut self, frame: Frame, label: String) {
        let Some(bus) = self.bus.clone() else {
            self.busy = false;
            return;
        };
        self.busy = true;
        self.set_preview_frame(Some(frame.clone()));
        self.engine_st = EngineState::Busy;
        if settings::get().formula_mode && !ocr_flow::structured_warm() {
            self.status = i18n::tt(i18n::k::STA_FORMULA_INIT).to_string();
        }
        let opts = OcrOpts::from_settings();
        ocr_flow::spawn_recognize(bus, frame, label, opts);
    }

    /// 复用当前预览帧重新识别（仅克隆一次，避免双倍 4K RGBA 拷贝）。
    pub(crate) fn rerun_current_frame(&mut self) {
        let Some(frame) = self.shot_frame.clone() else {
            return;
        };
        let Some(bus) = self.bus.clone() else {
            self.busy = false;
            return;
        };
        let label = i18n::ts(&self.lang, i18n::k::BTN_RERUN_OCR).to_string();
        self.copied_tag.clear();
        self.busy = true;
        self.engine_st = EngineState::Busy;
        if settings::get().formula_mode && !ocr_flow::structured_warm() {
            self.status = i18n::tt(i18n::k::STA_FORMULA_INIT).to_string();
        }
        let opts = OcrOpts::from_settings();
        ocr_flow::spawn_recognize(bus, frame, label, opts);
    }

    pub(crate) fn copy_all_results(&mut self, join_sep: &str) {
        let joined = self.texts.join(join_sep);
        match platform::copy_text(&joined) {
            Ok(()) => {
                self.copied_tag = "all".into();
                let msg = i18n::ts(&self.lang, i18n::k::TOAST_COPIED).to_string();
                self.push_toast(msg, ToastKind::Success);
            }
            Err(e) => {
                self.status = format!("{}{e}", i18n::ts(&self.lang, i18n::k::ERR_MARK));
                self.push_toast(self.status.clone(), ToastKind::Danger);
            }
        }
    }

    pub(crate) fn send_results_to_translate(&mut self, join_sep: &str) {
        let joined = self.texts.join(join_sep);
        let bus_opt = self.bus.clone();
        self.translate
            .prefill_and_maybe_run(joined, true, bus_opt.as_ref());
        self.tab = TAB_TRANSLATE;
        if let Some(bus) = &self.bus {
            self.translate.request_refresh_if_needed(bus);
        }
    }

    pub(crate) fn results_join_sep(&self) -> &'static str {
        if self.layout_sel == ocr_flow::layout_key(rumi_ocr::postprocess::Layout::MultiCol) {
            "\n\n"
        } else {
            "\n"
        }
    }

    fn on_main_window_closed(&mut self) {
        save_window_state(self.last_normal_size);
        let stay_in_tray =
            (self.close_to_tray || self.esc_hiding_to_tray) && self.tray.is_some() && !self.should_quit;
        if stay_in_tray {
            if self.esc_hiding_to_tray {
                self.hidden_to_tray = true;
                self.esc_hiding_to_tray = false;
            }
            self.popup_on_recognize = false;
            self.clear_ui_caches_for_tray();
            // 延迟到 Runner::remove 销毁 View/Renderer/FontSystem 之后的 update() 再回收堆内存。
            self.trim_heap_pending = true;
            self.release_models_pending = true;
            logger::info(
                "memory",
                "[memory] 主窗已关闭进入托盘驻留，待渲染器销毁后释放内存与非热键模型".into(),
            );
        } else {
            self.esc_hiding_to_tray = false;
            self.hidden_to_tray = false;
            self.trim_heap_pending = false;
            self.release_models_pending = false;
            self.should_quit = true;
            logger::info("window", "[window] 关闭请求 → 退出程序".into());
        }
    }

    fn sync_tray_residence(
        &mut self,
        windows_empty: bool,
        in_capture_transition: bool,
        quit_now: bool,
    ) {
        if !windows_empty {
            if self.in_tray_resident {
                self.in_tray_resident = false;
                self.tray_release_gen.fetch_add(1, Ordering::SeqCst);
            }
            self.trim_heap_pending = false;
            self.release_models_pending = false;
            platform::set_dock_visible(true);
            return;
        }
        if quit_now || in_capture_transition {
            return;
        }
        self.in_tray_resident = true;
        platform::set_dock_visible(false);
        if self.trim_heap_pending {
            self.trim_heap_pending = false;
            platform::trim_heap();
        }
        if self.release_models_pending {
            let work_active = self.busy || self.translate.running || self.translate.doc_running;
            if !work_active {
                self.release_models_pending = false;
                if let Some(bus) = self.bus.clone() {
                    let expected_gen = self.tray_release_gen.load(Ordering::SeqCst);
                    let gen_arc = Arc::clone(&self.tray_release_gen);
                    bus.spawn(move |bus| {
                        if gen_arc.load(Ordering::SeqCst) != expected_gen {
                            return;
                        }
                        let translate_models = rumi_translate::engine::shared().unload_all();
                        let formula_unloaded = rumi_ocr::OcrEngine::global().unload_structured();
                        if formula_unloaded {
                            ocr_flow::clear_structured_warm();
                        }
                        plugins_ui::drop_worker();
                        platform::trim_heap();
                        bus.send(AppMsg::MemoryReleased {
                            translate_models,
                            formula_unloaded,
                        });
                    });
                }
            }
        }
    }

    fn rearm_tray_release_if_resident(&mut self, app: &AppControl<'_>) {
        if self.in_tray_resident && !app.windows().contains(&Window::MAIN) {
            self.trim_heap_pending = true;
            self.release_models_pending = true;
        }
    }

    /// 在 `App::ui` 顶部无条件消费全部页面的原生异步文件对话框结果。
    fn poll_all_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some(paths) = ui.file_dialog_result("main-open-image")
            && let Some(path) = paths.first().cloned()
        {
            if self.busy {
                let msg = i18n::ts(&self.lang, i18n::k::ERR_BUSY_WAIT).to_string();
                self.push_toast(msg, ToastKind::Warning);
            } else if let Some(bus) = self.bus.clone() {
                self.busy = true;
                ocr_flow::spawn_file_ocr(bus, path);
            }
        }
        if let Some(paths) = ui.file_dialog_result("main-export-txt")
            && let Some(path) = paths.first()
        {
            let joined = self.texts.join(self.results_join_sep());
            match std::fs::write(path, joined) {
                Ok(()) => {
                    let msg = i18n::fill(
                        i18n::ts(&self.lang, i18n::k::TOAST_EXPORTED),
                        path.display(),
                    );
                    self.status = format!("✅ {msg}");
                    self.push_toast(msg, ToastKind::Success);
                }
                Err(e) => {
                    let msg = format!("{}{e}", i18n::ts(&self.lang, i18n::k::ERR_MARK));
                    self.status = msg.clone();
                    self.push_toast(msg, ToastKind::Danger);
                }
            }
        }
        if let Some(paths) = ui.file_dialog_result("export-log")
            && let Some(path) = paths.first()
        {
            match logger::export_to(path) {
                Ok(()) => {
                    self.settings_status = i18n::fill(
                        i18n::ts(&self.lang, i18n::k::SET_LOG_EXPORTED),
                        path.display(),
                    );
                }
                Err(e) => {
                    let msg =
                        i18n::fill(i18n::ts(&self.lang, i18n::k::SET_LOG_EXPORT_FAIL), e);
                    self.settings_status = msg.clone();
                    self.push_toast(msg, ToastKind::Danger);
                }
            }
        }
        if let Some(bus) = self.bus.clone() {
            batch::handle_file_dialogs(ui, &mut self.batch, &bus);
            translate_ui::handle_file_dialogs(ui, &mut self.translate, &bus);
        }
    }

    fn draw_app_shell(&mut self, ui: &mut Ui<'_>, div_border: Color) {
        let drop_hint_key = match self.tab {
            TAB_MAIN => Some(i18n::k::DROP_HINT_MAIN),
            TAB_BATCH => Some(i18n::k::DROP_HINT_BATCH),
            TAB_TRANSLATE => Some(i18n::k::DROP_HINT_TRANSLATE),
            _ => None,
        };
        let hovering_files = ui.files_hovering() && drop_hint_key.is_some();
        let accent = ui.theme().accent;

        ui.row().fill().children(|ui| {
            self.draw_sidebar(ui);
            ui.column()
                .w(1)
                .h_fill()
                .bg(div_border)
                .children(|_| {});
            ui.column().fill().children(|ui| {
                if hovering_files
                    && let Some(key) = drop_hint_key {
                        let msg = i18n::ts(&self.lang, key);
                        ui.row()
                            .w_fill()
                            .px(16)
                            .py(8)
                            .gap(8)
                            .items_center()
                            .bg(accent.alpha(0.12))
                            .children(|ui| {
                                ui.icon(IconName::UploadLine).size(16).text_color(accent);
                                ui.text(msg).text_sm().font_semibold().text_color(accent);
                            });
                    }
                ui.scroll().fill().children(|ui| {
                    ui.column().w_fill().p(16).gap(12).children(|ui| match self.tab {
                        TAB_MAIN => views::main_tab::render(self, ui),
                        TAB_BATCH => {
                            if let Some(bus) = self.bus.clone() {
                                batch::draw_batch_page(
                                    ui,
                                    &mut self.batch,
                                    &mut self.busy,
                                    &bus,
                                    &self.lang,
                                );
                            }
                        }
                        TAB_TRANSLATE => {
                            if let Some(bus) = self.bus.clone() {
                                let goto = translate_ui::draw_translate_page(
                                    ui,
                                    &mut self.translate,
                                    &self.lang,
                                    &bus,
                                );
                                if goto {
                                    self.tab = TAB_SETTINGS;
                                }
                            }
                        }
                        TAB_PLUGINS => {
                            if let Some(bus) = self.bus.clone() {
                                plugins_ui::draw_plugins_page(
                                    ui,
                                    &mut self.plugins,
                                    &mut self.page_status,
                                    &mut self.engine_text,
                                    &bus,
                                    &self.lang,
                                );
                            }
                        }
                        TAB_SETTINGS => views::settings_tab::render(self, ui),
                        _ => views::main_tab::render(self, ui),
                    });
                });
                self.draw_footer(ui);
            });
        });
        views::modals::render_all(self, ui);
    }

    fn draw_sidebar(&mut self, ui: &mut Ui<'_>) {
        let lang = self.lang.clone();
        let t = |k: &'static str| i18n::ts(&lang, k);
        let prev_tab = self.tab;
        let is_light = self.theme == "light";
        let main_count = self.texts.len();
        let batch_count = self.batch.files.len();
        let tr_running = self.translate.running;
        let hk_paused = self.hotkey_paused;

        ui.column()
            .w(188)
            .h_fill()
            .p(10)
            .gap(4)
            .bg_muted()
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .px(6)
                    .py(8)
                    .gap(8)
                    .items_center()
                    .children(|ui| {
                        ui.image(&icon::tray_bitmap()).size(26, 26);
                        ui.text(platform::app_display_name_for(&lang))
                            .text_size(16)
                            .font_bold()
                            .truncate();
                    });
                ui.separator();

                let mut item_main = ui
                    .sidebar_item(&mut self.tab, TAB_MAIN, t(i18n::k::NAV_RECOGNIZE))
                    .icon(IconName::Camera);
                if main_count > 0 {
                    item_main = item_main.badge(main_count);
                }
                let _ = item_main.tooltip(platform::shortcut_label("1"));

                let mut item_batch = ui
                    .sidebar_item(&mut self.tab, TAB_BATCH, t(i18n::k::NAV_BATCH))
                    .icon(IconName::Layers);
                if batch_count > 0 {
                    item_batch = item_batch.badge(batch_count);
                }
                let _ = item_batch.tooltip(platform::shortcut_label("2"));

                let mut item_tr = ui
                    .sidebar_item(&mut self.tab, TAB_TRANSLATE, t(translate_ui::tr::NAV))
                    .icon(IconName::Globe);
                if tr_running {
                    item_tr = item_tr.badge("…");
                }
                let _ = item_tr.tooltip(platform::shortcut_label("3"));

                ui.sidebar_item(&mut self.tab, TAB_PLUGINS, t(i18n::k::NAV_PLUGINS))
                    .icon(IconName::Package)
                    .tooltip(platform::shortcut_label("4"));
                ui.sidebar_item(&mut self.tab, TAB_SETTINGS, t(i18n::k::NAV_SETTINGS))
                    .icon(IconName::Settings)
                    .tooltip(format!(
                        "{} / {}",
                        platform::shortcut_label("5"),
                        platform::shortcut_label(",")
                    ));

                ui.spacer();
                ui.separator();
                ui.row()
                    .w_fill()
                    .px(4)
                    .pt(4)
                    .gap(4)
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        let theme_icon = if is_light {
                            IconName::Moon
                        } else {
                            IconName::Sun
                        };
                        let theme_tip = if is_light {
                            t(i18n::k::SIDEBAR_THEME_DARK)
                        } else {
                            t(i18n::k::SIDEBAR_THEME_LIGHT)
                        };
                        if ui
                            .button(theme_tip)
                            .icon(theme_icon)
                            .icon_only()
                            .small()
                            .ghost()
                            .tooltip(theme_tip)
                            .clicked()
                        {
                            let next = if is_light { "dark" } else { "light" };
                            let _ = settings::update(|s| {
                                s.theme = next.to_string();
                                Ok(())
                            });
                            self.theme = next.to_string();
                            self.form.theme = next.to_string();
                            self.form.saved.theme = next.to_string();
                            ui.set_appearance(theme::appearance_from_theme(next));
                            let toast_msg = if next == "light" {
                                t(i18n::k::TOAST_THEME_LIGHT)
                            } else {
                                t(i18n::k::TOAST_THEME_DARK)
                            };
                            self.push_toast(toast_msg, ToastKind::Info);
                        }

                        let hk_tip = if hk_paused {
                            t(i18n::k::SIDEBAR_HOTKEY_RESUME)
                        } else {
                            t(i18n::k::SIDEBAR_HOTKEY_PAUSE)
                        };
                        let hk_btn = ui
                            .button(hk_tip)
                            .icon(if hk_paused {
                                IconName::Play
                            } else {
                                IconName::Pause
                            })
                            .icon_only()
                            .small()
                            .tooltip(hk_tip);
                        let hk_clicked = if hk_paused {
                            hk_btn.outline().clicked()
                        } else {
                            hk_btn.ghost().clicked()
                        };
                        if hk_clicked {
                            let new_paused = !hk_paused;
                            let _ = settings::update(|s| {
                                s.hotkey_paused = new_paused;
                                Ok(())
                            });
                            self.hotkey_paused = new_paused;
                            self.form.saved.hotkey_paused = new_paused;
                            self.refresh_tray();
                            let toast_msg = if new_paused {
                                (t(i18n::k::TOAST_HOTKEY_PAUSED), ToastKind::Warning)
                            } else {
                                (t(i18n::k::TOAST_HOTKEY_RESUMED), ToastKind::Success)
                            };
                            self.push_toast(toast_msg.0, toast_msg.1);
                        }

                        let help_tip = format!(
                            "{} ({})",
                            t(i18n::k::SIDEBAR_SHORTCUTS),
                            platform::shortcut_label("/")
                        );
                        if ui
                            .button(t(i18n::k::SIDEBAR_SHORTCUTS))
                            .icon(IconName::Keyboard)
                            .icon_only()
                            .small()
                            .ghost()
                            .tooltip(help_tip)
                            .clicked()
                        {
                            self.shortcuts_help_open = true;
                            self.need_open_shortcuts_dialog = true;
                        }
                    });
            });
        if self.tab == TAB_TRANSLATE && prev_tab != TAB_TRANSLATE
            && let Some(bus) = &self.bus {
                self.translate.request_refresh_if_needed(bus);
            }
        if self.tab == TAB_PLUGINS && prev_tab != TAB_PLUGINS
            && let Some(bus) = &self.bus {
                self.plugins
                    .request_load_if_needed(bus, &mut self.page_status);
            }
    }

    fn draw_footer(&self, ui: &mut Ui<'_>) {
        ui.separator();
        ui.row()
            .w_fill()
            .px(14)
            .py(6)
            .gap(10)
            .items_center()
            .bg_muted()
            .children(|ui| {
                ui.text(i18n::filln(
                    i18n::ts(&self.lang, i18n::k::FOOTER_BACKEND),
                    &[&self.backend, &self.caps_text, &self.session],
                ))
                .text_sm()
                .muted()
                .mono()
                .truncate();
                if self.hotkey_paused {
                    ui.badge(i18n::ts(&self.lang, i18n::k::FOOTER_PAUSED))
                        .warning();
                }
                ui.spacer();
                if let Some(mgr) = &self.hotkeys {
                    let (tone, msg) = mgr.status_for(&self.lang);
                    let b = ui.badge(msg);
                    match tone {
                        StatusTone::Ok => {
                            let _ = b.success();
                        }
                        StatusTone::Warn => {
                            let _ = b.warning();
                        }
                        StatusTone::Bad => {
                            let _ = b.danger();
                        }
                    }
                }
            });
    }

    fn handle_app_msg(&mut self, msg: AppMsg, app: &mut AppControl<'_>) {
        match msg {
            AppMsg::CapturerProbed(res) => match res {
                Ok((id, caps)) => {
                    self.backend = id;
                    self.caps = Some(caps);
                    self.caps_text = format_caps(caps);
                }
                Err(e) => {
                    self.backend = i18n::tt(i18n::k::NO_BACKEND).to_string();
                    self.caps = None;
                    self.caps_text = e;
                }
            },
            AppMsg::NativeWarmed(res) => match res {
                Ok(()) => self.engine_st = EngineState::Ready,
                Err(e) => self.engine_st = EngineState::Error(e),
            },
            AppMsg::FormulaWarmed {
                expected_status,
                result,
            } => {
                if self.status == expected_status {
                    self.status = match result {
                        Ok(()) => i18n::tt(i18n::k::STA_FORMULA_WARMED).to_string(),
                        Err(e) => format!("{}{e}", i18n::tt(i18n::k::ERR_MARK)),
                    };
                }
                self.rearm_tray_release_if_resident(app);
            }
            AppMsg::ScreenPermissionGranted { seq } => {
                if self.perm_wait.open && self.perm_wait.seq == seq {
                    let pending = self.perm_wait.pending.take();
                    self.cancel_perm_wait();
                    logger::info("perm", "[perm] 已检测到屏幕录制权限，继续本次截图".into());
                    if let Some(p) = pending {
                        self.dispatch_pending_capture(p);
                    }
                }
            }
            AppMsg::ScreenPermissionTimedOut { seq } => {
                if self.perm_wait.open && self.perm_wait.seq == seq {
                    self.perm_wait.note = i18n::tt(i18n::k::PERM_WAIT_TIMEOUT).to_string();
                }
            }
            AppMsg::BeginBuiltinPicker => {
                if self.picker_capturing || self.picker_window_open {
                    return;
                }
                self.picker_capturing = true;
                self.status = i18n::tt(i18n::k::PICKER_GRABBING).to_string();
                app.close_window(Window::MAIN);
                if let Some(bus) = self.bus.clone() {
                    ocr_flow::spawn_grab_builtin_fullscreen(bus);
                }
            }
            AppMsg::BeginNativeCaptureHidden => {
                if !self.native_capture_hidden && app.windows().contains(&Window::MAIN) {
                    self.native_capture_hidden = true;
                    app.close_window(Window::MAIN);
                }
            }
            AppMsg::BuiltinPickerReady(res) => {
                self.picker_capturing = false;
                match res {
                    Ok(frame) => {
                        ocr_flow::picker_frame_store(frame.clone());
                        self.picker_state.reset(Some(frame));
                        self.picker_window_open = true;
                        self.status = i18n::tt(i18n::k::PICKER_HINT).to_string();
                        let opts = picker::picker_window_options(
                            theme::appearance_from_theme(&self.theme),
                            (theme::rumi_light_theme(), theme::rumi_dark_theme()),
                            self.last_picker_area,
                        );
                        platform::set_dock_visible(true);
                        app.open_window(picker::picker_window(), opts);
                    }
                    Err(e) => {
                        self.busy = false;
                        self.status = i18n::fill(i18n::tt(i18n::k::STA_CAP_FAIL), e);
                        logger::err("ocr", self.status.clone());
                        self.request_open_main(None);
                    }
                }
            }
            AppMsg::FrameCaptured { frame, label } => {
                let was_hidden = self.native_capture_hidden;
                self.native_capture_hidden = false;
                self.popup_on_recognize = true;
                self.tab = TAB_MAIN;
                self.status = i18n::filln(
                    i18n::tt(i18n::k::STA_CAP_OK),
                    &[&label, &frame.width, &frame.height],
                );
                self.start_recognize_frame(frame, label);
                if was_hidden || self.hotkey_capture_pending || !app.windows().contains(&Window::MAIN) {
                    self.request_popup_main(app);
                }
            }
            AppMsg::CaptureCancelled => {
                self.busy = false;
                self.hotkey_capture_pending = false;
                self.popup_on_recognize = false;
                self.status = i18n::tt(i18n::k::PICKER_CANCEL).to_string();
                if std::mem::take(&mut self.native_capture_hidden) {
                    self.request_open_main(None);
                }
            }
            AppMsg::CaptureFailed(msg) => {
                self.busy = false;
                self.hotkey_capture_pending = false;
                self.popup_on_recognize = false;
                self.status = msg;
                if std::mem::take(&mut self.native_capture_hidden) {
                    self.request_open_main(None);
                }
            }
            AppMsg::RecognizeDone {
                frame,
                label,
                raw,
                kind,
                lines,
                elapsed,
                history,
            } => {
                let should_popup = std::mem::take(&mut self.popup_on_recognize)
                    || std::mem::take(&mut self.hotkey_capture_pending)
                    || std::mem::take(&mut self.native_capture_hidden);
                self.busy = false;
                self.engine_st = EngineState::Ready;
                self.locate = None;
                self.copied_tag.clear();
                self.result_filter.clear();
                let count = lines.len();
                self.raw = Some((raw, kind));
                self.texts = lines.iter().map(|l| l.text.clone()).collect();
                self.lines = lines;
                self.set_preview_frame(Some(frame));
                if let Some(ref p) = history.png_path {
                    self.shot_frame_disk_path =
                        Some((self.shot_frame_gen, history.at, p.clone()));
                }

                self.history.insert(0, history);
                let mut dropped_paths = Vec::new();
                while self.history.len() > ocr_flow::HISTORY_CAP {
                    if let Some(old) = self.history.pop()
                        && let Some(p) = old.png_path {
                            dropped_paths.push(p);
                        }
                }
                ocr_flow::spawn_remove_history_files(dropped_paths);

                let secs = format!("{:.1}", elapsed.as_secs_f64());
                self.status = i18n::filln(
                    i18n::tt(i18n::k::STA_RECOGNIZE_DONE),
                    &[&label, &count, &secs],
                );

                if !app.windows().contains(&Window::MAIN) {
                    if should_popup {
                        self.request_open_main(None);
                    } else {
                        if self.shot_frame_disk_path.is_some() {
                            self.shot_frame = None;
                            self.reload_shot_frame_on_open = true;
                            self.bump_preview();
                        }
                        self.rearm_tray_release_if_resident(app);
                    }
                }

                if settings::get().translate.auto_ocr {
                    let joined = self.texts.join("\n");
                    if !joined.trim().is_empty() {
                        let bus_opt = self.bus.clone();
                        self.translate
                            .prefill_and_maybe_run(joined, true, bus_opt.as_ref());
                        self.tab = TAB_TRANSLATE;
                        if let Some(bus) = &self.bus {
                            self.translate.request_refresh_if_needed(bus);
                        }
                    }
                }

                if settings::get().notify
                    && let Some(n) = &self.notifications {
                        let body = i18n::fill(i18n::tt(i18n::k::NTF_DONE), count);
                        let _ = n.send(
                            "ocr-done",
                            Notification::new(platform::app_display_name_for(&self.lang)).body(body),
                        );
                    }
            }
            AppMsg::RecognizeFailed(e) => {
                let should_popup = std::mem::take(&mut self.popup_on_recognize)
                    || std::mem::take(&mut self.hotkey_capture_pending)
                    || std::mem::take(&mut self.native_capture_hidden);
                self.busy = false;
                self.engine_st = EngineState::Error(e.clone());
                self.status = i18n::fill(i18n::tt(i18n::k::STA_RECOGNIZE_FAIL), e);
                if !app.windows().contains(&Window::MAIN) {
                    if should_popup {
                        self.request_open_main(None);
                    } else {
                        self.rearm_tray_release_if_resident(app);
                    }
                }
            }
            AppMsg::HistoryFullLoaded { at, frame, silent } => match frame {
                Some(f) => {
                    let keep_disk = self
                        .shot_frame_disk_path
                        .clone()
                        .filter(|(_, hist_at, _)| *hist_at == at);
                    self.set_preview_frame(Some(f));
                    if let Some((_, hist_at, p)) = keep_disk {
                        self.shot_frame_disk_path = Some((self.shot_frame_gen, hist_at, p));
                    }
                    if !silent {
                        self.status = i18n::tt(i18n::k::HIST_FULL_RESTORED).to_string();
                    }
                }
                None => {
                    self.hist_missing.insert(at);
                    if !silent {
                        self.status = i18n::tt(i18n::k::HIST_MISSING).to_string();
                    }
                }
            },
            AppMsg::AreaCropDone(res) => match res {
                Ok(()) => {
                    self.copied_tag = "crop".into();
                    let msg = i18n::ts(&self.lang, i18n::k::SEL_COPIED).to_string();
                    self.push_toast(msg, ToastKind::Success);
                }
                Err(e) => self.status = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK)),
            },
            AppMsg::WindowsListed(res) => match res {
                Ok(list) => {
                    self.win_picker.windows = list;
                    self.win_picker.loading = false;
                }
                Err(e) => {
                    self.win_picker.open = false;
                    self.win_picker.loading = false;
                    self.status = i18n::fill(i18n::tt(i18n::k::WINPICK_LOAD_FAIL), e);
                }
            },
            AppMsg::BatchFolderCollected { files, truncated } => {
                batch::extend_unique_paths(&mut self.batch.files, files);
                self.batch.status = if truncated {
                    i18n::filln(
                        i18n::tt(i18n::k::BATCH_FOLDER_TRUNCATED),
                        &[&batch::FOLDER_SCAN_CAP],
                    )
                } else {
                    i18n::tt(i18n::k::BATCH_FOLDER_SELECTED).to_string()
                };
            }
            AppMsg::BatchProgress { done, total } => {
                self.batch.progress = Some((done, total));
            }
            AppMsg::BatchDone(outs) => {
                self.busy = false;
                self.batch.progress = None;
                self.batch.dual_pdf_evicted = false;
                let done = outs.iter().filter(|o| o.error.is_none()).count();
                self.batch.status = i18n::filln(
                    i18n::tt(i18n::k::BATCH_STATUS_DONE),
                    &[&done, &outs.len()],
                );
                self.batch.results = Some(outs);
                self.rearm_tray_release_if_resident(app);
            }
            AppMsg::BatchDualPdfDone(summary) => {
                self.batch.status = summary;
            }
            AppMsg::QrGenerated(res) => match res {
                Ok(png) => match cpui::Bitmap::from_png(&png) {
                    Ok(bmp) => {
                        self.batch.qr_png_bytes = Some(png);
                        self.batch.qr_bitmap = Some(bmp);
                        self.batch.status = i18n::tt(i18n::k::QR_GEN_OK).to_string();
                    }
                    Err(e) => {
                        self.batch.status = i18n::fill(i18n::tt(i18n::k::QR_GEN_FAIL), e);
                    }
                },
                Err(e) => {
                    self.batch.status = i18n::fill(i18n::tt(i18n::k::QR_GEN_FAIL), e);
                }
            },
            AppMsg::PluginInfoLoaded { name, result } => {
                self.plugins
                    .on_info_loaded(name, result, &mut self.page_status);
            }
            AppMsg::PluginSwitched { name, result } => match result {
                Ok(()) => {
                    self.engine_text = format!("plugin:{name}");
                    self.page_status = i18n::fill(i18n::tt(i18n::k::PLUGINS_SWITCHED), &name);
                }
                Err(e) => {
                    self.page_status = i18n::fill(i18n::tt(i18n::k::PLUGINS_SWITCH_FAIL), e);
                }
            },
            AppMsg::WorkerLangRespawned { lang, result } => match result {
                Ok(()) => {
                    self.settings_status = i18n::fill(i18n::tt(i18n::k::SET_WORKER_OK), lang);
                }
                Err(e) => {
                    self.settings_status = i18n::fill(i18n::tt(i18n::k::SET_WORKER_FAIL), e);
                }
            },
            AppMsg::TranslateDone {
                from,
                to,
                result,
                secs,
            } => {
                self.translate.on_translate_done(from, to, result, secs);
                self.rearm_tray_release_if_resident(app);
            }
            AppMsg::TranslateDocProgress {
                done,
                total,
                chapter,
            } => {
                self.translate.doc_prog = Some((done, total, chapter));
            }
            AppMsg::TranslateDocDone(outcome) => {
                self.translate.on_doc_done(outcome);
                self.rearm_tray_release_if_resident(app);
            }
            AppMsg::TranslateModelsRefreshed(list) => {
                self.translate.set_installed(list);
            }
            AppMsg::TranslateDownloadProgress {
                key,
                downloaded,
                total,
            } => {
                self.translate.prog = Some((key, downloaded, total));
            }
            AppMsg::TranslateDownloadDone { key, result } => {
                if let Some(bus) = self.bus.clone() {
                    self.translate.on_download_done(key, result, &bus);
                }
            }
            AppMsg::TranslateDeleteDone { key, result } => {
                if let Some(bus) = self.bus.clone() {
                    self.translate.on_delete_done(key, result, &bus);
                }
            }
            AppMsg::TranslateImportDone(result) => {
                if let Some(bus) = self.bus.clone() {
                    self.translate.on_import_done(result, &bus);
                }
            }
            AppMsg::TranslateCatalogFetched(result) => {
                self.translate.on_catalog_fetched(result);
            }
            AppMsg::AutostartUpdated { enabled, result } => match result {
                Ok(()) => {
                    let _ = settings::update(|s| {
                        s.launch_at_login = enabled;
                        Ok(())
                    });
                    self.form.saved.launch_at_login = enabled;
                    let msg = i18n::ts(&self.lang, i18n::k::SYS_AUTOSTART_OK).to_string();
                    self.settings_status = msg.clone();
                    self.push_toast(msg, ToastKind::Success);
                }
                Err(e) => {
                    self.form.launch_at_login = !enabled;
                    self.form.saved.launch_at_login = !enabled;
                    let _ = settings::update(|s| {
                        s.launch_at_login = !enabled;
                        Ok(())
                    });
                    let msg = format!("{}{e}", i18n::ts(&self.lang, i18n::k::ERR_MARK));
                    self.settings_status = msg.clone();
                    self.push_toast(msg, ToastKind::Danger);
                }
            },
            #[cfg(not(target_os = "macos"))]
            AppMsg::DesktopShortcutUpdated { enabled, result } => match result {
                Ok(()) => {
                    let _ = settings::update(|s| {
                        s.desktop_shortcut = enabled;
                        Ok(())
                    });
                    self.form.saved.desktop_shortcut = enabled;
                    let key = if enabled {
                        i18n::k::SYS_SHORTCUT_OK
                    } else {
                        i18n::k::SYS_SHORTCUT_REMOVED
                    };
                    let msg = i18n::ts(&self.lang, key).to_string();
                    self.settings_status = msg.clone();
                    self.push_toast(msg, ToastKind::Success);
                }
                Err(e) => {
                    self.form.desktop_shortcut = !enabled;
                    self.form.saved.desktop_shortcut = !enabled;
                    let _ = settings::update(|s| {
                        s.desktop_shortcut = !enabled;
                        Ok(())
                    });
                    let msg = format!("{}{e}", i18n::ts(&self.lang, i18n::k::ERR_MARK));
                    self.settings_status = msg.clone();
                    self.push_toast(msg, ToastKind::Danger);
                }
            },
            AppMsg::MemoryReleased {
                translate_models,
                formula_unloaded,
            } => {
                platform::trim_heap();
                logger::info(
                    "memory",
                    format!(
                        "[memory] 托盘驻留内存回收完成：translate_models={translate_models}, formula_unloaded={formula_unloaded}"
                    ),
                );
            }
            AppMsg::BackgroundPanicked(err) => {
                self.busy = false;
                self.picker_capturing = false;
                self.hotkey_capture_pending = false;
                self.popup_on_recognize = false;
                self.win_picker.loading = false;
                self.batch.progress = None;
                self.translate.running = false;
                self.translate.doc_running = false;
                self.translate.doc_prog = None;
                self.translate.busy_key = None;
                self.translate.prog = None;
                self.translate.deleting = None;
                self.plugins.loading = None;
                if matches!(self.engine_st, EngineState::Busy) {
                    self.engine_st = EngineState::Ready;
                }
                let msg = i18n::fill(i18n::ts(&self.lang, i18n::k::ERR_BG_PANIC), err);
                self.status = msg.clone();
                self.push_toast(msg, ToastKind::Danger);
                self.rearm_tray_release_if_resident(app);
            }
            AppMsg::LogReadyForCopy(text) => match platform::copy_text(&text) {
                Ok(()) => {
                    self.settings_status = i18n::ts(&self.lang, i18n::k::SET_LOG_COPIED).to_string();
                    self.push_toast(
                        i18n::ts(&self.lang, i18n::k::TOAST_COPIED),
                        ToastKind::Success,
                    );
                }
                Err(e) => {
                    let msg =
                        i18n::fill(i18n::ts(&self.lang, i18n::k::SET_LOG_EXPORT_FAIL), e);
                    self.settings_status = msg.clone();
                    self.push_toast(msg, ToastKind::Danger);
                }
            },
        }
    }
}

impl App for RumiApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // 独立全屏冻结帧选择器窗口
        if ui.window() == picker::picker_window() {
            if platform::handle_close_window_shortcut(ui) {
                return;
            }
            match picker::draw_picker_ui(ui, &mut self.picker_state) {
                picker::PickerAction::None => {}
                picker::PickerAction::Cancel => {
                    ocr_flow::picker_frame_clear();
                    self.picker_state.reset(None);
                    self.picker_window_open = false;
                    self.busy = false;
                    self.status = i18n::tt(i18n::k::PICKER_CANCEL).to_string();
                    self.request_open_main(None);
                    ui.close_window();
                }
                picker::PickerAction::Commit(cropped) => {
                    ocr_flow::picker_frame_clear();
                    self.picker_state.reset(None);
                    self.picker_window_open = false;
                    self.popup_on_recognize = true;
                    let label = i18n::tt(i18n::k::KIND_REGION_BUILTIN).to_string();
                    self.status = i18n::filln(
                        i18n::tt(i18n::k::STA_CAP_OK),
                        &[&label, &cropped.width, &cropped.height],
                    );
                    self.start_recognize_frame(cropped, label);
                    self.request_open_main(None);
                    ui.close_window();
                }
            }
            return;
        }

        // 语言切换即时同步原生窗口标题（内部 APP_ID 保持不变）
        if self.applied_title_lang != self.lang {
            self.applied_title_lang = self.lang.clone();
            ui.set_title(platform::app_display_name_for(&self.lang));
        }

        // 顶部统一关闭窗口快捷键（⌘W / Alt+F4），覆盖全部页面与弹窗，必须走 ui.request_close()
        if platform::handle_close_window_shortcut(ui) {
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('q')) {
            self.should_quit = true;
            logger::info("window", "[window] 退出快捷键 → 退出程序".into());
            ui.request_close();
            return;
        }
        if cfg!(target_os = "macos") && ui.shortcut_pressed(Shortcut::command('m')) {
            ui.minimize_window();
        }

        // 主窗口几何记忆（普通态逻辑尺寸；同步记录所在屏幕区域供 macOS 冻结帧浮层使用）
        if let Some(m) = ui.window_monitor() {
            self.last_monitor_bounds = Some(m.bounds);
            if m.work_area.w >= 320.0 && m.work_area.h >= 240.0 {
                self.last_picker_area = Some(m.work_area);
            }
        }
        let sz = ui.window_size();
        if should_remember_normal_size(sz, ui.window_maximized(), self.last_monitor_bounds) {
            self.last_normal_size = sz;
        }
        let canvas_bg = ui.theme().background;
        let div_border = ui.theme().border;
        self.esc_consumed = false;
        let modal_was_open = self.win_picker.open || self.perm_wait.open || self.shortcuts_help_open;
        ui.set_toast_insets(cpui::Edges {
            bottom: 36.0,
            ..cpui::Edges::default()
        });
        // 页面无关的原生异步文件对话框结果统一在顶层无条件消费，避免切页签后丢帧
        self.poll_all_file_dialogs(ui);
        ui.column().fill().bg(canvas_bg).children(|ui| {
            self.draw_app_shell(ui, div_border);
        });

        // 排空待展示 Toast（底部留出状态栏高度）
        for (msg, kind) in self.pending_toasts.drain(..) {
            let toast = ui.toast(msg);
            match kind {
                ToastKind::Success => {
                    let _ = toast.success();
                }
                ToastKind::Warning => {
                    let _ = toast.warning();
                }
                ToastKind::Danger => {
                    let _ = toast.danger();
                }
                ToastKind::Info => {
                    let _ = toast.primary();
                }
            }
        }

        // 全局导航与帮助快捷键
        if !modal_was_open && ui.shortcut_pressed(Shortcut::command('/')) {
            self.shortcuts_help_open = true;
            self.need_open_shortcuts_dialog = true;
        }
        if !modal_was_open {
            for ch in ['1', '2', '3', '4', '5', ','] {
                if ui.shortcut_pressed(Shortcut::command(ch))
                    && let Some(target_tab) = tab_shortcut_target(ch)
                        && self.tab != target_tab {
                            self.tab = target_tab;
                            if target_tab == TAB_TRANSLATE {
                                if let Some(bus) = &self.bus {
                                    self.translate.request_refresh_if_needed(bus);
                                }
                            } else if target_tab == TAB_PLUGINS
                                && let Some(bus) = &self.bus {
                                    self.plugins
                                        .request_load_if_needed(bus, &mut self.page_status);
                                }
                        }
            }
        }

        if resolve_main_escape(
            ui.key_pressed(Key::Escape),
            self.esc_consumed,
            modal_was_open,
            self.tray.is_some(),
            self.picker_window_open,
        ) {
            self.esc_hiding_to_tray = true;
            logger::info("window", "[window] Esc → 隐藏到托盘并释放内存".into());
            ui.request_close();
        }
    }

    fn paint(&mut self, tag: u32, frame: &mut cpui::Frame<'_>, rect: Rect) {
        if tag == picker::TAG_PICKER {
            picker::paint_picker(&mut self.picker_state, frame, rect);
            return;
        }
        if tag != TAG_PREVIEW {
            return;
        }
        views::main_tab::paint_preview(self, frame, rect);
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window == picker::picker_window() {
            ocr_flow::picker_frame_clear();
            self.picker_state.reset(None);
            self.picker_window_open = false;
            self.busy = false;
            self.status = i18n::tt(i18n::k::PICKER_CANCEL).to_string();
            self.request_open_main(None);
            return true;
        }
        if window == Window::MAIN {
            self.on_main_window_closed();
        }
        true
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        // 懒初始化：总线、单实例、托盘、热键、通知、启动预热任务
        if self.bus.is_none() {
            self.bus = Some(UiBus::new(self.tx.clone(), app.waker()));
        }
        if let Some(inst) = &self.instance {
            inst.wake_with(app.waker());
        }
        if !self.tray_tried {
            self.tray_tried = true;
            match tray::create(app.waker(), &self.hotkey_hint, self.hotkey_paused) {
                Ok(t) => self.tray = Some(t),
                Err(e) => logger::err("tray", format!("[tray] 初始化失败: {e}")),
            }
        }
        if self.hotkeys.is_none() {
            self.hotkeys = Some(HotkeyManager::init(app.waker(), &self.hotkey_hint));
        }
        if !self.notify_tried {
            self.notify_tried = true;
            match Notifications::new(platform::app_display_name_for(&self.lang), app.waker()) {
                Ok(n) => self.notifications = Some(n),
                Err(e) => logger::err("notify", format!("[notify] 初始化失败: {e}")),
            }
        }
        if !self.startup_dispatched {
            self.startup_dispatched = true;
            if let Some(bus) = self.bus.clone() {
                ocr_flow::spawn_probe_capturer(bus.clone());
                // 基础 PP-OCRv6 始终预热以保障全局热键截图即时响应
                ocr_flow::spawn_warmup_native(bus.clone());
                // 静默后台启动时跳过重型公式引擎预热，避免无窗驻留占用额外内存
                if !self.background_hold && settings::get().formula_mode {
                    let warming = i18n::tt(i18n::k::STA_FORMULA_WARMING).to_string();
                    self.status = warming.clone();
                    ocr_flow::spawn_warmup_formula(bus, warming);
                }
            }
        }

        // macOS 点击 Dock 或 Finder 再次双击已运行应用会触发 applicationShouldHandleReopen:
        if app.reopened() {
            logger::info("window", "[window] macOS Reopen → 打开/置顶主窗口".into());
            self.reopen_from_macos_event = true;
            self.request_open_main(None);
        }

        // 单实例二次启动唤窗
        let activations: Vec<Option<String>> = self
            .instance
            .iter()
            .flat_map(SingleInstance::activations)
            .map(|act| act.activation_token().map(ToOwned::to_owned))
            .collect();
        for token in activations {
            logger::info("instance", "[instance] 收到二次启动激活请求".into());
            self.request_open_main(token);
        }

        // 托盘事件
        let tray_events: Vec<TrayEvent> = self.tray.iter().flat_map(Tray::events).collect();
        for ev in tray_events {
            match ev {
                TrayEvent::Clicked => {
                    logger::info("tray", "[tray] clicked → 打开主窗口".into());
                    self.request_open_main(None);
                }
                TrayEvent::Menu(id) => {
                    logger::info("tray", format!("[tray] menu event: id={id}"));
                    match id.as_str() {
                        tray::ID_SHOW => self.request_open_main(None),
                        tray::ID_OCR => {
                            self.popup_on_recognize = true;
                            if !settings::get().hide_on_capture {
                                self.request_open_main(None);
                            }
                            self.start_capture(Kind::Region);
                        }
                        tray::ID_BATCH => {
                            self.tab = TAB_BATCH;
                            self.request_open_main(None);
                        }
                        tray::ID_HOTKEY_TOGGLE => {
                            let new_paused = !settings::get().hotkey_paused;
                            let _ = settings::update(|s| {
                                s.hotkey_paused = new_paused;
                                Ok(())
                            });
                            self.hotkey_paused = new_paused;
                            self.form.saved.hotkey_paused = new_paused;
                            self.refresh_tray();
                        }
                        tray::ID_QUIT => {
                            save_window_state(self.last_normal_size);
                            self.should_quit = true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        // 全局热键事件
        let hk_events: Vec<ShortcutEvent> = self
            .hotkeys
            .as_mut()
            .map(HotkeyManager::poll_events)
            .unwrap_or_default();
        for ev in hk_events {
            if let ShortcutEvent::Pressed(_) = ev {
                if self.hotkey_paused {
                    self.status = i18n::tt(i18n::k::HOTKEY_PAUSED_MSG).to_string();
                } else {
                    self.hotkey_capture_pending = true;
                    self.popup_on_recognize = true;
                    self.start_capture(Kind::Region);
                }
            }
        }

        // 通知点击唤窗
        let clicked: Vec<String> = self
            .notifications
            .as_ref()
            .map(Notifications::clicked)
            .unwrap_or_default();
        if !clicked.is_empty() {
            self.request_open_main(None);
        }

        // 后台任务消息
        while let Ok(msg) = self.rx.try_recv() {
            self.handle_app_msg(msg, app);
        }

        // 每 60s 周期性清理闲置超过 10 分钟的离线翻译模型
        if !self.translate.running
            && !self.translate.doc_running
            && self.last_idle_sweep.elapsed() >= Duration::from_secs(60)
            && let Some(bus) = self.bus.clone()
        {
            self.last_idle_sweep = Instant::now();
            bus.spawn(|_| {
                rumi_translate::engine::shared().unload_idle(Duration::from_secs(600));
            });
        }

        // 无托盘服务时从静默后台态安全回退开窗，避免进程无窗无托盘隐身
        if self.background_hold {
            if !app.windows().is_empty() {
                self.background_hold = false;
            } else if self.tray_tried && self.tray.is_none() {
                self.background_hold = false;
                self.reopen_main = true;
            }
        }

        // 统一重开主窗口（避开退出态；注意 open_window 入队延迟生效，用 opened_this_tick 防竞态）
        let mut opened_this_tick = false;
        if self.reopen_main_after_close && !self.should_quit {
            self.reopen_main_after_close = false;
            self.reopen_main = true;
            app.close_window(Window::MAIN);
            app.waker().wake();
        } else if self.reopen_main && !self.should_quit {
            self.reopen_main = false;
            self.hidden_to_tray = false;
            self.background_hold = false;
            let from_reopen_event = std::mem::take(&mut self.reopen_from_macos_event);
            let allow_open = !from_reopen_event;
            let token = self.reopen_main_token.take();
            let main_open = app.windows().contains(&Window::MAIN);
            logger::info(
                "window",
                format!("[window] 唤出主窗口 (main_open={main_open}, allow_open={allow_open})"),
            );
            platform::set_dock_visible(true);
            if !main_open {
                opened_this_tick = true;
                app.open_window(Window::MAIN, self.main_window_options());
                app.focus_window_with_token(Window::MAIN, token.as_deref());
                // open_window 延迟到 Runner::apply 执行，延后一拍再做 macOS 前置激活
                self.pending_macos_activate = true;
                self.pending_macos_activate_allow_open = allow_open;
                app.waker().wake();
            } else {
                app.show_window(Window::MAIN);
                app.focus_window_with_token(Window::MAIN, token.as_deref());
                platform::activate_app_foreground(true, allow_open);
            }
            self.maybe_reload_shot_frame();
        }

        if self.pending_macos_activate && app.windows().contains(&Window::MAIN) {
            self.pending_macos_activate = false;
            let allow_open = std::mem::take(&mut self.pending_macos_activate_allow_open);
            app.focus_window(Window::MAIN);
            platform::activate_app_foreground(true, allow_open);
        }

        let in_capture_transition = self.picker_capturing
            || self.picker_window_open
            || self.native_capture_hidden
            || self.reopen_main
            || self.reopen_main_after_close;
        let windows_empty = app.windows().is_empty() && !opened_this_tick;
        let quit_now = resolve_should_quit(
            self.should_quit,
            windows_empty,
            in_capture_transition,
            self.hidden_to_tray,
            self.close_to_tray,
            self.background_hold,
            self.tray.is_some(),
        );

        self.sync_tray_residence(windows_empty, in_capture_transition, quit_now);

        if quit_now {
            self.cancel_perm_wait();
            plugins_ui::drop_worker();
            app.quit();
        }
    }
}

/// 纯函数退出判定，便于单测验证 `opened_this_tick` / `background_hold` / 无托盘回退等分支。
pub(crate) fn resolve_should_quit(
    should_quit: bool,
    windows_empty: bool,
    in_capture_transition: bool,
    hidden_to_tray: bool,
    close_to_tray: bool,
    background_hold: bool,
    has_tray: bool,
) -> bool {
    if should_quit {
        return true;
    }
    windows_empty
        && !in_capture_transition
        && !(hidden_to_tray && has_tray)
        && ((!close_to_tray && !background_hold) || !has_tray)
}

/// 判断当前窗口尺寸是否应记录为普通态逻辑尺寸（过滤最大化及 macOS 原生全屏尺寸）。
pub(crate) fn should_remember_normal_size(
    sz: (f32, f32),
    maximized: bool,
    monitor_bounds: Option<Rect>,
) -> bool {
    if maximized || sz.0 < 300.0 || sz.1 < 200.0 {
        return false;
    }
    if let Some(b) = monitor_bounds
        && b.w >= 300.0 && b.h >= 200.0 && sz.0 >= b.w - 2.0 && sz.1 >= b.h - 2.0 {
            return false;
        }
    true
}

/// Cmd/Ctrl + 1..5 与 `,` 映射为侧栏对应 Tab。
pub(crate) fn tab_shortcut_target(ch: char) -> Option<usize> {
    match ch {
        '1' => Some(TAB_MAIN),
        '2' => Some(TAB_BATCH),
        '3' => Some(TAB_TRANSLATE),
        '4' => Some(TAB_PLUGINS),
        '5' | ',' => Some(TAB_SETTINGS),
        _ => None,
    }
}

/// 判断主窗口未消费的 Esc 是否应触发隐藏到托盘。
pub(crate) fn resolve_main_escape(
    esc_pressed: bool,
    esc_consumed: bool,
    modal_was_open: bool,
    has_tray: bool,
    picker_open: bool,
) -> bool {
    esc_pressed && !esc_consumed && !modal_was_open && has_tray && !picker_open
}
