//! rumi-ui：Rumi OCR 的 CPUI 0.4.3 桌面壳（纯 CPU 渲染，零 WebKitGTK/GPU 依赖）。
//!
//! 迁移自 Dioxus 0.7（见 git 历史），完整保留全部功能与 `config.toml` 兼容性：
//! - 截图识别（全屏 / 区域[原生或独立全屏冻结帧选择器] / 活动窗口[或 xcap 窗口列表] / 粘贴 / 拖放）
//! - 原生 oar-ocr + 公式 LaTeX 模式 + 排版解析热重排 + 文字定位高亮
//! - 预览图直绘 RGBA `Frame`（无 PNG/base64 往返）、划选复制裁剪、红框忽略区域防水印
//! - 历史记录（磁盘完整 PNG 懒加载 + 内存 `cpui::Bitmap` 缩略图）
//! - 批量识别 / 文件夹递归 / 双层可搜索 PDF / TXT & MD 导出 / 二维码生成
//! - Umi 兼容插件动态配置表单与引擎热切换
//! - 系统托盘（`cpui-desktop::Tray`，Linux 纯 Rust SNI 支持 KDE 左键唤窗）
//! - 全局热键（`cpui-desktop::GlobalShortcuts`，Wayland 走 XDG Portal，支持保存后热重绑）
//! - 桌面通知（`cpui-notify`，Linux/Win/macOS 三端原生）+ 提示音（rodio）+ 单实例（`SingleInstance`）
//! - Wayland 安全后台常驻（关闭主窗不退进程，托盘/热键/通知/二开实例重开主窗）
//! - 保留 `arboard`（`wayland-data-control`）以保证纯 Wayland 剪贴板图像读写稳定。

mod batch;
mod bus;
mod hotkey;
mod i18n;
mod icon;
mod logger;
mod ocr_flow;
mod picker;
mod plugins_ui;
mod settings;
mod translate_ui;
mod tray;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};

use bus::{AppMsg, UiBus};
use cpui::{
    App, AppControl, Appearance, Color, FileDialog, Frame as PaintFrame, IconName, Key, Options,
    Rect, Shortcut, Sizing, Theme, Ui, Window,
};
use cpui_desktop::{Acquired, Event as ShortcutEvent, SingleInstance, Tray, TrayEvent};
use cpui_notify::{Notification, Notifications};
use hotkey::{HotkeyManager, StatusTone};
use ocr_flow::{EngineState, HistoryItem, Kind, OcrOpts, ProcKind, UiLine};
use rumi_capture::{Caps, Frame};

const TAB_MAIN: usize = 0;
const TAB_PLUGINS: usize = 1;
const TAB_SETTINGS: usize = 2;
const TAB_BATCH: usize = 3;
const TAB_TRANSLATE: usize = 4;

const TAG_PREVIEW: u32 = 1;

const DEFAULT_WIN: (f32, f32) = (1000.0, 760.0);
const MIN_WIN: (f32, f32) = (720.0, 520.0);

/// 进程级唯一剪贴板（Wayland 下数据源常驻，支持图像/文本）。
fn clipboard() -> Result<MutexGuard<'static, arboard::Clipboard>, String> {
    static CLIP: OnceLock<Result<Mutex<arboard::Clipboard>, String>> = OnceLock::new();
    match CLIP.get_or_init(|| {
        arboard::Clipboard::new()
            .map(Mutex::new)
            .map_err(|e| e.to_string())
    }) {
        Ok(m) => m.lock().map_err(|_| "剪贴板锁被毒化".to_string()),
        Err(e) => Err(e.clone()),
    }
}

pub fn copy_text(text: &str) -> Result<(), String> {
    clipboard()?
        .set_text(text.to_string())
        .map_err(|e| format!("写入剪贴板: {e}"))
}

pub fn copy_image(rgba: Vec<u8>, w: u32, h: u32) -> Result<(), String> {
    clipboard()?
        .set_image(arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: std::borrow::Cow::Owned(rgba),
        })
        .map_err(|e| format!("写入剪贴板图像: {e}"))
}

/// Rumi 自定义浅色主题：三层冷灰阶（画布 < 卡片 < 标题栏/提示条）+ 清晰外边框。
fn rumi_light_theme() -> Theme {
    let mut t = Theme::light();
    t.background = Color::hex(0xf0f3f8);
    t.surface = Color::hex(0xffffff);
    t.muted = Color::hex(0xe5eaf2);
    t.muted_foreground = Color::hex(0x525d73);
    t.border = Color::hex(0xd0d7e4);
    t.border_strong = Color::hex(0x9aa6bd);
    t.accent = Color::hex(0x3f5be0);
    t.accent_hover = Color::hex(0x2f4bd0);
    t.danger = Color::hex(0xcc3d31);
    t.success = Color::hex(0x128058);
    t.warning = Color::hex(0x8f6314);
    t
}

/// Rumi 自定义深色主题：匹配三层深板岩灰阶。
fn rumi_dark_theme() -> Theme {
    let mut t = Theme::dark();
    t.background = Color::hex(0x11151d);
    t.surface = Color::hex(0x181e29);
    t.muted = Color::hex(0x212938);
    t.muted_foreground = Color::hex(0x94a3b8);
    t.border = Color::hex(0x2d3748);
    t.border_strong = Color::hex(0x4b5a73);
    t.accent = Color::hex(0x5b7bfa);
    t.accent_hover = Color::hex(0x7391ff);
    t.danger = Color::hex(0xe06c5f);
    t.success = Color::hex(0x3fc98f);
    t.warning = Color::hex(0xd8a13a);
    t
}

fn appearance_from_theme(theme: &str) -> Appearance {
    if theme == "light" {
        Appearance::Light
    } else {
        Appearance::Dark
    }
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

/// 设置页"保存 → 生效"纯函数层（保持与原单测完全一致的签名与语义）。
#[allow(clippy::too_many_arguments)]
fn apply_settings_form(
    st: &mut settings::Settings,
    hotkey: &str,
    port: u16,
    lang: &str,
    theme: &str,
    ignore_rules: Vec<String>,
    notify: bool,
    sound: bool,
    picker_mode: &str,
) -> (String, String) {
    st.hotkey = hotkey.trim().to_string();
    st.http_port = port;
    st.lang = lang.to_string();
    st.theme = theme.to_string();
    st.ignore_rules = ignore_rules;
    st.notify = notify;
    st.sound = sound;
    st.frameless = false;
    st.picker_mode = picker_mode.to_string();
    (theme.to_string(), lang.to_string())
}

/// 页面状态行（设置页 / 插件页共用）。
pub fn draw_page_status_line(ui: &mut Ui<'_>, status: &str) {
    if status.is_empty() {
        return;
    }
    let color = if status.starts_with('❌') {
        ui.theme().danger
    } else if status.starts_with('✅') {
        ui.theme().success
    } else {
        ui.theme().muted_foreground
    };
    ui.text(status).text_sm().text_color(color);
}

fn format_caps(c: Caps) -> String {
    format!(
        "fullscreen={} region_native={} active_window={} picker={} win_list={}",
        c.fullscreen, c.region_native, c.active_window, c.builtin_picker_needs, c.window_list
    )
}

/// 设置页表单本地状态
struct SettingsForm {
    hotkey: String,
    port: String,
    lang: String,
    theme: String,
    picker_mode: String,
    close_action: String,
    notify: bool,
    sound: bool,
    hide_on_capture: bool,
    ignore_text: String,
    log_show: bool,
    log_text: String,
    tr_engine: String,
    tr_compute: String,
    tr_polish: bool,
    tr_auto_ocr: bool,
    tr_doc_layout: String,
    tr_deepl_key: String,
    tr_deepl_pro: bool,
    tr_deeplx_url: String,
    tr_openai_base: String,
    tr_openai_key: String,
    tr_openai_model: String,
    tr_glossary: String,
    tr_mirror_argos: String,
    tr_mirror_hf: String,
    tr_mirror_github: String,
}

const MAIN_IMAGE_EXTS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Success,
    Warning,
    Danger,
    Info,
}

/// 点击预览图坐标命中最小面积识别框（1-based 行号，与 `self.locate` 一致）。
fn hit_line_box(lines: &[UiLine], px: f32, py: f32) -> Option<(usize, [f32; 4])> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| {
            let b = line.box_px?;
            if px >= b[0] && px <= b[2] && py >= b[1] && py <= b[3] {
                let area = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
                Some((area, idx + 1, b))
            } else {
                None
            }
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, no, b)| (no, b))
}

impl SettingsForm {
    fn from_settings() -> Self {
        let s = settings::get();
        let tr = s.translate;
        Self {
            hotkey: s.hotkey,
            port: s.http_port.to_string(),
            lang: s.lang,
            theme: s.theme,
            picker_mode: s.picker_mode,
            close_action: if s.close_to_tray {
                "tray".to_string()
            } else {
                "quit".to_string()
            },
            notify: s.notify,
            sound: s.sound,
            hide_on_capture: s.hide_on_capture,
            ignore_text: s.ignore_rules.join("\n"),
            log_show: false,
            log_text: String::new(),
            tr_engine: tr.engine,
            tr_compute: tr.compute,
            tr_polish: tr.polish,
            tr_auto_ocr: tr.auto_ocr,
            tr_doc_layout: tr.doc_layout,
            tr_deepl_key: tr.deepl_api_key,
            tr_deepl_pro: tr.deepl_pro,
            tr_deeplx_url: tr.deeplx_url,
            tr_openai_base: tr.openai_base_url,
            tr_openai_key: tr.openai_api_key,
            tr_openai_model: tr.openai_model,
            tr_glossary: tr.glossary,
            tr_mirror_argos: tr.mirror_argos,
            tr_mirror_hf: tr.mirror_hf,
            tr_mirror_github: tr.mirror_github,
        }
    }

    /// 检测表单中是否存在尚未写入磁盘的更改（即时保存项同步更新 settings，故天然排除）。
    fn is_dirty(&self) -> bool {
        let s = settings::get();
        let tr = s.translate;
        let rules = settings::parse_ignore_textarea(&self.ignore_text);
        self.hotkey.trim() != s.hotkey.trim()
            || self.port.trim() != s.http_port.to_string()
            || self.lang != s.lang
            || self.theme != s.theme
            || self.picker_mode != s.picker_mode
            || (self.close_action == "tray") != s.close_to_tray
            || self.notify != s.notify
            || self.sound != s.sound
            || self.hide_on_capture != s.hide_on_capture
            || rules != s.ignore_rules
            || self.tr_engine != tr.engine
            || self.tr_compute != tr.compute
            || self.tr_polish != tr.polish
            || self.tr_auto_ocr != tr.auto_ocr
            || self.tr_doc_layout != tr.doc_layout
            || self.tr_deepl_key != tr.deepl_api_key
            || self.tr_deepl_pro != tr.deepl_pro
            || self.tr_deeplx_url != tr.deeplx_url
            || self.tr_openai_base != tr.openai_base_url
            || self.tr_openai_key != tr.openai_api_key
            || self.tr_openai_model != tr.openai_model
            || self.tr_glossary != tr.glossary
            || self.tr_mirror_argos != tr.mirror_argos
            || self.tr_mirror_hf != tr.mirror_hf
            || self.tr_mirror_github != tr.mirror_github
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingCapture {
    Kind(Kind),
    WindowList,
}

#[derive(Default)]
struct ScreenPermWaitState {
    open: bool,
    need_open_dialog: bool,
    need_close_dialog: bool,
    seq: u64,
    pending: Option<PendingCapture>,
    cancel: Option<Arc<AtomicBool>>,
    note: String,
}

/// 应用主状态（跨窗口关闭/重开常驻内存，即时模式自然保留全部业务状态）。
struct RumiApp {
    // ── 全局生命周期与平台集成 ──
    tx: mpsc::Sender<AppMsg>,
    rx: mpsc::Receiver<AppMsg>,
    bus: Option<UiBus>,
    instance: Option<SingleInstance>,
    tray: Option<Tray>,
    tray_tried: bool,
    hotkeys: Option<HotkeyManager>,
    notifications: Option<Notifications>,
    notify_tried: bool,
    startup_dispatched: bool,
    should_quit: bool,
    hidden_to_tray: bool,
    esc_consumed: bool,
    reopen_main: bool,
    reopen_main_token: Option<String>,
    picker_capturing: bool,
    picker_window_open: bool,
    native_capture_hidden: bool,
    last_normal_size: (f32, f32),
    last_monitor_bounds: Option<Rect>,
    last_picker_area: Option<Rect>,
    hotkey_capture_pending: bool,
    reopen_main_after_close: bool,

    // ── 外观与导航 ──
    tab: usize,
    theme: String,
    lang: String,
    close_to_tray: bool,
    session: String,

    // ── 后端 / 引擎 / 热键状态 ──
    backend: String,
    caps: Option<Caps>,
    caps_text: String,
    engine_st: EngineState,
    engine_text: String,
    hotkey_hint: String,
    hotkey_paused: bool,
    busy: bool,

    // ── 识别页状态 ──
    status: String,
    shot_frame: Option<Frame>,
    shot_frame_gen: u64,
    preview_scaled: Option<(u64, u32, u32, Vec<u8>)>,
    preview_fallback: Option<cpui::Bitmap>,
    preview_rev: u64,
    last_img_rect: Rect,
    drag_start: Option<(f32, f32)>,
    drag_cur: (f32, f32),
    edit_regions: bool,
    ignore_regions: Vec<[f32; 4]>,
    show_all_boxes: bool,
    layout_sel: String,
    formula_sel: bool,
    raw: Option<(Vec<rumi_ocr::OcrLine>, ProcKind)>,
    lines: Vec<UiLine>,
    texts: Vec<String>,
    result_filter: String,
    locate: Option<(usize, [f32; 4])>,
    history: Vec<HistoryItem>,
    hist_missing: BTreeSet<u64>,
    hist_expanded: bool,
    hist_filter: String,
    copied_tag: String,

    // ── 子视图 / 弹窗状态 ──
    picker_state: picker::PickerState,
    win_picker: picker::WindowPickerState,
    perm_wait: ScreenPermWaitState,
    shortcuts_help_open: bool,
    need_open_shortcuts_dialog: bool,
    pending_toasts: Vec<(String, ToastKind)>,
    batch: batch::BatchState,
    translate: translate_ui::TranslateState,
    plugins: plugins_ui::PluginsState,
    form: SettingsForm,
    page_status: String,
    settings_status: String,
}

impl RumiApp {
    fn new(instance: Option<SingleInstance>) -> Self {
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
            hidden_to_tray: false,
            esc_consumed: false,
            reopen_main: false,
            reopen_main_token: None,
            picker_capturing: false,
            picker_window_open: false,
            native_capture_hidden: false,
            last_normal_size: initial_size,
            last_monitor_bounds: None,
            last_picker_area: None,
            hotkey_capture_pending: false,
            reopen_main_after_close: false,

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
            page_status: "选择插件自动读取其配置 schema；可保存 options、切换引擎".to_string(),
            settings_status: String::new(),
        }
    }

    fn push_toast(&mut self, msg: impl Into<String>, kind: ToastKind) {
        self.pending_toasts.push((msg.into(), kind));
    }

    fn clear_current_result(&mut self) {
        self.shot_frame = None;
        self.shot_frame_gen = self.shot_frame_gen.wrapping_add(1);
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

    fn main_window_options(&self) -> Options {
        let (w, h) = self.last_normal_size;
        Options::new("Rumi OCR")
            .app_id(tray::APP_ID)
            .size(w, h)
            .min_size(MIN_WIN.0, MIN_WIN.1)
            .appearance(appearance_from_theme(&self.theme))
            .themes(rumi_light_theme(), rumi_dark_theme())
            .icon(icon::window_bitmap())
    }

    fn bump_preview(&mut self) {
        self.preview_rev = self.preview_rev.wrapping_add(1);
    }

    fn refresh_tray(&self) {
        if let Some(t) = &self.tray {
            tray::refresh(t, &self.hotkey_hint, self.hotkey_paused);
        }
    }

    fn request_open_main(&mut self, token: Option<String>) {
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
                if hovering_files {
                    if let Some(key) = drop_hint_key {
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
                }
                ui.scroll().fill().children(|ui| {
                    ui.column().w_fill().p(16).gap(12).children(|ui| match self.tab {
                        TAB_MAIN => self.draw_main_tab(ui),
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
                                );
                            }
                        }
                        TAB_SETTINGS => self.draw_settings_page(ui),
                        _ => self.draw_main_tab(ui),
                    });
                });
                self.draw_footer(ui);
            });
        });
        self.draw_screen_perm_dialog(ui);
        self.draw_shortcuts_dialog(ui);
    }

    fn draw_shortcuts_dialog(&mut self, ui: &mut Ui<'_>) {
        if self.need_open_shortcuts_dialog {
            self.need_open_shortcuts_dialog = false;
            ui.open_dialog("shortcuts-help");
        }
        if !self.shortcuts_help_open {
            return;
        }
        let lang = self.lang.clone();
        let t = |k: &'static str| i18n::ts(&lang, k);
        let hk = self.hotkey_hint.clone();
        let close_lbl = if cfg!(target_os = "macos") {
            "⌘W"
        } else {
            "Alt+F4"
        };
        let mut close_clicked = false;
        let render_row = |ui: &mut Ui<'_>, keys: &str, desc: &str| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(desc).text_sm().truncate();
                ui.spacer();
                ui.badge(keys);
            });
        };

        ui.dialog("shortcuts-help")
            .title(t(i18n::k::HELP_TITLE))
            .children(|ui| {
                ui.column().w_fill().gap(10).children(|ui| {
                    ui.row().w_fill().gap(16).children(|ui| {
                        // 左栏：全局 + 批量/翻译 + 设置
                        ui.column().w(228).gap(6).children(|ui| {
                            ui.text(t(i18n::k::HELP_SEC_GLOBAL))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(ui, &hk, t(i18n::k::HELP_HK_CAPTURE));
                            render_row(
                                ui,
                                &format!("{} / ,", shortcut_label("1..5")),
                                t(i18n::k::HELP_HK_TABS),
                            );
                            render_row(ui, &shortcut_label("/"), t(i18n::k::HELP_HK_SHORTCUTS));
                            render_row(ui, close_lbl, t(i18n::k::HELP_HK_CLOSE));
                            if cfg!(target_os = "macos") {
                                render_row(ui, "⌘M", t(i18n::k::HELP_HK_MINIMIZE));
                            }
                            render_row(ui, &shortcut_label("Q"), t(i18n::k::HELP_HK_QUIT));

                            ui.separator();
                            ui.text(t(i18n::k::HELP_SEC_BATCH_TR))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(ui, enter_shortcut_label(), t(i18n::k::HELP_HK_RUN_ACTION));
                            render_row(ui, &shift_shortcut_label("C"), t(i18n::k::HELP_HK_COPY_TR));

                            ui.separator();
                            ui.text(t(i18n::k::HELP_SEC_SETTINGS))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(ui, &shortcut_label("S"), t(i18n::k::HELP_HK_SAVE));
                        });

                        // 右栏：识别页
                        ui.column().w(228).gap(6).children(|ui| {
                            ui.text(t(i18n::k::HELP_SEC_MAIN))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(ui, &shift_shortcut_label("S"), t(i18n::k::HELP_HK_REGION));
                            render_row(ui, &shift_shortcut_label("F"), t(i18n::k::HELP_HK_FULL));
                            render_row(ui, &shortcut_label("V"), t(i18n::k::HELP_HK_PASTE));
                            render_row(ui, &shortcut_label("O"), t(i18n::k::HELP_HK_OPEN));
                            render_row(ui, &shortcut_label("R"), t(i18n::k::HELP_HK_RERUN));
                            render_row(ui, &shift_shortcut_label("I"), t(i18n::k::HELP_HK_IGNORE));
                            render_row(ui, &shift_shortcut_label("C"), t(i18n::k::HELP_HK_COPY_ALL));
                            render_row(ui, &shift_shortcut_label("T"), t(i18n::k::HELP_HK_SEND_TR));
                            render_row(ui, "Esc", t(i18n::k::HELP_HK_ESC));
                        });
                    });

                    ui.separator();
                    ui.row().w_fill().justify_end().children(|ui| {
                        if ui.button(t(i18n::k::HELP_CLOSE)).primary().small().clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });

        if ui.dialog_dismissed("shortcuts-help") || close_clicked {
            self.shortcuts_help_open = false;
            ui.close_dialog("shortcuts-help");
        }
    }

    fn set_preview_frame(&mut self, frame: Option<Frame>) {
        self.shot_frame = frame;
        self.shot_frame_gen = self.shot_frame_gen.wrapping_add(1);
        self.preview_scaled = None;
        self.preview_fallback = None;
        self.bump_preview();
    }

    fn cancel_perm_wait(&mut self) {
        if let Some(flag) = self.perm_wait.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.perm_wait.open = false;
        self.perm_wait.need_open_dialog = false;
        self.perm_wait.need_close_dialog = true;
        self.perm_wait.pending = None;
        self.perm_wait.note.clear();
        self.hotkey_capture_pending = false;
    }

    fn start_perm_polling(&mut self) {
        if let Some(old) = self.perm_wait.cancel.take() {
            old.store(true, Ordering::Relaxed);
        }
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.perm_wait.seq = self.perm_wait.seq.wrapping_add(1);
        let seq = self.perm_wait.seq;
        let cancel = Arc::new(AtomicBool::new(false));
        self.perm_wait.cancel = Some(cancel.clone());
        ocr_flow::spawn_wait_screen_permission(bus, seq, cancel);
    }

    fn ensure_screen_permission_or_wait(&mut self, pending: PendingCapture) -> bool {
        if rumi_capture::screen_capture_permission() == rumi_capture::ScreenPermission::Granted {
            return true;
        }
        if rumi_capture::request_screen_capture_permission()
            == rumi_capture::ScreenPermission::Granted
        {
            return true;
        }
        self.perm_wait.open = true;
        self.perm_wait.need_open_dialog = true;
        self.perm_wait.need_close_dialog = false;
        self.perm_wait.pending = Some(pending);
        self.perm_wait.note.clear();
        self.start_perm_polling();
        self.status = i18n::tt(i18n::k::PERM_WAIT_STATUS).to_string();
        self.request_open_main(None);
        logger::info(
            "perm",
            "[perm] 未获屏幕录制权限，已发起授权请求并进入等待".into(),
        );
        false
    }

    fn dispatch_capture_now(&mut self, kind: Kind) {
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

    fn dispatch_pending_capture(&mut self, pending: PendingCapture) {
        match pending {
            PendingCapture::Kind(kind) => self.dispatch_capture_now(kind),
            PendingCapture::WindowList => self.dispatch_window_list_now(),
        }
    }

    fn start_window_list_capture(&mut self) {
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

    fn start_capture(&mut self, kind: Kind) {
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

    fn draw_screen_perm_dialog(&mut self, ui: &mut Ui<'_>) {
        if self.perm_wait.need_open_dialog {
            self.perm_wait.need_open_dialog = false;
            ui.open_dialog("screen-perm-wait");
        }
        if self.perm_wait.need_close_dialog {
            self.perm_wait.need_close_dialog = false;
            ui.close_dialog("screen-perm-wait");
        }
        if !self.perm_wait.open {
            return;
        }

        let mut click_settings = false;
        let mut click_recheck = false;
        let mut click_relaunch = false;
        let mut click_cancel = false;
        let note = self.perm_wait.note.clone();

        ui.dialog("screen-perm-wait")
            .title(i18n::tt(i18n::k::PERM_TITLE))
            .children(|ui| {
                ui.column().w(480).gap(10).children(|ui| {
                    ui.text(i18n::tt(i18n::k::PERM_DESC_1)).text_sm();
                    ui.text(i18n::tt(i18n::k::PERM_DESC_2)).text_sm().muted();
                    ui.text(i18n::tt(i18n::k::PERM_DESC_3)).text_sm().muted();
                    if !note.is_empty() {
                        ui.row()
                            .w_fill()
                            .p(8)
                            .gap(8)
                            .bg_muted()
                            .rounded(6)
                            .children(|ui| {
                                ui.badge("!").warning();
                                ui.text(&note).text_sm();
                            });
                    }
                    ui.flow().w_fill().gap(8).justify_end().children(|ui| {
                        if ui
                            .button(i18n::tt(i18n::k::PERM_BTN_SETTINGS))
                            .primary()
                            .clicked()
                        {
                            click_settings = true;
                        }
                        if ui
                            .button(i18n::tt(i18n::k::PERM_BTN_RECHECK))
                            .outline()
                            .clicked()
                        {
                            click_recheck = true;
                        }
                        if ui
                            .button(i18n::tt(i18n::k::PERM_BTN_RELAUNCH))
                            .outline()
                            .clicked()
                        {
                            click_relaunch = true;
                        }
                        if ui
                            .button(i18n::tt(i18n::k::PERM_BTN_CANCEL))
                            .ghost()
                            .clicked()
                        {
                            click_cancel = true;
                        }
                    });
                });
            });

        if ui.dialog_dismissed("screen-perm-wait") || click_cancel {
            self.cancel_perm_wait();
            ui.close_dialog("screen-perm-wait");
            self.status = i18n::tt(i18n::k::PERM_CANCELLED).to_string();
            return;
        }
        if click_settings {
            if let Err(e) = rumi_capture::open_screen_capture_settings() {
                self.perm_wait.note = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK));
            }
        }
        if click_recheck {
            if rumi_capture::screen_capture_permission() == rumi_capture::ScreenPermission::Granted
            {
                let pending = self.perm_wait.pending.take();
                self.cancel_perm_wait();
                ui.close_dialog("screen-perm-wait");
                if let Some(p) = pending {
                    self.dispatch_pending_capture(p);
                }
            } else {
                self.perm_wait.note = i18n::tt(i18n::k::PERM_STILL_DENIED).to_string();
                self.start_perm_polling();
            }
        }
        if click_relaunch {
            self.cancel_perm_wait();
            match ocr_flow::relaunch_current_app() {
                Ok(()) => self.should_quit = true,
                Err(e) => {
                    self.perm_wait.open = true;
                    self.perm_wait.need_close_dialog = false;
                    self.perm_wait.note = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK));
                }
            }
        }
    }

    fn start_paste_ocr(&mut self) {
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

    fn start_recognize_frame(&mut self, frame: Frame, label: String) {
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
                            appearance_from_theme(&self.theme),
                            (rumi_light_theme(), rumi_dark_theme()),
                            self.last_picker_area,
                        );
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
                self.native_capture_hidden = false;
                self.tab = TAB_MAIN;
                self.status = i18n::filln(
                    i18n::tt(i18n::k::STA_CAP_OK),
                    &[&label, &frame.width, &frame.height],
                );
                self.start_recognize_frame(frame, label);
                self.request_popup_main(app);
            }
            AppMsg::CaptureCancelled => {
                self.busy = false;
                self.hotkey_capture_pending = false;
                self.status = i18n::tt(i18n::k::PICKER_CANCEL).to_string();
                if std::mem::take(&mut self.native_capture_hidden) {
                    self.request_open_main(None);
                }
            }
            AppMsg::CaptureFailed(msg) => {
                self.busy = false;
                self.hotkey_capture_pending = false;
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
                self.busy = false;
                self.hotkey_capture_pending = false;
                self.engine_st = EngineState::Ready;
                self.locate = None;
                self.copied_tag.clear();
                self.result_filter.clear();
                let count = lines.len();
                self.raw = Some((raw, kind));
                self.texts = lines.iter().map(|l| l.text.clone()).collect();
                self.lines = lines;
                self.set_preview_frame(Some(frame));

                self.history.insert(0, history);
                let mut dropped_paths = Vec::new();
                while self.history.len() > ocr_flow::HISTORY_CAP {
                    if let Some(old) = self.history.pop() {
                        if let Some(p) = old.png_path {
                            dropped_paths.push(p);
                        }
                    }
                }
                ocr_flow::spawn_remove_history_files(dropped_paths);

                let secs = format!("{:.1}", elapsed.as_secs_f64());
                self.status = i18n::filln(
                    i18n::tt(i18n::k::STA_RECOGNIZE_DONE),
                    &[&label, &count, &secs],
                );

                if !app.windows().contains(&Window::MAIN) {
                    self.request_open_main(None);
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

                if settings::get().notify {
                    if let Some(n) = &self.notifications {
                        let body = i18n::fill(i18n::tt(i18n::k::NTF_DONE), count);
                        let _ = n.send("ocr-done", Notification::new("Rumi OCR").body(body));
                    }
                }
            }
            AppMsg::RecognizeFailed(e) => {
                self.busy = false;
                self.hotkey_capture_pending = false;
                self.engine_st = EngineState::Error(e.clone());
                self.status = i18n::fill(i18n::tt(i18n::k::STA_RECOGNIZE_FAIL), e);
                if !app.windows().contains(&Window::MAIN) {
                    self.request_open_main(None);
                }
            }
            AppMsg::HistoryFullLoaded { at, frame } => match frame {
                Some(f) => {
                    self.set_preview_frame(Some(f));
                    self.status = i18n::tt(i18n::k::HIST_FULL_RESTORED).to_string();
                }
                None => {
                    self.hist_missing.insert(at);
                    self.status = i18n::tt(i18n::k::HIST_MISSING).to_string();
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
                let done = outs.iter().filter(|o| o.error.is_none()).count();
                self.batch.status = i18n::filln(
                    i18n::tt(i18n::k::BATCH_STATUS_DONE),
                    &[&done, &outs.len()],
                );
                self.batch.results = Some(outs);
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
                    self.page_status =
                        format!("✅ 当前引擎已切换为 plugin:{name}（识别走 runBytes）");
                }
                Err(e) => {
                    self.page_status = format!("❌ 切换失败：{e}");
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
        }
    }

    fn copy_all_results(&mut self, join_sep: &str) {
        let joined = self.texts.join(join_sep);
        match copy_text(&joined) {
            Ok(()) => {
                self.copied_tag = "all".into();
                let msg = i18n::ts(&self.lang, i18n::k::TOAST_COPIED).to_string();
                self.push_toast(msg, ToastKind::Success);
            }
            Err(e) => {
                self.status = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK));
                self.push_toast(self.status.clone(), ToastKind::Danger);
            }
        }
    }

    fn send_results_to_translate(&mut self, join_sep: &str) {
        let joined = self.texts.join(join_sep);
        let bus_opt = self.bus.clone();
        self.translate
            .prefill_and_maybe_run(joined, true, bus_opt.as_ref());
        self.tab = TAB_TRANSLATE;
        if let Some(bus) = &self.bus {
            self.translate.request_refresh_if_needed(bus);
        }
    }

    fn results_join_sep(&self) -> &'static str {
        if self.layout_sel == "multi_col" {
            "\n\n"
        } else {
            "\n"
        }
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
            .w(176)
            .h_fill()
            .p(10)
            .gap(4)
            .bg_muted()
            .children(|ui| {
                ui.row().w_fill().px(6).py(8).gap(8).items_center().children(|ui| {
                    ui.image(&icon::tray_bitmap()).size(26, 26);
                    ui.text("Rumi OCR").text_size(16).font_bold();
                });
                ui.separator();

                let mut item_main = ui
                    .sidebar_item(&mut self.tab, TAB_MAIN, t(i18n::k::NAV_RECOGNIZE))
                    .icon(IconName::Camera);
                if main_count > 0 {
                    item_main = item_main.badge(main_count);
                }
                let _ = item_main.tooltip(shortcut_label("1"));

                let mut item_batch = ui
                    .sidebar_item(&mut self.tab, TAB_BATCH, t(i18n::k::NAV_BATCH))
                    .icon(IconName::Layers);
                if batch_count > 0 {
                    item_batch = item_batch.badge(batch_count);
                }
                let _ = item_batch.tooltip(shortcut_label("2"));

                let mut item_tr = ui
                    .sidebar_item(&mut self.tab, TAB_TRANSLATE, t(translate_ui::tr::NAV))
                    .icon(IconName::Globe);
                if tr_running {
                    item_tr = item_tr.badge("…");
                }
                let _ = item_tr.tooltip(shortcut_label("3"));

                ui.sidebar_item(&mut self.tab, TAB_PLUGINS, t(i18n::k::NAV_PLUGINS))
                    .icon(IconName::Package)
                    .tooltip(shortcut_label("4"));
                ui.sidebar_item(&mut self.tab, TAB_SETTINGS, t(i18n::k::NAV_SETTINGS))
                    .icon(IconName::Settings)
                    .tooltip(format!("{} / {}", shortcut_label("5"), shortcut_label(",")));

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
                            ui.set_appearance(appearance_from_theme(next));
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
                            shortcut_label("/")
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
        if self.tab == TAB_TRANSLATE && prev_tab != TAB_TRANSLATE {
            if let Some(bus) = &self.bus {
                self.translate.request_refresh_if_needed(bus);
            }
        }
        if self.tab == TAB_PLUGINS && prev_tab != TAB_PLUGINS {
            if let Some(bus) = &self.bus {
                self.plugins
                    .request_load_if_needed(bus, &mut self.page_status);
            }
        }
    }

    fn draw_main_tab(&mut self, ui: &mut Ui<'_>) {
        // 无条件消费文件对话框结果（打开本地图片 / 导出 TXT）
        if let Some(paths) = ui.file_dialog_result("main-open-image") {
            if let Some(path) = paths.first().cloned() {
                if !self.busy {
                    if let Some(bus) = self.bus.clone() {
                        self.busy = true;
                        ocr_flow::spawn_file_ocr(bus, path);
                    }
                }
            }
        }
        if let Some(paths) = ui.file_dialog_result("main-export-txt") {
            if let Some(path) = paths.first() {
                let joined = self.texts.join(self.results_join_sep());
                match std::fs::write(path, joined) {
                    Ok(()) => {
                        let msg = i18n::fill(i18n::ts(&self.lang, i18n::k::TOAST_EXPORTED), path.display());
                        self.status = format!("✅ {msg}");
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        let msg = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK));
                        self.status = msg.clone();
                        self.push_toast(msg, ToastKind::Danger);
                    }
                }
            }
        }

        // 识别页拖放单图直接 OCR
        let dropped: Vec<PathBuf> = ui.dropped_files().to_vec();
        if let Some(path) = dropped.into_iter().find(|p| p.is_file()) {
            if !self.busy {
                if let Some(bus) = self.bus.clone() {
                    self.busy = true;
                    ocr_flow::spawn_file_ocr(bus, path);
                }
            }
        }

        let lang = self.lang.clone();
        let t = |k: &'static str| i18n::ts(&lang, k);
        let engine_label = self.engine_st.label();
        let busy_flag = self.busy;
        let has_frame = self.shot_frame.is_some();
        let preview_w = (ui.window_size().0 * 0.36).clamp(300.0, 440.0);
        let mut trigger_open_image = false;
        let mut trigger_rerun = false;
        let mut trigger_clear = false;
        let mut trigger_export_txt = false;
        let mut trigger_copy_all = false;
        let mut trigger_send_tr = false;
        let mut row_copy: Option<(usize, String)> = None;
        let mut row_locate: Option<(usize, [f32; 4], bool)> = None;

        let win_btn: Option<bool> = self.caps.and_then(|c| {
            if c.active_window {
                Some(false)
            } else if c.window_list {
                Some(true)
            } else {
                None
            }
        });

        let layout_opts: Vec<(String, &'static str)> = vec![
            (
                ocr_flow::layout_key(rumi_ocr::postprocess::Layout::ByLine).to_string(),
                t(i18n::k::LAYOUT_BY_LINE),
            ),
            (
                ocr_flow::layout_key(rumi_ocr::postprocess::Layout::MergePara).to_string(),
                t(i18n::k::LAYOUT_MERGE),
            ),
            (
                ocr_flow::layout_key(rumi_ocr::postprocess::Layout::NaturalPara).to_string(),
                t(i18n::k::LAYOUT_NATURAL),
            ),
            (
                ocr_flow::layout_key(rumi_ocr::postprocess::Layout::MultiCol).to_string(),
                t(i18n::k::LAYOUT_MULTI_COL),
            ),
        ];

        ui.column().w_fill().gap(12).children(|ui| {
            // 页头 + 引擎状态
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                ui.title(t(i18n::k::PAGE_RECOGNIZE));
                let badge_text = format!(
                    "{} · {engine_label}",
                    i18n::fill(t(i18n::k::MAIN_ENGINE), self.engine_text.as_str())
                );
                let b = ui.badge(badge_text);
                match self.engine_st {
                    EngineState::Ready => {
                        let _ = b.success();
                    }
                    EngineState::Init | EngineState::Busy => {
                        let _ = b.warning();
                    }
                    EngineState::Error(_) => {
                        let _ = b.danger();
                    }
                }
                if ui
                    .button(t(i18n::k::BTN_SWITCH_ENGINE))
                    .small()
                    .outline()
                    .clicked()
                {
                    self.tab = TAB_PLUGINS;
                    if let Some(bus) = &self.bus {
                        self.plugins
                            .request_load_if_needed(bus, &mut self.page_status);
                    }
                }
            });

            // 捕获/粘贴/打开/重识/忽略/排版/公式工具栏
            ui.flow().w_fill().gap(8).children(|ui| {
                let lbl_full = if busy_flag {
                    t(i18n::k::BTN_RECOGNIZING)
                } else {
                    t(i18n::k::BTN_FULLSCREEN)
                };
                if ui
                    .button(lbl_full)
                    .icon(IconName::Monitor)
                    .disabled(busy_flag)
                    .tooltip(shift_shortcut_label("F"))
                    .clicked()
                {
                    self.start_capture(Kind::Full);
                }

                let lbl_region = if busy_flag {
                    t(i18n::k::BTN_RECOGNIZING)
                } else {
                    t(i18n::k::BTN_REGION)
                };
                if ui
                    .button(lbl_region)
                    .icon(IconName::Crop)
                    .primary()
                    .loading(busy_flag)
                    .disabled(busy_flag)
                    .tooltip(shift_shortcut_label("S"))
                    .clicked()
                {
                    self.start_capture(Kind::Region);
                }

                if let Some(use_list) = win_btn {
                    let lbl_win = if busy_flag {
                        t(i18n::k::BTN_RECOGNIZING)
                    } else {
                        t(i18n::k::BTN_WINDOW)
                    };
                    if ui.button(lbl_win).disabled(busy_flag).clicked() {
                        if use_list {
                            self.start_window_list_capture();
                        } else {
                            self.start_capture(Kind::ActiveWindow);
                        }
                    }
                }

                if ui
                    .button(t(i18n::k::BTN_PASTE))
                    .icon(IconName::Clipboard)
                    .disabled(busy_flag)
                    .tooltip(shortcut_label("V"))
                    .clicked()
                {
                    self.start_paste_ocr();
                }

                if ui
                    .button(t(i18n::k::BTN_OPEN_IMAGE))
                    .icon(IconName::Image)
                    .outline()
                    .disabled(busy_flag)
                    .tooltip(shortcut_label("O"))
                    .clicked()
                {
                    trigger_open_image = true;
                }

                if has_frame
                    && ui
                        .button(t(i18n::k::BTN_RERUN_OCR))
                        .icon(IconName::Refresh)
                        .small()
                        .outline()
                        .disabled(busy_flag)
                        .tooltip(shortcut_label("R"))
                        .clicked()
                {
                    trigger_rerun = true;
                }

                let ig_label = if self.edit_regions {
                    t(i18n::k::BTN_IGNORE_REGIONS_ON)
                } else {
                    t(i18n::k::BTN_IGNORE_REGIONS)
                };
                let ig_btn = ui
                    .button(ig_label)
                    .small()
                    .tooltip(format!(
                        "{} ({})",
                        t(i18n::k::BTN_IGNORE_REGIONS_TIP),
                        shift_shortcut_label("I")
                    ));
                let ig_clicked = if self.edit_regions {
                    ig_btn.danger().clicked()
                } else {
                    ig_btn.outline().clicked()
                };
                if ig_clicked {
                    self.edit_regions = !self.edit_regions;
                    self.drag_start = None;
                    self.bump_preview();
                }

                if self.edit_regions
                    && !self.ignore_regions.is_empty()
                    && ui
                        .button(t(i18n::k::BTN_IGNORE_CLEAR))
                        .icon(IconName::Trash)
                        .small()
                        .danger()
                        .clicked()
                {
                    self.ignore_regions.clear();
                    let _ = settings::update(|s| {
                        s.ignore_regions.clear();
                        Ok(())
                    });
                    self.status = t(i18n::k::IGNORE_CLEARED).to_string();
                    self.push_toast(t(i18n::k::IGNORE_CLEARED), ToastKind::Info);
                    self.bump_preview();
                }

                ui.spacer();
                ui.text(t(i18n::k::LAYOUT_LABEL)).text_sm().muted();
                if ui
                    .select(&mut self.layout_sel, &layout_opts)
                    .small()
                    .w(140)
                    .disabled(self.formula_sel)
                    .changed()
                {
                    let v = self.layout_sel.clone();
                    if let Err(e) = settings::update(|s| {
                        s.layout = v;
                        Ok(())
                    }) {
                        self.status = format!("❌ 排版设置保存失败: {e}");
                    }
                    // 排版热重排
                    if let Some((raw, kind)) = &self.raw {
                        let ls = ocr_flow::derive_display(raw, *kind, &OcrOpts::from_settings());
                        self.texts = ls.iter().map(|l| l.text.clone()).collect();
                        self.lines = ls;
                    }
                    self.locate = None;
                    self.bump_preview();
                }

                if ui
                    .checkbox(&mut self.formula_sel, t(i18n::k::FORMULA_TOGGLE))
                    .tooltip(t(i18n::k::FORMULA_HINT))
                    .changed()
                {
                    let on = self.formula_sel;
                    let _ = settings::update(|s| {
                        s.formula_mode = on;
                        Ok(())
                    });
                }
            });

            // 状态行（忙碌时带小型 spinner）
            if busy_flag {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.spinner();
                    draw_page_status_line(ui, &self.status);
                });
            } else {
                draw_page_status_line(ui, &self.status);
            }

            // 主工作区：左预览 + 右结果；无图时显示空态
            if let Some(frame_meta) = self.shot_frame.as_ref().map(|f| (f.width, f.height)) {
                ui.row().w_fill().gap(14).children(|ui| {
                    // 左栏：RGBA 预览画布 + 忽略/定位覆盖层
                    ui.card().w(preview_w).p(10).gap(8).children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.badge(format!("{}×{}", frame_meta.0, frame_meta.1));
                            ui.spacer();
                            let box_tip = if self.show_all_boxes {
                                t(i18n::k::PREVIEW_HIDE_BOXES)
                            } else {
                                t(i18n::k::PREVIEW_SHOW_BOXES)
                            };
                            let box_btn = ui
                                .button(box_tip)
                                .icon(if self.show_all_boxes {
                                    IconName::Eye
                                } else {
                                    IconName::EyeOff
                                })
                                .icon_only()
                                .small()
                                .tooltip(box_tip);
                            let box_clicked = if self.show_all_boxes {
                                box_btn.outline().clicked()
                            } else {
                                box_btn.ghost().clicked()
                            };
                            if box_clicked {
                                self.show_all_boxes = !self.show_all_boxes;
                                self.bump_preview();
                            }
                            if ui
                                .button(t(i18n::k::BTN_CLEAR))
                                .icon(IconName::Eraser)
                                .icon_only()
                                .small()
                                .ghost()
                                .disabled(busy_flag)
                                .tooltip(t(i18n::k::BTN_CLEAR))
                                .clicked()
                            {
                                trigger_clear = true;
                            }
                        });

                        let resp = ui
                            .custom_area(TAG_PREVIEW, Sizing::FILL, 380)
                            .revision(self.preview_rev)
                            .track_pointer()
                            .opaque()
                            .response();
                        self.handle_preview_pointer(ui, &resp);

                        let hint = if self.edit_regions {
                            t(i18n::k::IGNORE_EDIT_HINT)
                        } else if self.copied_tag == "crop" {
                            t(i18n::k::SEL_COPIED)
                        } else if self.last_img_rect.w < 1.0 {
                            t(i18n::k::SEL_UNAVAILABLE)
                        } else {
                            t(i18n::k::PREVIEW_CLICK_TIP)
                        };
                        ui.text(hint).text_sm().muted();
                    });

                    // 右栏：识别结果列表（逐行可编辑、搜索筛选、双向定位高亮、复制、导出）
                    ui.card().w_fill().p(12).gap(8).children(|ui| {
                        let count_badge = if self.layout_sel == "multi_col" {
                            if self.lang.starts_with("en") {
                                format!("{} cols", self.texts.len())
                            } else {
                                format!("{} 栏", self.texts.len())
                            }
                        } else if self.lang.starts_with("en") {
                            format!("{} lines", self.texts.len())
                        } else {
                            format!("{} 行", self.texts.len())
                        };
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.heading(t(i18n::k::MAIN_RESULTS_HEAD));
                            ui.badge(count_badge);
                            ui.spacer();
                            if self.copied_tag == "all" {
                                ui.badge(t(i18n::k::BTN_COPIED)).success();
                            }
                            if ui
                                .button(t(i18n::k::BTN_EXPORT_TXT))
                                .icon(IconName::Download)
                                .icon_only()
                                .small()
                                .outline()
                                .disabled(busy_flag || self.texts.is_empty())
                                .tooltip(t(i18n::k::BTN_EXPORT_TXT))
                                .clicked()
                            {
                                trigger_export_txt = true;
                            }
                            if ui
                                .button(t(translate_ui::tr::OCR_BUTTON))
                                .icon(IconName::Globe)
                                .small()
                                .outline()
                                .disabled(busy_flag || self.texts.is_empty())
                                .tooltip(shift_shortcut_label("T"))
                                .clicked()
                            {
                                trigger_send_tr = true;
                            }
                            if ui
                                .button(t(i18n::k::BTN_COPY_ALL))
                                .icon(IconName::Copy)
                                .small()
                                .outline()
                                .disabled(busy_flag || self.texts.is_empty())
                                .tooltip(shift_shortcut_label("C"))
                                .clicked()
                            {
                                trigger_copy_all = true;
                            }
                        });
                        ui.separator();

                        if self.texts.is_empty() {
                            ui.text(t(i18n::k::MAIN_NO_TEXT)).muted();
                        } else {
                            if self.texts.len() >= 4 {
                                let needle_preview = self.result_filter.trim().to_lowercase();
                                let matched_n = if needle_preview.is_empty() {
                                    self.texts.len()
                                } else {
                                    self.texts
                                        .iter()
                                        .filter(|s| s.to_lowercase().contains(&needle_preview))
                                        .count()
                                };
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.text_input(&mut self.result_filter)
                                        .icon(IconName::Search)
                                        .placeholder(t(i18n::k::RESULTS_SEARCH_PH))
                                        .clearable()
                                        .small()
                                        .w_fill();
                                    if !needle_preview.is_empty() {
                                        ui.badge(i18n::filln(
                                            t(i18n::k::RESULTS_MATCH_COUNT),
                                            &[&matched_n, &self.texts.len()],
                                        ));
                                    }
                                });
                            }

                            let needle = self.result_filter.trim().to_lowercase();
                            let visible_indices: Vec<usize> = (0..self.texts.len())
                                .filter(|&idx| {
                                    needle.is_empty()
                                        || self
                                            .texts
                                            .get(idx)
                                            .is_some_and(|s| s.to_lowercase().contains(&needle))
                                })
                                .collect();

                            if visible_indices.is_empty() {
                                ui.text(t(i18n::k::RESULTS_NO_MATCH)).text_sm().muted();
                            } else {
                                let use_scroll = visible_indices.len() > 6;
                                let scroll_h = (visible_indices.len() as f32 * 52.0).clamp(240.0, 420.0);
                                let hl_bg = ui.theme().accent.alpha(0.08);
                                let render_rows = |ui: &mut Ui<'_>,
                                                   texts: &mut [String],
                                                   lines: &[UiLine],
                                                   locate: Option<(usize, [f32; 4])>,
                                                   copied_tag: &str,
                                                   row_locate: &mut Option<(usize, [f32; 4], bool)>,
                                                   row_copy: &mut Option<(usize, String)>| {
                                    for &idx in &visible_indices {
                                        let no = idx + 1;
                                        let score = lines
                                            .get(idx)
                                            .map(|l| l.score.clone())
                                            .unwrap_or_default();
                                        let box_px = lines.get(idx).and_then(|l| l.box_px);
                                        let is_located =
                                            matches!(locate, Some((n, _)) if n == no);
                                        let row_tag = format!("row-{no}");
                                        ui.key(("ocr-row", no), |ui| {
                                            let row_style = if is_located {
                                                ui.row()
                                                    .w_fill()
                                                    .gap(6)
                                                    .p(4)
                                                    .bg(hl_bg)
                                                    .rounded_sm()
                                                    .items_center()
                                            } else {
                                                ui.row().w_fill().gap(6).items_center()
                                            };
                                            row_style.children(|ui| {
                                                let no_btn = ui.button(format!("{no}")).small();
                                                let no_clicked = if is_located {
                                                    no_btn
                                                        .primary()
                                                        .tooltip(t(i18n::k::LOCATE_TIP))
                                                        .clicked()
                                                } else if box_px.is_some() {
                                                    no_btn
                                                        .outline()
                                                        .tooltip(t(i18n::k::LOCATE_TIP))
                                                        .clicked()
                                                } else {
                                                    no_btn.ghost().disabled(true).clicked()
                                                };
                                                if no_clicked {
                                                    if let Some(b) = box_px {
                                                        *row_locate = Some((no, b, is_located));
                                                    }
                                                }
                                                if let Some(text_ref) = texts.get_mut(idx) {
                                                    let rows = text_ref.lines().count().clamp(1, 10) as u32;
                                                    ui.textarea(text_ref).multiline(rows).w_fill();
                                                }
                                                if !score.is_empty() {
                                                    ui.text(score).text_sm().muted();
                                                }
                                                if ui
                                                    .button(t(i18n::k::COPY_ROW_TIP))
                                                    .icon(IconName::Copy)
                                                    .icon_only()
                                                    .small()
                                                    .outline()
                                                    .tooltip(t(i18n::k::COPY_ROW_TIP))
                                                    .clicked()
                                                {
                                                    *row_copy = Some((idx, row_tag.clone()));
                                                }
                                                if copied_tag == row_tag {
                                                    ui.badge(t(i18n::k::BTN_COPIED)).success();
                                                }
                                            });
                                        });
                                    }
                                };

                                if use_scroll {
                                    ui.scroll().w_fill().h(scroll_h).children(|ui| {
                                        ui.column().w_fill().gap(6).children(|ui| {
                                            render_rows(
                                                ui,
                                                &mut self.texts,
                                                &self.lines,
                                                self.locate,
                                                &self.copied_tag,
                                                &mut row_locate,
                                                &mut row_copy,
                                            );
                                        });
                                    });
                                } else {
                                    ui.column().w_fill().gap(6).children(|ui| {
                                        render_rows(
                                            ui,
                                            &mut self.texts,
                                            &self.lines,
                                            self.locate,
                                            &self.copied_tag,
                                            &mut row_locate,
                                            &mut row_copy,
                                        );
                                    });
                                }
                            }

                            ui.separator();
                            let hint_icon_color = ui.theme().muted_foreground;
                            ui.row()
                                .w_fill()
                                .px(10)
                                .py(6)
                                .gap(6)
                                .items_center()
                                .bg_muted()
                                .rounded_sm()
                                .children(|ui| {
                                    ui.icon(IconName::Info)
                                        .size(14)
                                        .text_color(hint_icon_color);
                                    ui.text(t(i18n::k::MAIN_EDITABLE_HINT)).text_sm().muted();
                                });
                        }
                    });
                });
            } else {
                ui.card().w_fill().p(36).gap(8).children(|ui| {
                    ui.empty(t(i18n::k::MAIN_EMPTY_TITLE))
                        .icon(IconName::Camera)
                        .description(t(i18n::k::MAIN_EMPTY_SUB))
                        .children(|ui| {
                            ui.row().gap(8).items_center().children(|ui| {
                                if ui
                                    .button(t(i18n::k::BTN_REGION))
                                    .icon(IconName::Crop)
                                    .primary()
                                    .disabled(busy_flag)
                                    .clicked()
                                {
                                    self.start_capture(Kind::Region);
                                }
                                if ui
                                    .button(t(i18n::k::BTN_PASTE))
                                    .icon(IconName::Clipboard)
                                    .outline()
                                    .disabled(busy_flag)
                                    .clicked()
                                {
                                    self.start_paste_ocr();
                                }
                                if ui
                                    .button(t(i18n::k::BTN_OPEN_IMAGE))
                                    .icon(IconName::Image)
                                    .outline()
                                    .disabled(busy_flag)
                                    .clicked()
                                {
                                    trigger_open_image = true;
                                }
                            });
                        });
                });
            }

            // 历史记录卡片
            if self.shot_frame.is_some() || !self.history.is_empty() {
                self.draw_history_panel(ui);
            }
        });

        // 延迟动作处理
        if let Some((no, b, was_located)) = row_locate {
            self.locate = if was_located { None } else { Some((no, b)) };
            self.bump_preview();
        }
        if let Some((idx, row_tag)) = row_copy {
            if let Some(txt) = self.texts.get(idx).cloned() {
                match copy_text(&txt) {
                    Ok(()) => {
                        self.copied_tag = row_tag;
                        let msg = i18n::ts(&self.lang, i18n::k::TOAST_COPIED).to_string();
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        self.status = i18n::fill(i18n::tt(i18n::k::COPY_FAIL), e);
                        self.push_toast(self.status.clone(), ToastKind::Danger);
                    }
                }
            }
        }
        if trigger_open_image {
            ui.show_file_dialog(
                "main-open-image",
                FileDialog::open_file().filter("Images", &MAIN_IMAGE_EXTS),
            );
        }
        if trigger_export_txt {
            ui.show_file_dialog(
                "main-export-txt",
                FileDialog::save_file()
                    .file_name("rumi_ocr_result.txt")
                    .filter("Text", &["txt"]),
            );
        }
        if trigger_rerun {
            if let Some(frame) = self.shot_frame.clone() {
                let label = i18n::ts(&self.lang, i18n::k::BTN_RERUN_OCR).to_string();
                self.copied_tag.clear();
                self.start_recognize_frame(frame, label);
            }
        }
        if trigger_clear {
            self.clear_current_result();
        }
        if trigger_copy_all {
            let sep = self.results_join_sep();
            self.copy_all_results(sep);
        }
        if trigger_send_tr {
            let sep = self.results_join_sep();
            self.send_results_to_translate(sep);
        }

        // 窗口列表选择对话框（xcap 平台）
        if let Some(bus) = self.bus.clone() {
            picker::draw_window_picker_dialog(
                ui,
                &mut self.win_picker,
                &bus,
                &mut self.busy,
                &mut self.status,
            );
        }

        // 识别页快捷键（置于输入框渲染之后，让聚焦的 textarea/text_input 优先 claim Cmd/Ctrl+V）
        if ui.key_pressed(Key::Escape) {
            if self.drag_start.is_some() {
                self.drag_start = None;
                self.esc_consumed = true;
                self.bump_preview();
            } else if !self.win_picker.open && self.edit_regions {
                self.edit_regions = false;
                self.esc_consumed = true;
                self.bump_preview();
            } else if !self.win_picker.open && self.locate.is_some() {
                self.locate = None;
                self.esc_consumed = true;
                self.bump_preview();
            }
        }
        if !self.busy && !self.win_picker.open && !self.perm_wait.open && !self.shortcuts_help_open {
            if ui.shortcut_pressed(Shortcut::command('v')) {
                self.start_paste_ocr();
            } else if ui.shortcut_pressed(Shortcut::command('o')) {
                ui.show_file_dialog(
                    "main-open-image",
                    FileDialog::open_file().filter("Images", &MAIN_IMAGE_EXTS),
                );
            } else if self.shot_frame.is_some() && ui.shortcut_pressed(Shortcut::command('r')) {
                if let Some(frame) = self.shot_frame.clone() {
                    let label = i18n::ts(&self.lang, i18n::k::BTN_RERUN_OCR).to_string();
                    self.copied_tag.clear();
                    self.start_recognize_frame(frame, label);
                }
            } else if ui.shortcut_pressed(Shortcut::command('s').shift()) {
                self.start_capture(Kind::Region);
            } else if ui.shortcut_pressed(Shortcut::command('f').shift()) {
                self.start_capture(Kind::Full);
            } else if ui.shortcut_pressed(Shortcut::command('i').shift()) {
                self.edit_regions = !self.edit_regions;
                self.drag_start = None;
                self.bump_preview();
            } else if !self.texts.is_empty() && ui.shortcut_pressed(Shortcut::command('c').shift())
            {
                let sep = self.results_join_sep();
                self.copy_all_results(sep);
            } else if !self.texts.is_empty() && ui.shortcut_pressed(Shortcut::command('t').shift())
            {
                let sep = self.results_join_sep();
                self.send_results_to_translate(sep);
            }
        }
    }

    fn handle_preview_pointer(&mut self, ui: &Ui<'_>, resp: &cpui::Response) {
        let (fw, fh) = match self.shot_frame.as_ref() {
            Some(f) => (f.width, f.height),
            None => return,
        };
        let area_rect = resp.rect();
        let img_rect = picker::fit_rect(area_rect, fw, fh);
        if img_rect.w < 1.0 || img_rect.h < 1.0 {
            return;
        }
        self.last_img_rect = img_rect;

        let local_ptr = ui.pointer().map(|(px, py)| {
            (
                (px - img_rect.x).clamp(0.0, img_rect.w),
                (py - img_rect.y).clamp(0.0, img_rect.h),
            )
        });

        if resp.pressed() {
            if let Some(p) = local_ptr {
                if self.drag_start.is_none() {
                    // 编辑态：先命中忽略框右上角的 ✕ 删除角标
                    if self.edit_regions {
                        let abs_x = img_rect.x + p.0;
                        let abs_y = img_rect.y + p.1;
                        if let Some(del_idx) = self.hit_ignore_delete(img_rect, abs_x, abs_y) {
                            self.ignore_regions.remove(del_idx);
                            let v = self.ignore_regions.clone();
                            let _ = settings::update(|s| {
                                s.ignore_regions = v;
                                Ok(())
                            });
                            self.bump_preview();
                            return;
                        }
                    }
                    self.drag_start = Some(p);
                    self.drag_cur = p;
                    self.bump_preview();
                } else if (self.drag_cur.0 - p.0).abs() > 0.5
                    || (self.drag_cur.1 - p.1).abs() > 0.5
                {
                    self.drag_cur = p;
                    self.bump_preview();
                }
            }
        }

        if resp.released() {
            if let Some(start) = self.drag_start.take() {
                let end = local_ptr.unwrap_or(self.drag_cur);
                self.drag_cur = end;
                let (dw, dh) = (img_rect.w as f64, img_rect.h as f64);
                let (x0, y0, x1, y1) = (start.0 as f64, start.1 as f64, end.0 as f64, end.1 as f64);
                if self.edit_regions {
                    if (x1 - x0).abs() >= 4.0 && (y1 - y0).abs() >= 4.0 {
                        let nx0 = ((x0.min(x1) / dw) as f32).clamp(0.0, 1.0);
                        let ny0 = ((y0.min(y1) / dh) as f32).clamp(0.0, 1.0);
                        let nx1 = ((x1.max(x0) / dw) as f32).clamp(0.0, 1.0);
                        let ny1 = ((y1.max(y0) / dh) as f32).clamp(0.0, 1.0);
                        match settings::push_ignore_region(
                            self.ignore_regions.clone(),
                            [nx0, ny0, nx1, ny1],
                        ) {
                            Ok(new) => {
                                let saved = settings::update(|s| {
                                    s.ignore_regions = new.clone();
                                    Ok(())
                                });
                                self.ignore_regions = new;
                                self.status = if saved.is_ok() {
                                    i18n::fill(
                                        i18n::ts(&self.lang, i18n::k::IGNORE_ADDED),
                                        self.ignore_regions.len(),
                                    )
                                } else {
                                    format!("{}忽略区域写盘失败", i18n::tt(i18n::k::ERR_MARK))
                                };
                            }
                            Err(e) => {
                                self.status = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK));
                            }
                        }
                    }
                } else {
                    let sx = fw as f64 / dw;
                    let sy = fh as f64 / dh;
                    if (x1 - x0).abs() < 4.0 && (y1 - y0).abs() < 4.0 {
                        // 单击预览图：反向命中并高亮对应识别框与右侧结果行
                        let ix = (x1 * sx) as f32;
                        let iy = (y1 * sy) as f32;
                        if let Some((no, b)) = hit_line_box(&self.lines, ix, iy) {
                            let same = matches!(self.locate, Some((n, _)) if n == no);
                            self.locate = if same { None } else { Some((no, b)) };
                        } else if self.locate.is_some() {
                            self.locate = None;
                        }
                    } else {
                        let ix0 = ((x0.min(x1) * sx).floor() as i64).clamp(0, fw as i64) as u32;
                        let iy0 = ((y0.min(y1) * sy).floor() as i64).clamp(0, fh as i64) as u32;
                        let ix1 = ((x1.max(x0) * sx).ceil() as i64).clamp(0, fw as i64) as u32;
                        let iy1 = ((y1.max(y0) * sy).ceil() as i64).clamp(0, fh as i64) as u32;
                        if ix1.saturating_sub(ix0) >= 4 && iy1.saturating_sub(iy0) >= 4 {
                            if let (Some(bus), Some(frame)) =
                                (self.bus.clone(), self.shot_frame.clone())
                            {
                                ocr_flow::spawn_crop_to_clipboard(bus, frame, ix0, iy0, ix1, iy1);
                            }
                        }
                    }
                }
                self.bump_preview();
            }
        }
    }

    fn hit_ignore_delete(&self, img_rect: Rect, abs_x: f32, abs_y: f32) -> Option<usize> {
        for (i, r) in self.ignore_regions.iter().enumerate().rev() {
            let x1 = img_rect.x + r[2] * img_rect.w;
            let y0 = img_rect.y + r[1] * img_rect.h;
            let btn = Rect::new((x1 - 18.0).max(img_rect.x), y0, 18.0, 18.0);
            if btn.contains(abs_x, abs_y) {
                return Some(i);
            }
        }
        None
    }

    fn draw_history_panel(&mut self, ui: &mut Ui<'_>) {
        let lang = self.lang.clone();
        let t = |k: &'static str| i18n::ts(&lang, k);
        let now = ocr_flow::now_secs();
        let mut restore_idx: Option<usize> = None;
        let mut copy_idx: Option<usize> = None;
        let mut remove_idx: Option<usize> = None;
        let mut clear_all = false;
        let hist_len = self.history.len();

        ui.card().w_fill().p(12).gap(8).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                if ui
                    .button(t(i18n::k::HIST_TOGGLE_TIP))
                    .icon(if self.hist_expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(t(i18n::k::HIST_TOGGLE_TIP))
                    .clicked()
                {
                    self.hist_expanded = !self.hist_expanded;
                }
                ui.heading(t(i18n::k::HIST_TITLE));
                if hist_len > 0 {
                    ui.badge(hist_len);
                }
                ui.spacer();
                if hist_len > 0 && ui.button(t(i18n::k::HIST_CLEAR)).small().outline().clicked() {
                    clear_all = true;
                }
            });
            if !self.hist_expanded {
                return;
            }
            if self.history.is_empty() {
                ui.text(t(i18n::k::HIST_EMPTY)).text_sm().muted();
            } else {
                if hist_len >= 4 {
                    ui.text_input(&mut self.hist_filter)
                        .icon(IconName::Search)
                        .placeholder(t(i18n::k::HIST_SEARCH_PH))
                        .clearable()
                        .small()
                        .w_fill();
                }
                let needle = self.hist_filter.trim().to_lowercase();
                let filtered: Vec<usize> = self
                    .history
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| {
                        needle.is_empty()
                            || it.summary.to_lowercase().contains(&needle)
                            || it.texts.iter().any(|s| s.to_lowercase().contains(&needle))
                    })
                    .map(|(idx, _)| idx)
                    .collect();

                if filtered.is_empty() {
                    ui.text(t(i18n::k::RESULTS_NO_MATCH)).text_sm().muted();
                } else {
                    let hist_h = (filtered.len() as f32 * 38.0 + 8.0).clamp(44.0, 210.0);
                    ui.scroll().w_fill().h(hist_h).children(|ui| {
                        ui.column().w_fill().gap(4).children(|ui| {
                            for idx in filtered {
                                let it = &self.history[idx];
                                let missing = self.hist_missing.contains(&it.at);
                                let age = ocr_flow::history_age(&lang, it.at, now);
                                ui.key(("hist", it.at, idx), |ui| {
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        if let Some(thumb) = &it.thumb {
                                            ui.image(thumb).size(28, 28);
                                        }
                                        if ui
                                            .button(format!(
                                                "{age} · {} ({})",
                                                it.summary,
                                                i18n::fill(t(i18n::k::HIST_LINES), it.count)
                                            ))
                                            .ghost()
                                            .small()
                                            .disabled(missing)
                                            .tooltip(t(i18n::k::HIST_RESTORE_HINT))
                                            .clicked()
                                        {
                                            restore_idx = Some(idx);
                                        }
                                        ui.spacer();
                                        if missing {
                                            ui.text(t(i18n::k::HIST_MISSING)).text_sm().muted();
                                        }
                                        if ui
                                            .button(t(i18n::k::HIST_COPY_TIP))
                                            .icon(IconName::Copy)
                                            .icon_only()
                                            .small()
                                            .outline()
                                            .disabled(it.texts.is_empty())
                                            .tooltip(t(i18n::k::HIST_COPY_TIP))
                                            .clicked()
                                        {
                                            copy_idx = Some(idx);
                                        }
                                        if ui
                                            .button(t(i18n::k::HIST_DEL_TIP))
                                            .icon(IconName::Trash)
                                            .icon_only()
                                            .small()
                                            .danger()
                                            .tooltip(t(i18n::k::HIST_DEL_TIP))
                                            .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    });
                                });
                            }
                        });
                    });
                }
            }
        });

        if clear_all {
            let paths: Vec<PathBuf> = self
                .history
                .drain(..)
                .filter_map(|it| it.png_path)
                .collect();
            self.hist_missing.clear();
            self.hist_filter.clear();
            self.status = t(i18n::k::HIST_CLEARED).to_string();
            self.push_toast(t(i18n::k::TOAST_CLEARED), ToastKind::Info);
            ocr_flow::spawn_remove_history_files(paths);
            return;
        }
        if let Some(i) = copy_idx {
            if let Some(it) = self.history.get(i) {
                let joined = it.texts.join("\n");
                match copy_text(&joined) {
                    Ok(()) => {
                        let msg = i18n::ts(&self.lang, i18n::k::TOAST_COPIED).to_string();
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        self.status = i18n::fill(i18n::tt(i18n::k::COPY_FAIL), e);
                        self.push_toast(self.status.clone(), ToastKind::Danger);
                    }
                }
            }
            return;
        }
        if let Some(i) = remove_idx {
            if i < self.history.len() {
                let it = self.history.remove(i);
                self.hist_missing.remove(&it.at);
                if let Some(p) = it.png_path {
                    ocr_flow::spawn_remove_history_files(vec![p]);
                }
            }
            return;
        }
        if let Some(i) = restore_idx {
            if let Some(it) = self.history.get(i).cloned() {
                let restored: Vec<UiLine> = it
                    .texts
                    .iter()
                    .cloned()
                    .zip(it.scores.iter().cloned())
                    .map(|(text, score)| UiLine {
                        text,
                        score,
                        box_px: None,
                    })
                    .collect();
                self.lines = restored;
                self.texts = it.texts;
                self.locate = None;
                self.shot_frame = None;
                self.preview_scaled = None;
                self.preview_fallback = it.thumb;
                self.bump_preview();
                self.status = i18n::tt(i18n::k::HIST_RESTORED).to_string();
                match it.png_path {
                    Some(path) => {
                        if let Some(bus) = self.bus.clone() {
                            ocr_flow::spawn_load_history_full(bus, it.at, path);
                        }
                    }
                    None => {
                        self.hist_missing.insert(it.at);
                        self.status = i18n::tt(i18n::k::HIST_MISSING).to_string();
                    }
                }
            }
        }
    }

    fn draw_settings_page(&mut self, ui: &mut Ui<'_>) {
        // 消费日志导出文件对话框结果
        if let Some(paths) = ui.file_dialog_result("export-log") {
            if let Some(path) = paths.first() {
                match logger::export_to(path) {
                    Ok(()) => {
                        self.settings_status =
                            i18n::fill(i18n::tt(i18n::k::SET_LOG_EXPORTED), path.display());
                    }
                    Err(e) => {
                        self.settings_status =
                            i18n::fill(i18n::tt(i18n::k::SET_LOG_EXPORT_FAIL), e);
                    }
                }
            }
        }

        let lang = self.lang.clone();
        let t = |k: &'static str| i18n::ts(&lang, k);
        let cfg_path = settings::config_path().display().to_string();
        let log_path_str = logger::log_path().display().to_string();
        let load_warn = settings::load_warning();
        let pid = plugins_ui::active_worker_pid();

        let (eng_title, eng_sub, eng_tone) = if self.engine_text.starts_with("plugin:") {
            match pid {
                Some(p) => (
                    self.engine_text.clone(),
                    i18n::fill(i18n::tt(i18n::k::ENGINE_RUNNING), p),
                    StatusTone::Ok,
                ),
                None => (
                    self.engine_text.clone(),
                    i18n::tt(i18n::k::ENGINE_CONFIGURED).to_string(),
                    StatusTone::Warn,
                ),
            }
        } else {
            let (tone, sub) = match &self.engine_st {
                EngineState::Ready => (StatusTone::Ok, i18n::tt(i18n::k::ENG_READY).to_string()),
                EngineState::Init => (
                    StatusTone::Warn,
                    i18n::tt(i18n::k::ENG_CARD_INIT).to_string(),
                ),
                EngineState::Busy => (StatusTone::Warn, i18n::tt(i18n::k::ENG_BUSY).to_string()),
                EngineState::Error(e) => {
                    (StatusTone::Bad, i18n::fill(i18n::tt(i18n::k::ENG_ERROR), e))
                }
            };
            ("native".to_string(), sub, tone)
        };

        let lang_opts = [
            ("zh_CN".to_string(), "简体中文 (zh_CN)"),
            ("en_US".to_string(), "English (en_US)"),
            ("zh_TW".to_string(), "繁體中文 (zh_TW)"),
            ("ja_JP".to_string(), "日本語 (ja_JP)"),
        ];
        let theme_opts = [
            ("dark".to_string(), t(i18n::k::SET_THEME_DARK)),
            ("light".to_string(), t(i18n::k::SET_THEME_LIGHT)),
        ];
        let picker_opts = [
            ("auto".to_string(), t(i18n::k::SET_PICKER_AUTO)),
            ("native".to_string(), t(i18n::k::SET_PICKER_NATIVE)),
            ("builtin".to_string(), t(i18n::k::SET_PICKER_BUILTIN)),
        ];
        let close_opts = [
            ("tray".to_string(), t(i18n::k::SET_CLOSE_TRAY)),
            ("quit".to_string(), t(i18n::k::SET_CLOSE_QUIT)),
        ];
        let is_dirty = self.form.is_dirty();
        let mut trigger_save = false;

        ui.column().w_fill().gap(12).children(|ui| {
            // 页头 + 未保存标记 + 快速保存
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                ui.title(t(i18n::k::PAGE_SETTINGS));
                if is_dirty {
                    ui.badge(t(i18n::k::SET_UNSAVED)).warning();
                }
                ui.spacer();
                ui.text(i18n::fill(t(i18n::k::SET_CONFIG_FILE), cfg_path))
                    .text_sm()
                    .muted()
                    .truncate();
                if ui
                    .button(t(i18n::k::SET_SAVE))
                    .icon(IconName::Save)
                    .primary()
                    .small()
                    .tooltip(shortcut_label("S"))
                    .clicked()
                {
                    trigger_save = true;
                }
            });

            // 卡片 1：引擎状态卡
            ui.card().w_fill().p(14).gap(8).children(|ui| {
                ui.row().w_fill().gap(10).items_center().children(|ui| {
                    let b = ui.badge(match eng_tone {
                        StatusTone::Ok => t(i18n::k::SET_ENG_OK),
                        StatusTone::Warn => t(i18n::k::SET_ENG_WARN),
                        StatusTone::Bad => t(i18n::k::SET_ENG_BAD),
                    });
                    match eng_tone {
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
                    ui.column().gap(2).children(|ui| {
                        ui.text(format!("{} · {eng_title}", t(i18n::k::SET_ENGINE)))
                            .font_semibold();
                        ui.text(eng_sub).text_sm().muted();
                    });
                    ui.spacer();
                    if ui
                        .button(t(i18n::k::SET_MANAGE_ENGINE))
                        .small()
                        .outline()
                        .clicked()
                    {
                        self.tab = TAB_PLUGINS;
                        if let Some(bus) = &self.bus {
                            self.plugins
                                .request_load_if_needed(bus, &mut self.page_status);
                        }
                    }
                });
            });

            draw_page_status_line(ui, &self.settings_status);
            if let Some(w) = load_warn {
                let warn_color = ui.theme().warning;
                ui.text(w).text_sm().text_color(warn_color);
            }

            // 卡片 2：常规、热键与截图（下拉/开关即改即存，文本框由保存按钮校验提交）
            ui.card().w_fill().p(14).gap(10).children(|ui| {
                ui.heading(t(i18n::k::SET_SEC_GENERAL));
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(i18n::k::SET_HOTKEY)).w(160);
                    ui.text_input(&mut self.form.hotkey).w(220);
                    ui.text(i18n::fill(t(i18n::k::SET_HOTKEY_HINT), &self.hotkey_hint))
                        .text_sm()
                        .muted();
                });

                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(i18n::k::SET_PORT)).w(160);
                    ui.text_input(&mut self.form.port).w(220);
                    ui.text(t(i18n::k::SET_PORT_HINT)).text_sm().muted();
                });

                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(i18n::k::SET_LANG)).w(160);
                    ui.select(&mut self.form.lang, &lang_opts).w(220);
                    ui.text(t(i18n::k::SET_LANG_HINT)).text_sm().muted();
                });

                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(i18n::k::SET_THEME)).w(160);
                    if ui
                        .select(&mut self.form.theme, &theme_opts)
                        .w(220)
                        .changed()
                    {
                        let v = self.form.theme.clone();
                        let _ = settings::update(|s| {
                            s.theme = v.clone();
                            Ok(())
                        });
                        self.theme = v.clone();
                        ui.set_appearance(appearance_from_theme(&v));
                        let msg = if v == "light" {
                            t(i18n::k::TOAST_THEME_LIGHT)
                        } else {
                            t(i18n::k::TOAST_THEME_DARK)
                        };
                        self.push_toast(msg, ToastKind::Info);
                    }
                });

                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(i18n::k::SET_PICKER)).w(160);
                    if ui
                        .select(&mut self.form.picker_mode, &picker_opts)
                        .w(220)
                        .changed()
                    {
                        let v = self.form.picker_mode.clone();
                        let _ = settings::update(|s| {
                            s.picker_mode = v;
                            Ok(())
                        });
                        self.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                    }
                    ui.text(t(i18n::k::SET_PICKER_HINT)).text_sm().muted();
                });

                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(i18n::k::SET_CLOSE_ACTION)).w(160);
                    if ui
                        .select(&mut self.form.close_action, &close_opts)
                        .w(220)
                        .changed()
                    {
                        let to_tray = self.form.close_action == "tray";
                        self.close_to_tray = to_tray;
                        let _ = settings::update(|s| {
                            s.close_to_tray = to_tray;
                            Ok(())
                        });
                        self.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                    }
                    ui.text(t(i18n::k::SET_CLOSE_HINT)).text_sm().muted();
                });

                ui.separator();
                ui.flow().w_fill().gap(18).children(|ui| {
                    if ui
                        .switch(&mut self.form.notify, t(i18n::k::SET_NOTIFY))
                        .tooltip(t(i18n::k::SET_NOTIFY_HINT))
                        .changed()
                    {
                        let on = self.form.notify;
                        let _ = settings::update(|s| {
                            s.notify = on;
                            Ok(())
                        });
                        self.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                    }
                    if ui
                        .switch(&mut self.form.sound, t(i18n::k::SET_SOUND))
                        .tooltip(t(i18n::k::SET_SOUND_HINT))
                        .changed()
                    {
                        let on = self.form.sound;
                        let _ = settings::update(|s| {
                            s.sound = on;
                            Ok(())
                        });
                        self.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                    }
                    if ui
                        .switch(
                            &mut self.form.hide_on_capture,
                            t(i18n::k::SET_HIDE_ON_CAPTURE),
                        )
                        .tooltip(t(i18n::k::SET_HIDE_ON_CAPTURE_HINT))
                        .changed()
                    {
                        let on = self.form.hide_on_capture;
                        let _ = settings::update(|s| {
                            s.hide_on_capture = on;
                            Ok(())
                        });
                        self.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                    }
                });

                ui.separator();
                ui.text(t(i18n::k::SET_SEC_FILTER)).font_semibold().text_sm();
                ui.textarea(&mut self.form.ignore_text)
                    .placeholder("https?://  |  ^水印$")
                    .multiline(4)
                    .w_fill();
                ui.text(t(i18n::k::SET_IGNORE_HINT)).text_sm().muted();
            });

            // 卡片 3：翻译引擎与镜像
            ui.card().w_fill().p(14).gap(10).children(|ui| {
                ui.heading(t(i18n::k::SET_SEC_TRANSLATE));
                let tr_engine_opts = [
                    ("offline".to_string(), t(translate_ui::tr::ENGINE_OFFLINE).to_string()),
                    ("google".to_string(), t(translate_ui::tr::ENGINE_GOOGLE).to_string()),
                    ("microsoft".to_string(), t(translate_ui::tr::ENGINE_MICROSOFT).to_string()),
                    ("deepl".to_string(), t(translate_ui::tr::ENGINE_DEEPL).to_string()),
                    ("deeplx".to_string(), t(translate_ui::tr::ENGINE_DEEPLX).to_string()),
                    ("openai".to_string(), t(translate_ui::tr::ENGINE_OPENAI).to_string()),
                ];
                let tr_compute_opts = [
                    ("int8".to_string(), t(translate_ui::tr::SET_COMPUTE_INT8).to_string()),
                    ("float32".to_string(), t(translate_ui::tr::SET_COMPUTE_FLOAT32).to_string()),
                ];
                let tr_layout_opts = [
                    ("inline".to_string(), t(translate_ui::tr::SET_LAYOUT_INLINE).to_string()),
                    ("page".to_string(), t(translate_ui::tr::SET_LAYOUT_PAGE).to_string()),
                    ("only".to_string(), t(translate_ui::tr::SET_LAYOUT_ONLY).to_string()),
                ];
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_ENGINE)).w(160);
                    ui.select(&mut self.form.tr_engine, &tr_engine_opts).w(220);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_COMPUTE)).w(160);
                    ui.select(&mut self.form.tr_compute, &tr_compute_opts).w(220);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_LAYOUT)).w(160);
                    ui.select(&mut self.form.tr_doc_layout, &tr_layout_opts).w(220);
                });
                ui.flow().w_fill().gap(18).children(|ui| {
                    ui.switch(&mut self.form.tr_polish, t(translate_ui::tr::SET_POLISH));
                    ui.switch(&mut self.form.tr_auto_ocr, t(translate_ui::tr::SET_AUTO_OCR));
                });

                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_DEEPL_KEY)).w(160);
                    ui.text_input(&mut self.form.tr_deepl_key)
                        .password()
                        .revealable()
                        .w(280);
                    ui.checkbox(&mut self.form.tr_deepl_pro, t(translate_ui::tr::SET_DEEPL_PRO));
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_DEEPLX_URL)).w(160);
                    ui.text_input(&mut self.form.tr_deeplx_url).w(320);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_OPENAI_BASE)).w(160);
                    ui.text_input(&mut self.form.tr_openai_base).w(320);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_OPENAI_KEY)).w(160);
                    ui.text_input(&mut self.form.tr_openai_key)
                        .password()
                        .revealable()
                        .w(320);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_OPENAI_MODEL)).w(160);
                    ui.text_input(&mut self.form.tr_openai_model).w(220);
                });
                ui.text(t(translate_ui::tr::SET_GLOSSARY)).font_semibold().text_sm();
                ui.textarea(&mut self.form.tr_glossary)
                    .placeholder(t(translate_ui::tr::SET_GLOSSARY_PH))
                    .multiline(3)
                    .w_fill();
                ui.text(t(translate_ui::tr::SET_MIRROR)).font_semibold().text_sm();
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_MIRROR_ARGOS)).w(160);
                    ui.text_input(&mut self.form.tr_mirror_argos)
                        .placeholder(t(translate_ui::tr::SET_MIRROR_PH))
                        .w(320);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_MIRROR_HF)).w(160);
                    ui.text_input(&mut self.form.tr_mirror_hf)
                        .placeholder(t(translate_ui::tr::SET_MIRROR_PH))
                        .w(320);
                });
                ui.row().w_fill().gap(12).items_center().children(|ui| {
                    ui.text(t(translate_ui::tr::SET_MIRROR_GITHUB)).w(160);
                    ui.text_input(&mut self.form.tr_mirror_github)
                        .placeholder(t(translate_ui::tr::SET_MIRROR_PH))
                        .w(320);
                });

                ui.row().gap(8).children(|ui| {
                    if ui
                        .button(t(i18n::k::SET_SAVE))
                        .icon(IconName::Save)
                        .primary()
                        .tooltip(shortcut_label("S"))
                        .clicked()
                    {
                        trigger_save = true;
                    }
                    if ui.button(t(i18n::k::SET_EFFECT)).outline().clicked() {
                        self.settings_status = i18n::tt(i18n::k::SET_EFFECT_TIP).to_string();
                    }
                });
            });

            // 卡片 4：运行日志（折叠置于底部）
            ui.card().w_fill().p(14).gap(10).children(|ui| {
                ui.row().w_fill().gap(10).items_center().children(|ui| {
                    ui.column().gap(2).children(|ui| {
                        ui.heading(t(i18n::k::SET_LOG_TITLE));
                        ui.text(t(i18n::k::SET_LOG_HINT)).text_sm().muted();
                    });
                    ui.spacer();
                    let view_lbl = if self.form.log_show {
                        t(i18n::k::SET_LOG_HIDE)
                    } else {
                        t(i18n::k::SET_LOG_VIEW)
                    };
                    if ui.button(view_lbl).small().outline().clicked() {
                        if self.form.log_show {
                            self.form.log_show = false;
                        } else {
                            self.form.log_text = logger::tail(64 * 1024);
                            if self.form.log_text.is_empty() {
                                self.form.log_text = t(i18n::k::SET_LOG_EMPTY).to_string();
                            }
                            self.form.log_show = true;
                        }
                    }
                    if ui
                        .button(t(i18n::k::SET_LOG_COPY))
                        .icon(IconName::Copy)
                        .small()
                        .outline()
                        .clicked()
                    {
                        match copy_text(&logger::read_all()) {
                            Ok(()) => {
                                self.settings_status = i18n::tt(i18n::k::SET_LOG_COPIED).to_string();
                                self.push_toast(t(i18n::k::TOAST_COPIED), ToastKind::Success);
                            }
                            Err(e) => {
                                self.settings_status =
                                    i18n::fill(i18n::tt(i18n::k::SET_LOG_EXPORT_FAIL), e);
                            }
                        }
                    }
                    if ui
                        .button(t(i18n::k::SET_LOG_EXPORT))
                        .icon(IconName::Download)
                        .small()
                        .outline()
                        .clicked()
                    {
                        ui.show_file_dialog(
                            "export-log",
                            FileDialog::save_file().file_name("rumi-log.txt"),
                        );
                    }
                });
                if self.form.log_show {
                    ui.textarea(&mut self.form.log_text)
                        .read_only()
                        .mono()
                        .multiline(10)
                        .w_fill();
                    ui.text(i18n::fill(t(i18n::k::SET_LOG_FILE), log_path_str))
                        .text_sm()
                        .muted();
                }
            });
        });
        if trigger_save
            || (!self.win_picker.open
                && !self.perm_wait.open
                && !self.shortcuts_help_open
                && ui.shortcut_pressed(Shortcut::command('s')))
        {
            self.save_settings_form(ui);
        }
    }

    fn save_settings_form(&mut self, ui: &mut Ui<'_>) {
        let hotkey_v = self.form.hotkey.clone();
        let port_v = self.form.port.clone();
        let lang_v = self.form.lang.clone();
        let theme_v = self.form.theme.clone();
        let picker_v = self.form.picker_mode.clone();
        let notify_v = self.form.notify;
        let sound_v = self.form.sound;
        let old_lang = settings::get().lang;
        let ignore_rules = settings::parse_ignore_textarea(&self.form.ignore_text);
        let bad = settings::bad_ignore_rules(&ignore_rules);

        let Ok(port_n) = port_v.trim().parse::<u16>() else {
            self.settings_status = i18n::tt(i18n::k::SET_ERR_PORT_NUM).to_string();
            return;
        };
        if port_n == 0 {
            self.settings_status = i18n::tt(i18n::k::SET_ERR_PORT_RANGE).to_string();
            return;
        }
        if let Err(e) = hotkey::validate(hotkey_v.trim()) {
            self.settings_status = i18n::fill(i18n::tt(i18n::k::SET_ERR_HOTKEY), e);
            return;
        }

        let res = settings::update(|st| {
            let _ = apply_settings_form(
                st,
                &hotkey_v,
                port_n,
                &lang_v,
                &theme_v,
                ignore_rules.clone(),
                notify_v,
                sound_v,
                &picker_v,
            );
            st.hide_on_capture = self.form.hide_on_capture;
            st.translate.engine = self.form.tr_engine.clone();
            st.translate.compute = self.form.tr_compute.clone();
            st.translate.polish = self.form.tr_polish;
            st.translate.auto_ocr = self.form.tr_auto_ocr;
            st.translate.doc_layout = self.form.tr_doc_layout.clone();
            st.translate.deepl_api_key = self.form.tr_deepl_key.clone();
            st.translate.deepl_pro = self.form.tr_deepl_pro;
            st.translate.deeplx_url = self.form.tr_deeplx_url.clone();
            st.translate.openai_base_url = self.form.tr_openai_base.clone();
            st.translate.openai_api_key = self.form.tr_openai_key.clone();
            st.translate.openai_model = self.form.tr_openai_model.clone();
            st.translate.glossary = self.form.tr_glossary.clone();
            st.translate.mirror_argos = self.form.tr_mirror_argos.clone();
            st.translate.mirror_hf = self.form.tr_mirror_hf.clone();
            st.translate.mirror_github = self.form.tr_mirror_github.clone();
            Ok(())
        });

        if res.is_ok() {
            self.translate.sync_from_settings(&settings::get().translate);
        }

        match res {
            Ok(()) => {
                self.theme = theme_v.clone();
                ui.set_appearance(appearance_from_theme(&theme_v));

                let new_hk = hotkey_v.trim().to_string();
                if new_hk != self.hotkey_hint {
                    self.hotkey_hint = new_hk.clone();
                    if let Some(mgr) = &mut self.hotkeys {
                        mgr.rebind(&new_hk);
                    }
                }

                i18n::set_lang(&lang_v);
                self.lang = lang_v.clone();
                self.refresh_tray();

                self.settings_status = if bad.is_empty() {
                    let msg = i18n::tt(i18n::k::SET_SAVED).to_string();
                    self.push_toast(i18n::ts(&self.lang, i18n::k::TOAST_SAVED), ToastKind::Success);
                    msg
                } else {
                    let msg = i18n::filln(
                        i18n::tt(i18n::k::SET_BAD_REGEX),
                        &[&bad.len(), &format!("{bad:?}")],
                    );
                    self.push_toast(msg.clone(), ToastKind::Warning);
                    msg
                };

                if lang_v != old_lang {
                    if let Some(bus) = self.bus.clone() {
                        let lang_for_worker = lang_v.clone();
                        bus.spawn(move |bus| {
                            let result = plugins_ui::respawn_for_lang(&lang_for_worker);
                            bus.send(AppMsg::WorkerLangRespawned {
                                lang: lang_for_worker,
                                result,
                            });
                        });
                    }
                }
            }
            Err(e) => {
                self.settings_status = format!("{}{e}", i18n::tt(i18n::k::ERR_MARK));
            }
        }
    }

    fn draw_footer(&self, ui: &mut Ui<'_>) {
        ui.separator();
        ui.row().w_fill().px(14).py(6).gap(10).bg_muted().children(|ui| {
            ui.text(i18n::filln(
                i18n::tt(i18n::k::FOOTER_BACKEND),
                &[&self.backend, &self.caps_text, &self.session],
            ))
            .text_sm()
            .muted();
            if self.hotkey_paused {
                ui.badge(i18n::tt(i18n::k::FOOTER_PAUSED)).warning();
            }
            ui.spacer();
            if let Some(mgr) = &self.hotkeys {
                let (tone, msg) = mgr.status();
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
}

impl App for RumiApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // 独立全屏冻结帧选择器窗口
        if ui.window() == picker::picker_window() {
            if ui.shortcut_pressed(close_window_shortcut(cfg!(target_os = "macos"))) {
                ocr_flow::picker_frame_clear();
                self.picker_state.reset(None);
                self.picker_window_open = false;
                self.busy = false;
                self.status = i18n::tt(i18n::k::PICKER_CANCEL).to_string();
                self.request_open_main(None);
                ui.close_window();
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

        // 全局窗口与导航快捷键（退出 / 关闭 / macOS 最小化 / 快捷键一览 / Cmd+Ctrl+1..5 与 , 切页）
        let quit_shortcut_pressed = ui.shortcut_pressed(Shortcut::command('q'));
        let close_shortcut_pressed = ui.shortcut_pressed(close_window_shortcut(cfg!(target_os = "macos")));
        let minimize_shortcut_pressed =
            cfg!(target_os = "macos") && ui.shortcut_pressed(Shortcut::command('m'));
        if quit_shortcut_pressed {
            save_window_state(self.last_normal_size);
            self.should_quit = true;
            logger::info("window", "[window] 退出快捷键 → 退出程序".into());
            ui.close_window();
            return;
        }
        if !modal_was_open && ui.shortcut_pressed(Shortcut::command('/')) {
            self.shortcuts_help_open = true;
            self.need_open_shortcuts_dialog = true;
        }
        if !modal_was_open {
            for ch in ['1', '2', '3', '4', '5', ','] {
                if ui.shortcut_pressed(Shortcut::command(ch)) {
                    if let Some(target_tab) = tab_shortcut_target(ch) {
                        if self.tab != target_tab {
                            self.tab = target_tab;
                            if target_tab == TAB_TRANSLATE {
                                if let Some(bus) = &self.bus {
                                    self.translate.request_refresh_if_needed(bus);
                                }
                            } else if target_tab == TAB_PLUGINS {
                                if let Some(bus) = &self.bus {
                                    self.plugins
                                        .request_load_if_needed(bus, &mut self.page_status);
                                }
                            }
                        }
                    }
                }
            }
        }
        if minimize_shortcut_pressed {
            ui.minimize_window();
        } else if close_shortcut_pressed {
            self.hidden_to_tray = false;
            save_window_state(self.last_normal_size);
            if resolve_close_shortcut_should_quit(settings::get().close_to_tray, self.tray.is_some())
            {
                logger::info("window", "[window] 关闭快捷键 → 退出程序".into());
                self.should_quit = true;
            } else {
                logger::info("window", "[window] 关闭快捷键 → 隐藏到托盘".into());
            }
            ui.close_window();
        } else if resolve_main_escape(
            ui.key_pressed(Key::Escape),
            self.esc_consumed,
            modal_was_open,
            self.tray.is_some(),
            self.picker_window_open,
        ) {
            save_window_state(self.last_normal_size);
            self.hidden_to_tray = true;
            logger::info("window", "[window] Esc → 隐藏到托盘".into());
            ui.close_window();
        }
    }

    fn paint(&mut self, tag: u32, frame: &mut PaintFrame<'_>, rect: Rect) {
        if tag == picker::TAG_PICKER {
            picker::paint_picker(&mut self.picker_state, frame, rect);
            return;
        }
        if tag != TAG_PREVIEW {
            return;
        }
        frame.within(rect, |frame| {
            let Some(img) = &self.shot_frame else {
                if let Some(fb) = &self.preview_fallback {
                    let (fw, fh) = fb.size();
                    let img_rect = picker::fit_rect(rect, fw, fh);
                    if img_rect.w >= 1.0 && img_rect.h >= 1.0 {
                        frame.rect(img_rect, Color::hex(0xffffff));
                        frame.pixels_scaled(img_rect, fw, fh, fb.rgba(), img_rect);
                    }
                }
                return;
            };
            let img_rect = picker::fit_rect(rect, img.width, img.height);
            if img_rect.w < 1.0 || img_rect.h < 1.0 {
                return;
            }
            // 白色衬底（保证透明 PNG 与二维码可读可扫）
            frame.rect(img_rect, Color::hex(0xffffff));
            let dst_w = (img_rect.w * 2.0).round().max(1.0) as u32;
            let dst_h = (img_rect.h * 2.0).round().max(1.0) as u32;
            if img.width > dst_w || img.height > dst_h {
                let valid = self
                    .preview_scaled
                    .as_ref()
                    .is_some_and(|(g, cw, ch, _)| {
                        *g == self.shot_frame_gen && *cw == dst_w && *ch == dst_h
                    });
                if !valid {
                    if let Some(view) = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
                        img.width,
                        img.height,
                        &img.rgba,
                    ) {
                        let resized = image::imageops::resize(
                            &view,
                            dst_w,
                            dst_h,
                            image::imageops::FilterType::Triangle,
                        );
                        self.preview_scaled =
                            Some((self.shot_frame_gen, dst_w, dst_h, resized.into_raw()));
                    }
                }
                if let Some((_, cw, ch, buf)) = &self.preview_scaled {
                    frame.pixels_scaled(img_rect, *cw, *ch, buf, img_rect);
                } else {
                    frame.pixels_scaled(img_rect, img.width, img.height, &img.rgba, img_rect);
                }
            } else {
                frame.pixels_scaled(img_rect, img.width, img.height, &img.rgba, img_rect);
            }

            // 忽略区域覆盖层
            for r in &self.ignore_regions {
                let bx = img_rect.x + r[0] * img_rect.w;
                let by = img_rect.y + r[1] * img_rect.h;
                let bw = ((r[2] - r[0]).max(0.0) * img_rect.w).max(2.0);
                let bh = ((r[3] - r[1]).max(0.0) * img_rect.h).max(2.0);
                let ir = Rect::new(bx, by, bw, bh);
                if self.edit_regions {
                    frame.rect(ir, Color::hex(0xcc3d31).alpha(0.22));
                    picker::draw_rect_border(frame, ir, 2.0, Color::hex(0xcc3d31));
                    let del = Rect::new((ir.right() - 18.0).max(img_rect.x), ir.y, 18.0, 18.0);
                    frame.rect(del, Color::hex(0xcc3d31));
                    frame.rect(
                        Rect::new(del.x + 4.0, del.y + 8.0, 10.0, 2.0),
                        Color::hex(0xffffff),
                    );
                } else {
                    picker::draw_rect_border(frame, ir, 1.0, Color::hex(0xcc3d31).alpha(0.65));
                }
            }

            // 全部识别框淡色轮廓（开启时便于点击反向定位）
            if self.show_all_boxes {
                let sx = img_rect.w / img.width.max(1) as f32;
                let sy = img_rect.h / img.height.max(1) as f32;
                let outline = Color::hex(0x3f5be0).alpha(0.32);
                for (idx, line) in self.lines.iter().enumerate() {
                    if let Some(b) = line.box_px {
                        let is_sel = matches!(self.locate, Some((n, _)) if n == idx + 1);
                        if !is_sel {
                            let lr = Rect::new(
                                img_rect.x + b[0] * sx,
                                img_rect.y + b[1] * sy,
                                ((b[2] - b[0]).max(1.0) * sx).max(2.0),
                                ((b[3] - b[1]).max(1.0) * sy).max(2.0),
                            );
                            picker::draw_rect_border(frame, lr, 1.0, outline);
                        }
                    }
                }
            }

            // 文字定位高亮框
            if let Some((_, b)) = self.locate {
                let sx = img_rect.w / img.width.max(1) as f32;
                let sy = img_rect.h / img.height.max(1) as f32;
                let lr = Rect::new(
                    img_rect.x + b[0] * sx,
                    img_rect.y + b[1] * sy,
                    ((b[2] - b[0]).max(1.0) * sx).max(3.0),
                    ((b[3] - b[1]).max(1.0) * sy).max(3.0),
                );
                frame.rect(lr, Color::hex(0x3f5be0).alpha(0.20));
                picker::draw_rect_border(frame, lr, 2.0, Color::hex(0x3f5be0));
            }

            // 拖拽中选区
            if let Some(start) = self.drag_start {
                let x = img_rect.x + start.0.min(self.drag_cur.0);
                let y = img_rect.y + start.1.min(self.drag_cur.1);
                let w = (self.drag_cur.0 - start.0).abs();
                let h = (self.drag_cur.1 - start.1).abs();
                let sel = Rect::new(x, y, w, h);
                if sel.w > 0.5 && sel.h > 0.5 {
                    let color = if self.edit_regions {
                        Color::hex(0xcc3d31)
                    } else {
                        Color::hex(0x3f5be0)
                    };
                    frame.rect(sel, color.alpha(0.20));
                    picker::draw_rect_border(frame, sel, 2.0, color);
                }
            }
        });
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
            self.hidden_to_tray = false;
            save_window_state(self.last_normal_size);
            if !settings::get().close_to_tray {
                logger::info("window", "[window] 关闭请求 → 退出程序".into());
                self.should_quit = true;
            }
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
            match Notifications::new("Rumi OCR", app.waker()) {
                Ok(n) => self.notifications = Some(n),
                Err(e) => logger::err("notify", format!("[notify] 初始化失败: {e}")),
            }
        }
        if !self.startup_dispatched {
            self.startup_dispatched = true;
            if let Some(bus) = self.bus.clone() {
                ocr_flow::spawn_probe_capturer(bus.clone());
                ocr_flow::spawn_warmup_native(bus.clone());
                if settings::get().formula_mode {
                    let warming = i18n::tt(i18n::k::STA_FORMULA_WARMING).to_string();
                    self.status = warming.clone();
                    ocr_flow::spawn_warmup_formula(bus, warming);
                }
            }
        }

        // 单实例二次启动唤窗
        let activations: Vec<Option<String>> = self
            .instance
            .iter()
            .flat_map(SingleInstance::activations)
            .map(|act| act.activation_token().map(ToOwned::to_owned))
            .collect();
        for token in activations {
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

        // 统一重开主窗口（避开退出态；Wayland 经 close→reopen 将已存在窗口置顶）
        if self.reopen_main_after_close && !self.should_quit {
            self.reopen_main_after_close = false;
            self.reopen_main = true;
            app.close_window(Window::MAIN);
            app.waker().wake();
        } else if self.reopen_main && !self.should_quit {
            self.reopen_main = false;
            self.hidden_to_tray = false;
            let token = self.reopen_main_token.take();
            app.open_window(Window::MAIN, self.main_window_options());
            app.focus_window_with_token(Window::MAIN, token.as_deref());
        }

        // 退出与 Wayland 安全后台常驻判定
        if self.should_quit {
            self.cancel_perm_wait();
            plugins_ui::drop_worker();
            app.quit();
        } else if app.windows().is_empty()
            && !self.picker_capturing
            && !self.native_capture_hidden
            && !self.reopen_main
            && !self.reopen_main_after_close
            && !(self.hidden_to_tray && self.tray.is_some())
            && (!settings::get().close_to_tray || self.tray.is_none())
        {
            plugins_ui::drop_worker();
            app.quit();
        }
    }
}

/// 判断当前窗口尺寸是否应记录为普通态逻辑尺寸（过滤最大化及 macOS 原生全屏尺寸）。
fn should_remember_normal_size(
    sz: (f32, f32),
    maximized: bool,
    monitor_bounds: Option<Rect>,
) -> bool {
    if maximized || sz.0 < 300.0 || sz.1 < 200.0 {
        return false;
    }
    if let Some(b) = monitor_bounds {
        if b.w >= 300.0 && b.h >= 200.0 && sz.0 >= b.w - 2.0 && sz.1 >= b.h - 2.0 {
            return false;
        }
    }
    true
}

/// 平台主修饰键展示文本（macOS 为 ⌘，其余为 Ctrl+）。
pub fn shortcut_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// 平台主修饰键 + Shift 展示文本（macOS 为 ⌘⇧，其余为 Ctrl+Shift+）。
pub fn shift_shortcut_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘⇧{key}")
    } else {
        format!("Ctrl+Shift+{key}")
    }
}

/// 平台回车快捷键展示文本（macOS 为 ⌘↵，其余为 Ctrl+Enter）。
pub fn enter_shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘↵"
    } else {
        "Ctrl+Enter"
    }
}

/// Cmd/Ctrl + 1..5 与 `,` 映射为侧栏对应 Tab。
fn tab_shortcut_target(ch: char) -> Option<usize> {
    match ch {
        '1' => Some(TAB_MAIN),
        '2' => Some(TAB_BATCH),
        '3' => Some(TAB_TRANSLATE),
        '4' => Some(TAB_PLUGINS),
        '5' | ',' => Some(TAB_SETTINGS),
        _ => None,
    }
}

/// 平台关闭窗口快捷键：macOS 为 Command+W，Linux / Windows 为 Alt+F4。
fn close_window_shortcut(is_macos: bool) -> Shortcut {
    if is_macos {
        Shortcut::command('w')
    } else {
        Shortcut::new(Key::F4).alt()
    }
}

/// 关闭快捷键触发时是否直接退出（遵循 close_to_tray 设置与托盘可用性）。
fn resolve_close_shortcut_should_quit(close_to_tray: bool, has_tray: bool) -> bool {
    !close_to_tray || !has_tray
}

/// 判断主窗口未消费的 Esc 是否应触发隐藏到托盘。
fn resolve_main_escape(
    esc_pressed: bool,
    esc_consumed: bool,
    win_picker_was_open: bool,
    has_tray: bool,
    picker_open: bool,
) -> bool {
    esc_pressed && !esc_consumed && !win_picker_was_open && has_tray && !picker_open
}

fn main() -> Result<(), cpui::Error> {
    let _ = settings::init();
    if settings::get().translate.compute == "float32" {
        rumi_translate::engine::configure_shared(rumi_translate::Compute::Float32);
    }
    logger::init();
    i18n::set_lang(&settings::get().lang);

    let hist_dir = ocr_flow::history_dir();
    let _ = std::fs::create_dir_all(&hist_dir);
    ocr_flow::prune_history_dir(&hist_dir, ocr_flow::HISTORY_CAP);

    let instance = match SingleInstance::acquire(tray::APP_ID) {
        Ok(Acquired::Held(inst)) => Some(inst),
        Ok(Acquired::Forwarded) => return Ok(()),
        Err(e) => {
            logger::err("instance", format!("[instance] 单实例锁不可用，继续启动: {e}"));
            None
        }
    };

    let app = RumiApp::new(instance);
    cpui::run(app.main_window_options(), app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn rumi_themes_light_and_dark_differ() {
        let light = rumi_light_theme();
        let dark = rumi_dark_theme();
        assert_ne!(light.background, dark.background);
        assert_ne!(light.accent, dark.accent);
        assert_ne!(light.background, light.surface);
        assert_ne!(light.muted, light.surface);
        assert_ne!(light.border_strong, light.background);
        assert_eq!(appearance_from_theme("light"), Appearance::Light);
        assert_eq!(appearance_from_theme("dark"), Appearance::Dark);
        assert_eq!(appearance_from_theme("other"), Appearance::Dark);
    }

    #[test]
    fn apply_settings_form_returns_theme_for_hot_switch_and_fills_snapshot() {
        let mut st = settings::Settings::default();
        assert_eq!(st.theme, settings::DEFAULT_THEME);
        let (theme, lang) = apply_settings_form(
            &mut st,
            "  alt+q  ",
            4396,
            "en_US",
            "dark",
            vec!["^水印$".into()],
            true,
            false,
            "builtin",
        );
        assert_eq!(theme, "dark");
        assert_eq!(st.theme, "dark");
        assert_eq!(lang, "en_US");
        assert_eq!(st.hotkey, "alt+q");
        assert_eq!(st.http_port, 4396);
        assert_eq!(st.lang, "en_US");
        assert_eq!(st.ignore_rules, vec!["^水印$".to_string()]);
        assert!(st.notify && !st.sound && !st.frameless);
        assert_eq!(st.picker_mode, "builtin");
    }

    #[test]
    fn remember_normal_size_filters_maximized_and_fullscreen() {
        let monitor = Some(Rect::new(0.0, 0.0, 1728.0, 1117.0));
        assert!(should_remember_normal_size((1000.0, 760.0), false, monitor));
        assert!(!should_remember_normal_size((1000.0, 760.0), true, monitor));
        assert!(!should_remember_normal_size((280.0, 180.0), false, monitor));
        assert!(!should_remember_normal_size((1728.0, 1117.0), false, monitor));
        assert!(should_remember_normal_size((1000.0, 760.0), false, None));
    }

    #[test]
    fn tab_shortcut_target_matches_sidebar_order() {
        assert_eq!(tab_shortcut_target('1'), Some(TAB_MAIN));
        assert_eq!(tab_shortcut_target('2'), Some(TAB_BATCH));
        assert_eq!(tab_shortcut_target('3'), Some(TAB_TRANSLATE));
        assert_eq!(tab_shortcut_target('4'), Some(TAB_PLUGINS));
        assert_eq!(tab_shortcut_target('5'), Some(TAB_SETTINGS));
        assert_eq!(tab_shortcut_target(','), Some(TAB_SETTINGS));
        assert_eq!(tab_shortcut_target('9'), None);
    }

    #[test]
    fn close_window_shortcut_matches_platform_convention() {
        let mac = close_window_shortcut(true);
        assert_eq!(mac.key, cpui::KeyCode::Char('w'));
        assert!(!mac.mods.alt);

        let other = close_window_shortcut(false);
        assert_eq!(other.key, cpui::KeyCode::Named(Key::F4));
        assert!(other.mods.alt && !other.mods.ctrl && !other.mods.cmd);

        assert!(!resolve_close_shortcut_should_quit(true, true));
        assert!(resolve_close_shortcut_should_quit(true, false));
        assert!(resolve_close_shortcut_should_quit(false, true));
        assert!(resolve_close_shortcut_should_quit(false, false));
    }

    #[test]
    fn esc_hide_to_tray_decision() {
        assert!(resolve_main_escape(true, false, false, true, false));
        assert!(!resolve_main_escape(true, false, false, false, false));
        assert!(!resolve_main_escape(true, true, false, true, false));
        assert!(!resolve_main_escape(true, false, true, true, false));
        assert!(!resolve_main_escape(true, false, false, true, true));
        assert!(!resolve_main_escape(false, false, false, true, false));
    }

    #[test]
    fn hit_line_box_picks_smallest_containing_box() {
        let lines = vec![
            UiLine {
                text: "outer".into(),
                score: "0.90".into(),
                box_px: Some([0.0, 0.0, 200.0, 100.0]),
            },
            UiLine {
                text: "inner".into(),
                score: "0.99".into(),
                box_px: Some([40.0, 20.0, 120.0, 60.0]),
            },
            UiLine {
                text: "nobox".into(),
                score: "0.80".into(),
                box_px: None,
            },
        ];
        assert_eq!(hit_line_box(&lines, 60.0, 40.0), Some((2, [40.0, 20.0, 120.0, 60.0])));
        assert_eq!(hit_line_box(&lines, 10.0, 10.0), Some((1, [0.0, 0.0, 200.0, 100.0])));
        assert_eq!(hit_line_box(&lines, 300.0, 300.0), None);
    }

    #[test]
    fn settings_form_is_dirty_tracks_unsaved_edits() {
        let mut form = SettingsForm::from_settings();
        assert!(!form.is_dirty());
        form.hotkey.push('x');
        assert!(form.is_dirty());
    }

    #[test]
    fn offscreen_renders_all_four_tabs() {
        let mut app = RumiApp::new(None);
        app.bus = Some(UiBus::new(app.tx.clone(), cpui::Waker::new(|| {})));
        let mut target = cpui::Offscreen::new(1000.0, 760.0, 1.0)
            .expect("Offscreen 应能找到可用字体（含 CJK）");
        let mut ctx = cpui::Context::new(rumi_light_theme());

        for tab in [TAB_MAIN, TAB_BATCH, TAB_TRANSLATE, TAB_PLUGINS, TAB_SETTINGS] {
            app.tab = tab;
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            let snap = target.snapshot();
            assert_eq!(snap.width, 1000);
            assert_eq!(snap.height, 760);
            let distinct: HashSet<u32> = snap.pixels.iter().copied().collect();
            assert!(
                distinct.len() > 15,
                "Tab {tab} 离屏渲染像素过于单一（实际 {} 种）",
                distinct.len()
            );
        }
    }

    fn save_snapshot_png(snap: &cpui::Snapshot, path: &std::path::Path) {
        let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
        for &px in &snap.pixels {
            rgba.push(((px >> 16) & 0xff) as u8);
            rgba.push(((px >> 8) & 0xff) as u8);
            rgba.push((px & 0xff) as u8);
            rgba.push(255);
        }
        let img = image::RgbaImage::from_raw(snap.width, snap.height, rgba)
            .expect("snapshot buffer size matches");
        img.save(path).expect("save png");
    }

    fn make_demo_frame(w: u32, h: u32) -> Frame {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let mut r = 248u8;
                let mut g = 250u8;
                let mut b = 253u8;
                if y < 64 {
                    r = 63;
                    g = 91;
                    b = 224;
                } else if (96..136).contains(&y) && (40..560).contains(&x)
                    || (164..200).contains(&y) && (40..510).contains(&x)
                    || (228..264).contains(&y) && (40..600).contains(&x)
                    || (292..328).contains(&y) && (40..470).contains(&x)
                    || (356..392).contains(&y) && (40..540).contains(&x)
                {
                    r = 45;
                    g = 55;
                    b = 72;
                }
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 255;
            }
        }
        Frame {
            width: w,
            height: h,
            rgba,
        }
    }

    fn make_demo_thumb(color: [u8; 3]) -> cpui::Bitmap {
        let mut rgba = vec![0u8; 32 * 32 * 4];
        for y in 0..32 {
            for x in 0..32 {
                let i = (y * 32 + x) * 4;
                let stripe = y < 8;
                rgba[i] = if stripe { color[0] } else { 232 };
                rgba[i + 1] = if stripe { color[1] } else { 237 };
                rgba[i + 2] = if stripe { color[2] } else { 246 };
                rgba[i + 3] = 255;
            }
        }
        cpui::Bitmap::from_rgba(32, 32, rgba).unwrap()
    }

    #[test]
    #[ignore]
    fn export_ui_review_pngs() {
        let out_dir = PathBuf::from(
            std::env::var("RUMI_VISUAL_REVIEW_DIR").unwrap_or_else(|_| "/tmp/rumi-ui-review".into()),
        );
        std::fs::create_dir_all(&out_dir).expect("create review dir");

        let make_app = |theme_name: &str| {
            let mut app = RumiApp::new(None);
            app.bus = Some(UiBus::new(app.tx.clone(), cpui::Waker::new(|| {})));
            app.theme = theme_name.to_string();
            app.form.theme = theme_name.to_string();
            app.engine_st = EngineState::Ready;
            app.backend = "xcap".to_string();
            app.caps_text = "region=true fullscreen=true".to_string();
            app.session = "wayland".to_string();
            app
        };

        let render_and_save = |app: &mut RumiApp, dark: bool, filename: &str, settle_ms: u64| {
            let theme = if dark {
                rumi_dark_theme()
            } else {
                rumi_light_theme()
            };
            let mut target = cpui::Offscreen::new(1280.0, 800.0, 1.0).expect("Offscreen ok");
            let mut ctx = cpui::Context::new(theme);
            ctx.frame(&mut target, app);
            if settle_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(settle_ms));
            }
            ctx.frame(&mut target, app);
            if settle_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(120));
                ctx.frame(&mut target, app);
            }
            let snap = target.snapshot();
            save_snapshot_png(&snap, &out_dir.join(filename));
        };

        for (dark, mode) in [(false, "light"), (true, "dark")] {
            // 1. main empty
            let mut app = make_app(mode);
            app.tab = TAB_MAIN;
            render_and_save(&mut app, dark, &format!("main_empty_{mode}.png"), 0);

            // 2. main filled
            let mut app = make_app(mode);
            app.tab = TAB_MAIN;
            app.set_preview_frame(Some(make_demo_frame(640, 440)));
            let demo_lines = vec![
                UiLine {
                    text: "Rumi OCR 桌面识别引擎 v0.2.1".into(),
                    score: "0.99".into(),
                    box_px: Some([36.0, 18.0, 420.0, 52.0]),
                },
                UiLine {
                    text: "纯 CPU 零 WebKitGTK 渲染，启动迅速".into(),
                    score: "0.98".into(),
                    box_px: Some([36.0, 92.0, 566.0, 140.0]),
                },
                UiLine {
                    text: "支持点击预览框反向高亮右侧对应行".into(),
                    score: "0.97".into(),
                    box_px: Some([36.0, 160.0, 516.0, 204.0]),
                },
                UiLine {
                    text: "忽略区域支持红框水印屏蔽与一键重识".into(),
                    score: "0.99".into(),
                    box_px: Some([36.0, 224.0, 606.0, 268.0]),
                },
                UiLine {
                    text: "多栏文档与学术双列论文自动切分".into(),
                    score: "0.96".into(),
                    box_px: Some([36.0, 288.0, 476.0, 332.0]),
                },
                UiLine {
                    text: "快捷键一览：Cmd/Ctrl + / 随时唤起".into(),
                    score: "0.98".into(),
                    box_px: Some([36.0, 352.0, 546.0, 396.0]),
                },
            ];
            app.texts = demo_lines.iter().map(|l| l.text.clone()).collect();
            app.lines = demo_lines;
            app.locate = Some((2, [36.0, 92.0, 566.0, 140.0]));
            app.ignore_regions = vec![[0.72, 0.86, 0.96, 0.96]];
            let now = ocr_flow::now_secs();
            app.history = vec![
                HistoryItem {
                    at: now - 30,
                    summary: "Rumi OCR 桌面识别引擎".into(),
                    count: 6,
                    png_path: None,
                    thumb: Some(make_demo_thumb([63, 91, 224])),
                    w: 640,
                    h: 440,
                    texts: app.texts.clone(),
                    scores: vec!["0.99".into(); 6],
                },
                HistoryItem {
                    at: now - 320,
                    summary: "会议纪要扫描件第 3 页".into(),
                    count: 14,
                    png_path: None,
                    thumb: Some(make_demo_thumb([18, 128, 88])),
                    w: 1200,
                    h: 1600,
                    texts: vec!["会议纪要内容".into()],
                    scores: vec!["0.97".into()],
                },
                HistoryItem {
                    at: now - 1900,
                    summary: "发票抬头与纳税人识别号".into(),
                    count: 9,
                    png_path: None,
                    thumb: Some(make_demo_thumb([143, 99, 20])),
                    w: 800,
                    h: 500,
                    texts: vec!["发票代码 011002300111".into()],
                    scores: vec!["0.99".into()],
                },
            ];
            app.status = "✅ 区域(原生)识别完成：6 行 · 0.3s".into();
            app.push_toast("已复制到剪贴板", ToastKind::Success);
            render_and_save(&mut app, dark, &format!("main_filled_{mode}.png"), 260);

            // 3. batch
            let mut app = make_app(mode);
            app.tab = TAB_BATCH;
            app.busy = true;
            app.batch.progress = Some((2, 4));
            app.batch.status = "⏳ 正在批量识别…".into();
            app.batch.files = vec![
                "/home/user/docs/report_page_01.png".into(),
                "/home/user/docs/report_page_02.png".into(),
                "/home/user/docs/contract_scan.pdf".into(),
                "/home/user/docs/invoice_2026.jpg".into(),
            ];
            app.batch.results = Some(vec![
                batch::BatchFileOut::ok(
                    "/home/user/docs/report_page_01.png".into(),
                    vec![vec![
                        UiLine { text: "第一页摘要：季度同比增长 18.4%".into(), score: "0.99".into(), box_px: None },
                        UiLine { text: "关键指标全部达成年度预期目标".into(), score: "0.98".into(), box_px: None },
                    ]],
                    vec![],
                    vec![],
                    vec![],
                ),
                batch::BatchFileOut::err(
                    "/home/user/docs/invoice_2026.jpg".into(),
                    "文件读取失败：权限不足".into(),
                ),
            ]);
            render_and_save(&mut app, dark, &format!("batch_{mode}.png"), 0);

            // 4. translate (wide side-by-side)
            let mut app = make_app(mode);
            app.tab = TAB_TRANSLATE;
            app.translate.from_sel = "zh".into();
            app.translate.to_sel = "en".into();
            app.translate.source = "Rumi OCR 是一款基于纯 CPU 渲染的轻量级桌面识别工具，内置离线翻译、多栏切分与批量 PDF 导出能力。".into();
            app.translate.result = "Rumi OCR is a lightweight desktop OCR tool powered by pure CPU rendering, with built-in offline translation, multi-column segmentation, and batch searchable PDF export.".into();
            app.translate.elapsed = "0.4s".into();
            render_and_save(&mut app, dark, &format!("translate_{mode}.png"), 0);

            // 5. plugins
            let mut app = make_app(mode);
            app.tab = TAB_PLUGINS;
            render_and_save(&mut app, dark, &format!("plugins_{mode}.png"), 0);

            // 6. settings (with unsaved badge visible)
            let mut app = make_app(mode);
            app.tab = TAB_SETTINGS;
            app.form.port = "4399".into();
            render_and_save(&mut app, dark, &format!("settings_{mode}.png"), 0);

            // 7. shortcuts dialog
            let mut app = make_app(mode);
            app.tab = TAB_MAIN;
            app.shortcuts_help_open = true;
            app.need_open_shortcuts_dialog = true;
            render_and_save(&mut app, dark, &format!("shortcuts_dialog_{mode}.png"), 260);
        }
    }
}
