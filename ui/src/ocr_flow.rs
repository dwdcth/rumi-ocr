//! ocr_flow —— 捕获→识别流程（两层识别管线 + 历史磁盘缓存 + 冻结帧选择器 + UiBus 异步派发）。
//!
//! 迁移到 CPUI 0.4.3 后：
//! - 移除 `dioxus::prelude::*`、`base64` data-URL、`notify-rust`；
//! - 预览图与历史缩略图直接使用 `rumi_capture::Frame` / `cpui::Bitmap`（零 PNG/base64 往返）；
//! - 后台线程统一经 [`crate::bus::UiBus`] 回传 [`AppMsg`] 并唤醒 `App::update`；
//! - 桌面通知由主循环统一经 `cpui_notify::Notifications` 跨平台发送；
//! - 保留全部纯函数算法（`recognize_raw`、`derive_display`、`apply_ignore_regions`、
//!   `crop_frame_region`、`prune_history_dir`、`sound::chime_samples` 等）与单测。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rumi_capture::{Capturer, Frame};
use rumi_core::RumiBackend;
use rumi_ocr::postprocess::{Layout, PostRules};

use crate::bus::{AppMsg, UiBus};
use crate::i18n;

pub use rumi_core::pipeline::{ProcKind, frame_to_png, layout_key, parse_layout};

/// 历史记录上限（P1 #7）
pub const HISTORY_CAP: usize = 50;

/// 缩略图最长边（PNG 缩略图测试基准）
#[cfg(test)]
pub const THUMB_MAX_EDGE: u32 = 480;

/// 内存历史列表缩略图最长边（2× HiDPI 下 28px 清晰显示，50 条内存占用从 ~46MB 降至 ~3MB）
pub const HISTORY_THUMB_MAX_EDGE: u32 = 128;

/// 抓帧前隐藏/关闭主窗后留给合成器卸窗的时间
const PICKER_HIDE_SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

/// 识别结果面板的统一行（native 与插件输出都映射到这里）
#[derive(Clone, PartialEq)]
pub struct UiLine {
    pub text: String,
    /// 展示用置信度文本；插件未提供时为空串
    pub score: String,
    /// 定位框（**图像像素** [x0,y0,x1,y1] 轴对齐）：点结果行 → 预览图高亮对应区域。
    /// 按行 = 本行框；合并/分段 = 组内成员框并集；公式 = 逐行框。
    /// None = 无坐标可定位（插件占位框 / 历史回填行）。
    pub box_px: Option<[f32; 4]>,
}

/// 识别后处理选项（P2 #11/#12）：排版策略 + 忽略正则。
#[derive(Debug, Clone, PartialEq)]
pub struct OcrOpts {
    pub layout: Layout,
    /// 忽略正则原文列表（编译失败项由 postprocess 跳过并记入 bad_regex）
    pub ignore: Vec<String>,
}

impl OcrOpts {
    /// 从 settings 组装（识别页/批量页共用一份配置）
    pub fn from_settings() -> Self {
        let st = crate::settings::get();
        Self {
            layout: parse_layout(&st.layout),
            ignore: st.ignore_rules.clone(),
        }
    }
}

/// 行四点框 → 轴对齐 bbox（图像像素 [x0,y0,x1,y1]）。全零占位框返回 None。
fn line_bbox(b: &[[f32; 2]; 4]) -> Option<[f32; 4]> {
    if b.iter().all(|p| p[0] == 0.0 && p[1] == 0.0) {
        return None;
    }
    let xs = [b[0][0], b[1][0], b[2][0], b[3][0]];
    let ys = [b[0][1], b[1][1], b[2][1], b[3][1]];
    Some([
        xs.into_iter().fold(f32::INFINITY, f32::min),
        ys.into_iter().fold(f32::INFINITY, f32::min),
        xs.into_iter().fold(f32::NEG_INFINITY, f32::max),
        ys.into_iter().fold(f32::NEG_INFINITY, f32::max),
    ])
}

/// 组（段）定位框：成员行 bbox 的并集；组内无任何有效框 → None。
fn group_bbox(lines: &[rumi_ocr::OcrLine], group: &[usize]) -> Option<[f32; 4]> {
    let mut acc: Option<[f32; 4]> = None;
    for &i in group {
        let Some(b) = lines.get(i).and_then(|l| line_bbox(&l.r#box)) else {
            continue;
        };
        acc = Some(match acc {
            None => b,
            Some(o) => [
                o[0].min(b[0]),
                o[1].min(b[1]),
                o[2].max(b[2]),
                o[3].max(b[3]),
            ],
        });
    }
    acc
}

/// postprocess 结果 → 展示行（组内分数均值 + 定位框并集）。
pub fn processed_to_ui(
    p: rumi_ocr::postprocess::Processed,
    lines: &[rumi_ocr::OcrLine],
) -> Vec<UiLine> {
    p.texts
        .into_iter()
        .zip(p.groups)
        .map(|(text, group)| {
            let scores: Vec<f32> = group
                .iter()
                .filter_map(|&i| lines.get(i).map(|l| l.score))
                .collect();
            let avg = if scores.is_empty() {
                0.0
            } else {
                scores.iter().sum::<f32>() / scores.len() as f32
            };
            UiLine {
                text,
                score: format!("{avg:.2}"),
                box_px: group_bbox(lines, &group),
            }
        })
        .collect()
}

fn apply_postprocess(lines: Vec<rumi_ocr::OcrLine>, opts: &OcrOpts) -> Vec<UiLine> {
    let rules = PostRules {
        ignore_regex: opts.ignore.clone(),
    };
    let p = rumi_ocr::postprocess::postprocess(&lines, opts.layout, &rules);
    processed_to_ui(p, &lines)
}

/// 识别引擎状态（状态行 / 设置页引擎卡）。
#[derive(Debug, Clone, PartialEq)]
pub enum EngineState {
    Init,
    Ready,
    Busy,
    Error(String),
}

impl EngineState {
    pub fn label(&self) -> String {
        match self {
            EngineState::Init => i18n::tt(i18n::k::ENG_INIT).to_string(),
            EngineState::Ready => i18n::tt(i18n::k::ENG_READY).to_string(),
            EngineState::Busy => i18n::tt(i18n::k::ENG_BUSY).to_string(),
            EngineState::Error(e) => i18n::fill(i18n::tt(i18n::k::ENG_ERROR), e),
        }
    }
}

/// 捕获方式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Full,
    Region,
    ActiveWindow,
}

impl Kind {
    pub fn label(self) -> &'static str {
        let key = match self {
            Kind::Full => i18n::k::KIND_FULL,
            Kind::Region => i18n::k::KIND_REGION,
            Kind::ActiveWindow => i18n::k::KIND_ACTIVE,
        };
        i18n::tt(key)
    }
}

/// 历史记录条目（P1 #7）：完整 PNG 落盘，内存留缩略图 `cpui::Bitmap` + 文本/分数/尺寸。
#[derive(Clone, PartialEq)]
pub struct HistoryItem {
    pub at: u64,
    pub summary: String,
    pub count: usize,
    pub png_path: Option<PathBuf>,
    pub thumb: Option<cpui::Bitmap>,
    pub w: u32,
    pub h: u32,
    pub texts: Vec<String>,
    pub scores: Vec<String>,
}

/// 历史缓存目录：`~/.cache/rumi/history`。`RUMI_HISTORY_DIR` 优先。
pub fn history_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("RUMI_HISTORY_DIR") {
        return PathBuf::from(d);
    }
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("rumi")
        .join("history")
}

static HIST_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_hist_seq() -> u64 {
    HIST_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub fn save_history_png(dir: &Path, at: u64, seq: u64, png: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{at}_{seq}.png"));
    let tmp = dir.join(format!(".{at}_{seq}.png.tmp-{}", std::process::id()));
    std::fs::write(&tmp, png)?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(path)
}

pub fn remove_history_png(path: &Path) {
    let _ = std::fs::remove_file(path);
}

fn parse_hist_name(path: &Path) -> Option<(u64, u64)> {
    let stem = path.file_stem()?.to_str()?;
    let (ts, seq) = stem.split_once('_')?;
    Some((ts.parse().ok()?, seq.parse().ok()?))
}

pub fn prune_history_dir(dir: &Path, cap: usize) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut parsed: Vec<(PathBuf, (u64, u64))> = Vec::new();
    let mut unparsed: Vec<PathBuf> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() || p.extension().is_none_or(|e| !e.eq_ignore_ascii_case("png")) {
            continue;
        }
        match parse_hist_name(&p) {
            Some(key) => parsed.push((p, key)),
            None => unparsed.push(p),
        }
    }
    parsed.sort_by_key(|(_, key)| *key);
    let total = parsed.len() + unparsed.len();
    let mut excess = total.saturating_sub(cap);
    let mut removed = 0usize;
    for p in unparsed.iter().chain(parsed.iter().map(|(p, _)| p)) {
        if excess == 0 {
            break;
        }
        remove_history_png(p);
        excess -= 1;
        removed += 1;
    }
    removed
}

/// PNG 字节 → 等比缩略图 PNG 字节（最长边钳到 [`THUMB_MAX_EDGE`]，小图不放大）。
#[cfg(test)]
pub fn thumb_png_of(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(png).ok()?;
    let thumb = {
        let (w, h) = (img.width(), img.height());
        let long_edge = w.max(h);
        if long_edge <= THUMB_MAX_EDGE {
            img
        } else {
            img.thumbnail(THUMB_MAX_EDGE, THUMB_MAX_EDGE)
        }
    };
    let (w, h) = (thumb.width(), thumb.height());
    let mut out = Vec::new();
    thumb
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some((out, w, h))
}

/// 内存 RGBA 帧直出缩略图 `cpui::Bitmap`（免 PNG 编解码往返，最长边钳到 [`HISTORY_THUMB_MAX_EDGE`]）。
pub fn thumb_bitmap_from_frame(frame: &Frame) -> Option<cpui::Bitmap> {
    let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
        frame.width,
        frame.height,
        &frame.rgba,
    )?;
    let (w, h) = (frame.width, frame.height);
    let long_edge = w.max(h);
    if long_edge <= HISTORY_THUMB_MAX_EDGE {
        cpui::Bitmap::from_rgba(w, h, frame.rgba.clone())
    } else {
        let scale = HISTORY_THUMB_MAX_EDGE as f64 / long_edge as f64;
        let tw = (w as f64 * scale).round().max(1.0) as u32;
        let th = (h as f64 * scale).round().max(1.0) as u32;
        let small = image::imageops::thumbnail(&view, tw, th);
        let (sw, sh) = small.dimensions();
        cpui::Bitmap::from_rgba(sw, sh, small.into_raw())
    }
}

/// PNG 字节 → 缩略图 `cpui::Bitmap`（免 base64 编码）。
#[cfg(test)]
pub fn thumb_bitmap_of(png: &[u8]) -> Option<cpui::Bitmap> {
    let img = image::load_from_memory(png).ok()?;
    let thumb = if img.width().max(img.height()) <= THUMB_MAX_EDGE {
        img
    } else {
        img.thumbnail(THUMB_MAX_EDGE, THUMB_MAX_EDGE)
    };
    let rgba = thumb.into_rgba8();
    let (w, h) = rgba.dimensions();
    cpui::Bitmap::from_rgba(w, h, rgba.into_raw())
}

// ── 内置冻结帧槽 ─────────────────────────────────────────────────────────────

static PICKER_FRAME: Mutex<Option<Frame>> = Mutex::new(None);

pub fn picker_frame_store(frame: Frame) {
    *PICKER_FRAME.lock().unwrap_or_else(|p| p.into_inner()) = Some(frame);
}

#[cfg(test)]
pub fn picker_frame_take() -> Option<Frame> {
    PICKER_FRAME.lock().unwrap_or_else(|p| p.into_inner()).take()
}

pub fn picker_frame_clear() {
    *PICKER_FRAME.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

#[allow(dead_code)]
pub fn picker_frame_dims() -> Option<(u32, u32)> {
    PICKER_FRAME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|f| (f.width, f.height))
}

/// 冻结帧选区裁剪（纯函数可测）：显示坐标矩形 → 原图像素坐标 → 子帧。
pub fn crop_frame_region(
    frame: &Frame,
    disp: (f64, f64),
    rect: (f64, f64, f64, f64),
) -> Option<Frame> {
    let (x0, y0, x1, y1) = rect;
    let (disp_w, disp_h) = disp;
    let (nat_w, nat_h) = (frame.width, frame.height);
    if disp_w < 1.0 || disp_h < 1.0 || nat_w == 0 || nat_h == 0 {
        return None;
    }
    let sx = nat_w as f64 / disp_w;
    let sy = nat_h as f64 / disp_h;
    let ix0 = ((x0.min(x1) * sx).floor() as i64).clamp(0, nat_w as i64) as u32;
    let iy0 = ((y0.min(y1) * sy).floor() as i64).clamp(0, nat_h as i64) as u32;
    let ix1 = ((x1.max(x0) * sx).ceil() as i64).clamp(0, nat_w as i64) as u32;
    let iy1 = ((y1.max(y0) * sy).ceil() as i64).clamp(0, nat_h as i64) as u32;
    if ix1.saturating_sub(ix0) < 4 || iy1.saturating_sub(iy0) < 4 {
        return None;
    }
    let cw = ix1 - ix0;
    let ch = iy1 - iy0;
    let src_stride = nat_w as usize * 4;
    let dst_stride = cw as usize * 4;
    let mut out = vec![0u8; dst_stride * ch as usize];
    for row in 0..ch as usize {
        let sy = (iy0 as usize + row) * src_stride + ix0 as usize * 4;
        let dy = row * dst_stride;
        out[dy..dy + dst_stride].copy_from_slice(&frame.rgba[sy..sy + dst_stride]);
    }
    Some(Frame {
        rgba: out,
        width: cw,
        height: ch,
    })
}

/// 选区方式决策：`Kind::Region` 是否应改走内置冻结帧选择器。
pub fn region_wants_builtin(cap: &Capturer) -> bool {
    match crate::settings::parse_picker_mode(&crate::settings::get().picker_mode) {
        crate::settings::PickerMode::Builtin => true,
        crate::settings::PickerMode::Native => false,
        crate::settings::PickerMode::Auto => !cap.caps().region_native,
    }
}

/// 应用忽略区域（委托 `rumi_core::pipeline::apply_ignore_regions_rgba`）。
#[cfg(test)]
pub fn apply_ignore_regions(frame: &mut Frame, regions: &[[f32; 4]]) {
    rumi_core::pipeline::apply_ignore_regions_rgba(&mut frame.rgba, frame.width, frame.height, regions);
}

pub fn structured_warm() -> bool {
    RumiBackend::global().structured_warm()
}

pub fn mark_structured_warm() {
    RumiBackend::global().mark_structured_warm();
}

pub fn clear_structured_warm() {
    RumiBackend::global().clear_structured_warm();
}

/// 引擎分发 + 忽略区域，返回**原始行 + 管线类别**（不做排版后处理）。
pub fn recognize_raw(frame: &Frame) -> Result<(Vec<rumi_ocr::OcrLine>, ProcKind), String> {
    let st = crate::settings::get();
    let img = frame.to_rgba_image();
    RumiBackend::global().recognize_raw_rgba_with_settings(&img, &st, None, &[])
}

/// 原始行 → 展示行（排版/忽略规则在此应用；可对同一原料重复调用＝热重排）。
pub fn derive_display(raw: &[rumi_ocr::OcrLine], kind: ProcKind, opts: &OcrOpts) -> Vec<UiLine> {
    match kind {
        ProcKind::Normal => apply_postprocess(raw.to_vec(), opts),
        ProcKind::Structured => apply_structured_postprocess(raw.to_vec(), opts),
    }
}

/// 结构化（公式）输出的后处理：只做忽略规则逐行剔除，不合并行。
fn apply_structured_postprocess(lines: Vec<rumi_ocr::OcrLine>, opts: &OcrOpts) -> Vec<UiLine> {
    let rules = PostRules {
        ignore_regex: opts.ignore.clone(),
    };
    let p = rumi_ocr::postprocess::postprocess(&lines, Layout::ByLine, &rules);
    processed_to_ui(p, &lines)
}

/// 当前 unix 秒
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// 历史条目的相对时间文案（纯函数可测）
pub fn history_age(lang: &str, at: u64, now: u64) -> String {
    let key = |k: &'static str| crate::i18n::ts(lang, k);
    let d = now.saturating_sub(at);
    if d < 60 {
        key(crate::i18n::k::AGE_JUST_NOW).to_string()
    } else if d < 3600 {
        crate::i18n::fill(key(crate::i18n::k::AGE_MIN), d / 60)
    } else if d < 86400 {
        crate::i18n::fill(key(crate::i18n::k::AGE_HOUR), d / 3600)
    } else {
        crate::i18n::fill(key(crate::i18n::k::AGE_DAY), d / 86400)
    }
}

// ── UiBus 后台任务启动器 ────────────────────────────────────────────────────

pub fn spawn_probe_capturer(bus: UiBus) {
    bus.spawn(|bus| {
        let res = futures::executor::block_on(async {
            Capturer::shared()
                .await
                .map(|cap| (cap.id().to_string(), cap.caps()))
        })
        .map_err(|e| e.to_string());
        bus.send(AppMsg::CapturerProbed(res));
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitPermOutcome {
    Granted,
    Cancelled,
    TimedOut,
}

/// 轮询等待系统授予屏幕录制权限（纯逻辑，便于单测）。
pub fn wait_for_permission_with<F, S>(
    cancel: &AtomicBool,
    max_polls: usize,
    mut check: F,
    mut sleep_fn: S,
) -> WaitPermOutcome
where
    F: FnMut() -> rumi_capture::ScreenPermission,
    S: FnMut(),
{
    for _ in 0..max_polls {
        if cancel.load(Ordering::Relaxed) {
            return WaitPermOutcome::Cancelled;
        }
        if check() == rumi_capture::ScreenPermission::Granted {
            return WaitPermOutcome::Granted;
        }
        sleep_fn();
    }
    if cancel.load(Ordering::Relaxed) {
        return WaitPermOutcome::Cancelled;
    }
    if check() == rumi_capture::ScreenPermission::Granted {
        WaitPermOutcome::Granted
    } else {
        WaitPermOutcome::TimedOut
    }
}

/// 后台轮询屏幕录制权限（400ms × 300 = 120s），授权成功后自动通知主循环续跑。
pub fn spawn_wait_screen_permission(bus: UiBus, seq: u64, cancel: Arc<AtomicBool>) {
    bus.spawn(move |bus| {
        let outcome = wait_for_permission_with(
            &cancel,
            300,
            rumi_capture::screen_capture_permission,
            || std::thread::sleep(std::time::Duration::from_millis(400)),
        );
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match outcome {
            WaitPermOutcome::Granted => bus.send(AppMsg::ScreenPermissionGranted { seq }),
            WaitPermOutcome::TimedOut => bus.send(AppMsg::ScreenPermissionTimedOut { seq }),
            WaitPermOutcome::Cancelled => {}
        }
    });
}

/// 从可执行文件路径推导 macOS `.app` bundle 路径（非 `.app` 结构返回 `None`）。
#[cfg(any(target_os = "macos", test))]
pub fn app_bundle_from_exe(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    if macos.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle = contents.parent()?;
    let ext = bundle.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("app") {
        Some(bundle.to_path_buf())
    } else {
        None
    }
}

/// 触发当前应用退出后延迟重启（用于 macOS 勾选屏幕录制权限后使 TCC 生效）。
pub fn relaunch_current_app() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取当前可执行文件失败: {e}"))?;
    #[cfg(target_os = "macos")]
    {
        if let Some(bundle) = app_bundle_from_exe(&exe) {
            std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("sleep 0.6; open \"$1\"")
                .arg("_")
                .arg(&bundle)
                .spawn()
                .map_err(|e| format!("重启应用失败: {e}"))?;
        } else {
            std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("sleep 0.6; \"$1\" &")
                .arg("_")
                .arg(&exe)
                .spawn()
                .map_err(|e| format!("重启应用失败: {e}"))?;
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::process::Command::new(&exe)
            .spawn()
            .map_err(|e| format!("重启应用失败: {e}"))?;
    }
    Ok(())
}

pub fn spawn_warmup_native(bus: UiBus) {
    bus.spawn(|bus| {
        let res = rumi_ocr::OcrEngine::global()
            .warmup()
            .map_err(|e| e.to_string());
        bus.send(AppMsg::NativeWarmed(res));
    });
}

pub fn spawn_warmup_formula(bus: UiBus, expected_status: String) {
    bus.spawn(move |bus| {
        let res = rumi_ocr::OcrEngine::global()
            .warmup_structured()
            .map_err(|e| e.to_string());
        if res.is_ok() {
            mark_structured_warm();
        }
        bus.send(AppMsg::FormulaWarmed {
            expected_status,
            result: res,
        });
    });
}

pub fn spawn_capture(bus: UiBus, kind: Kind) {
    crate::logger::info("ocr", format!("[ocr] 开始 kind={kind:?}"));
    bus.spawn(move |bus| {
        let cap = match futures::executor::block_on(Capturer::shared()) {
            Ok(c) => c,
            Err(e) => {
                let msg = i18n::fill(i18n::tt(i18n::k::STA_PROBE_FAIL), e);
                crate::logger::err("ocr", msg.clone());
                bus.send(AppMsg::CaptureFailed(msg));
                return;
            }
        };
        if let Kind::Region = kind
            && region_wants_builtin(cap) {
                bus.send(AppMsg::BeginBuiltinPicker);
                return;
            }
        // 原生区域 / 全屏截图前按开关收起主窗口（避免挡住目标区域或把自身截进去）
        if matches!(kind, Kind::Region | Kind::Full) && crate::settings::get().hide_on_capture {
            bus.send(AppMsg::BeginNativeCaptureHidden);
            std::thread::sleep(PICKER_HIDE_SETTLE);
        }
        let result = futures::executor::block_on(async {
            match kind {
                Kind::Full => cap.fullscreen().await,
                Kind::Region => cap.region_native().await,
                Kind::ActiveWindow => cap.active_window().await,
            }
        });
        match result {
            Ok(frame) => bus.send(AppMsg::FrameCaptured {
                frame,
                label: kind.label().to_string(),
            }),
            Err(rumi_capture::Error::Denied(_)) => {
                crate::logger::info("ocr", format!("[ocr] 用户取消或拒绝捕获 kind={kind:?}"));
                bus.send(AppMsg::CaptureCancelled);
            }
            Err(e) => {
                let msg = i18n::filln(
                    i18n::tt(i18n::k::STA_CAP_FAIL),
                    &[&kind.label(), &e],
                );
                crate::logger::err("ocr", msg.clone());
                bus.send(AppMsg::CaptureFailed(msg));
            }
        }
    });
}

pub fn spawn_grab_builtin_fullscreen(bus: UiBus) {
    bus.spawn(|bus| {
        std::thread::sleep(PICKER_HIDE_SETTLE);
        let res = futures::executor::block_on(async {
            let cap = Capturer::shared().await?;
            cap.fullscreen().await
        })
        .map_err(|e| e.to_string());
        bus.send(AppMsg::BuiltinPickerReady(res));
    });
}

pub fn spawn_paste_ocr(bus: UiBus) {
    bus.spawn(|bus| {
        let res = (|| {
            let img = crate::clipboard()?
                .get_image()
                .map_err(|e| format!("读取剪贴板图像: {e}"))?;
            Ok::<_, String>(Frame {
                width: img.width as u32,
                height: img.height as u32,
                rgba: img.bytes.into_owned(),
            })
        })();
        match res {
            Ok(frame) => bus.send(AppMsg::FrameCaptured {
                frame,
                label: i18n::tt(i18n::k::STA_CLIP_LABEL).to_string(),
            }),
            Err(e) => bus.send(AppMsg::CaptureFailed(i18n::fill(
                i18n::tt(i18n::k::STA_CLIP_FAIL),
                e,
            ))),
        }
    });
}

pub fn spawn_file_ocr(bus: UiBus, path: PathBuf) {
    let label = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    bus.spawn(move |bus| match rumi_ocr::load_frame(&path) {
        Ok(img) => bus.send(AppMsg::FrameCaptured {
            frame: Frame::from_rgba_image(img),
            label,
        }),
        Err(e) => bus.send(AppMsg::CaptureFailed(format!(
            "{}{e}",
            i18n::tt(i18n::k::ERR_MARK)
        ))),
    });
}

pub fn spawn_recognize(bus: UiBus, frame: Frame, label: String, opts: OcrOpts) {
    bus.spawn(move |bus| {
        let t0 = std::time::Instant::now();
        let res = recognize_raw(&frame);
        let elapsed = t0.elapsed();
        match res {
            Ok((raw, kind)) => {
                let lines = derive_display(&raw, kind, &opts);
                let count = lines.len();
                let scores: Vec<String> = lines.iter().map(|l| l.score.clone()).collect();
                let summary = lines
                    .iter()
                    .map(|l| l.text.trim())
                    .find(|t| !t.is_empty())
                    .map(|t| {
                        let mut s: String = t.chars().take(24).collect();
                        if t.chars().count() > 24 {
                            s.push('…');
                        }
                        s
                    })
                    .unwrap_or_else(|| i18n::tt(i18n::k::STA_NO_TEXT).to_string());

                crate::logger::info("ocr", format!("[ocr] 完成 lines={count}"));

                let at = now_secs();
                let seq = next_hist_seq();
                let dir = history_dir();
                let png_path = dir.join(format!("{at}_{seq}.png"));
                let thumb = thumb_bitmap_from_frame(&frame);
                let persist_w = frame.width;
                let persist_h = frame.height;
                let persist_rgba = frame.rgba.clone();

                let history = HistoryItem {
                    at,
                    summary,
                    count,
                    png_path: Some(png_path),
                    thumb,
                    w: frame.width,
                    h: frame.height,
                    texts: lines.iter().map(|l| l.text.clone()).collect(),
                    scores,
                };

                if crate::settings::get().sound {
                    sound::play_done_chime();
                }

                // 先回传识别结果解除 UI 等待，PNG 编码与原子落盘移至关键路径之后执行。
                bus.send(AppMsg::RecognizeDone {
                    frame,
                    label,
                    raw,
                    kind,
                    lines,
                    elapsed,
                    history,
                });

                if let Some(img) = image::RgbaImage::from_raw(persist_w, persist_h, persist_rgba)
                    && let Ok(png) = frame_to_png(&img)
                {
                    let _ = save_history_png(&dir, at, seq, &png);
                    let _ = prune_history_dir(&dir, HISTORY_CAP);
                }
            }
            Err(e) => {
                let msg = i18n::fill(i18n::tt(i18n::k::STA_RECOGNIZE_FAIL), &e);
                crate::logger::err("ocr", msg.clone());
                bus.send(AppMsg::RecognizeFailed(e));
            }
        }
    });
}

pub fn spawn_load_history_full(bus: UiBus, at: u64, path: PathBuf, silent: bool) {
    bus.spawn(move |bus| {
        // 若用户立刻点击刚完成识别的历史条目，等待异步原子写入就绪（最多 ~1.5s）。
        for _ in 0..30 {
            if path.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let frame = std::fs::read(&path)
            .ok()
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .map(|img| Frame::from_rgba_image(img.into_rgba8()));
        bus.send(AppMsg::HistoryFullLoaded { at, frame, silent });
    });
}

pub fn spawn_crop_to_clipboard(
    bus: UiBus,
    frame: Frame,
    ix0: u32,
    iy0: u32,
    ix1: u32,
    iy1: u32,
) {
    bus.spawn(move |bus| {
        let res = (|| {
            let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
                .ok_or_else(|| i18n::tt(i18n::k::ERR_CROP_BUF).to_string())?;
            let (iw, ih) = img.dimensions();
            let (x, y) = (ix0.min(iw), iy0.min(ih));
            let (x1, y1) = (ix1.clamp(x, iw), iy1.clamp(y, ih));
            if x1 <= x || y1 <= y {
                return Err(i18n::tt(i18n::k::ERR_CROP_EMPTY).to_string());
            }
            let crop = image::imageops::crop_imm(&img, x, y, x1 - x, y1 - y).to_image();
            let (cw, ch) = crop.dimensions();
            crate::copy_image(crop.into_raw(), cw, ch)
        })();
        bus.send(AppMsg::AreaCropDone(res));
    });
}

pub fn spawn_remove_history_files(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for p in &paths {
            remove_history_png(p);
        }
    });
}

/// 提示音（J2 #4）：无资产文件，运行时合成 880→1320Hz 两短音，rodio 播放。
pub mod sound {
    pub const TONE_SECS: f32 = 0.08;
    pub const SAMPLE_RATE: u32 = 48_000;

    pub fn chime_samples() -> Vec<f32> {
        const FADE: usize = (0.005 * SAMPLE_RATE as f32) as usize;
        let n = (SAMPLE_RATE as f32 * TONE_SECS) as usize;
        let mut out = Vec::with_capacity(n * 2);
        for freq in [880.0f32, 1320.0] {
            for i in 0..n {
                let t = i as f32 / SAMPLE_RATE as f32;
                let env = ((i as f32 / FADE as f32).min(1.0))
                    * (((n - 1 - i) as f32 / FADE as f32).min(1.0));
                out.push(0.35 * env * (2.0 * std::f32::consts::PI * freq * t).sin());
            }
        }
        out
    }

    pub fn play_done_chime() {
        std::thread::spawn(|| {
            let Ok((_stream, handle)) = rodio::OutputStream::try_default() else {
                return;
            };
            let Ok(sink) = rodio::Sink::try_new(&handle) else {
                return;
            };
            let src = rodio::buffer::SamplesBuffer::new(1, SAMPLE_RATE, chime_samples());
            sink.append(src);
            sink.sleep_until_end();
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn chime_samples_nonempty_and_about_160ms() {
            let samples = chime_samples();
            assert!(!samples.is_empty());
            let dur = samples.len() as f32 / SAMPLE_RATE as f32;
            assert!((dur - 2.0 * TONE_SECS).abs() < 1e-3, "时长 {dur}s 应 ≈0.16s");
            assert!(samples[0].abs() < 1e-6);
            assert!(samples.iter().all(|s| s.abs() <= 0.36));
            let n = samples.len() / 2;
            let zeros = |seg: &[f32]| {
                seg.windows(2)
                    .filter(|w| w[0].signum() * w[1].signum() < 0.0)
                    .count()
            };
            let (z1, z2) = (zeros(&samples[..n]), zeros(&samples[n..]));
            assert!((100..=180).contains(&z1), "前段应主频 880Hz（过零 {z1}）");
            assert!(z2 > z1 + 30, "后段应主频更高（1320Hz，过零 {z2} > {z1}）");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_mapping_roundtrip_and_fallback() {
        for (key, layout) in [
            ("by_line", Layout::ByLine),
            ("merge_para", Layout::MergePara),
            ("natural_para", Layout::NaturalPara),
            ("multi_col", Layout::MultiCol),
        ] {
            assert_eq!(parse_layout(key), layout);
            assert_eq!(layout_key(layout), key);
        }
        assert_eq!(parse_layout(""), Layout::ByLine);
        assert_eq!(parse_layout("garbage"), Layout::ByLine);
        assert_eq!(parse_layout(crate::settings::DEFAULT_LAYOUT), Layout::ByLine);
    }

    #[test]
    fn apply_postprocess_merges_filters_and_averages_scores() {
        let line = |t: &str, s: f32, y: f32| rumi_ocr::OcrLine {
            text: t.into(),
            score: s,
            r#box: [[0.0, y], [100.0, y], [100.0, y + 30.0], [0.0, y + 30.0]],
        };
        let lines = vec![
            line("你好", 0.9, 0.0),
            line("世界", 0.7, 20.0),
            line("SECRET", 1.0, 40.0),
        ];
        let opts = OcrOpts {
            layout: Layout::MergePara,
            ignore: vec!["SECRET".into()],
        };
        let out = apply_postprocess(lines, &opts);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "你好世界");
        assert_eq!(out[0].score, "0.80");
    }

    #[test]
    fn derive_display_regroups_same_raw_per_layout() {
        let line = |t: &str, y: f32| rumi_ocr::OcrLine {
            text: t.into(),
            score: 0.9,
            r#box: [[0.0, y], [100.0, y], [100.0, y + 30.0], [0.0, y + 30.0]],
        };
        let raw = vec![
            line("第一段甲", 0.0),
            line("第一段乙", 40.0),
            line("第二段", 220.0),
        ];

        let by_line = derive_display(
            &raw,
            ProcKind::Normal,
            &OcrOpts {
                layout: Layout::ByLine,
                ignore: vec![],
            },
        );
        assert_eq!(by_line.len(), 3, "按行不合并");

        let merged = derive_display(
            &raw,
            ProcKind::Normal,
            &OcrOpts {
                layout: Layout::MergePara,
                ignore: vec![],
            },
        );
        assert_eq!(merged.len(), 1, "MergePara 全并一段");
        assert_eq!(merged[0].text, "第一段甲第一段乙第二段");

        let natural = derive_display(
            &raw,
            ProcKind::Normal,
            &OcrOpts {
                layout: Layout::NaturalPara,
                ignore: vec![],
            },
        );
        assert_eq!(natural.len(), 2, "自然分段：远距行断段");
        assert_eq!(natural[0].text, "第一段甲第一段乙");
        assert_eq!(natural[1].text, "第二段");

        let st = derive_display(
            &raw,
            ProcKind::Structured,
            &OcrOpts {
                layout: Layout::MergePara,
                ignore: vec![],
            },
        );
        assert_eq!(st.len(), 3, "公式管线不合并行");

        assert_eq!(by_line[0].box_px, Some([0.0, 0.0, 100.0, 30.0]));
        assert_eq!(by_line[2].box_px, Some([0.0, 220.0, 100.0, 250.0]));
        assert_eq!(natural[0].box_px, Some([0.0, 0.0, 100.0, 70.0]));
        assert_eq!(natural[1].box_px, Some([0.0, 220.0, 100.0, 250.0]));
        assert_eq!(merged[0].box_px, Some([0.0, 0.0, 100.0, 250.0]));

        let zero = rumi_ocr::OcrLine {
            text: "插件行".into(),
            score: 1.0,
            r#box: [[0.0; 2]; 4],
        };
        let out = derive_display(
            &[zero],
            ProcKind::Normal,
            &OcrOpts {
                layout: Layout::ByLine,
                ignore: vec![],
            },
        );
        assert_eq!(out[0].box_px, None);
    }

    #[test]
    fn apply_postprocess_all_ignored_yields_empty() {
        let line = |t: &str| rumi_ocr::OcrLine {
            text: t.into(),
            score: 1.0,
            r#box: [[0.0; 2]; 4],
        };
        let opts = OcrOpts {
            layout: Layout::ByLine,
            ignore: vec![".+".into()],
        };
        assert!(apply_postprocess(vec![line("a"), line("b")], &opts).is_empty());
    }

    #[test]
    fn structured_postprocess_keeps_lines_and_applies_ignore() {
        let line = |t: &str, s: f32, y: f32| rumi_ocr::OcrLine {
            text: t.into(),
            score: s,
            r#box: [[0.0, y], [100.0, y], [100.0, y + 30.0], [0.0, y + 30.0]],
        };
        let lines = vec![
            line("x + y = 1", 0.88, 0.0),
            line("E = m c^2", 0.92, 20.0),
            line("内部资料水印", 0.99, 60.0),
        ];
        let opts = OcrOpts {
            layout: Layout::MergePara,
            ignore: vec!["内部资料".into()],
        };
        let out = apply_structured_postprocess(lines, &opts);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "x + y = 1");
        assert_eq!(out[1].text, "E = m c^2");
        assert_eq!(out[0].score, "0.88");
    }

    #[test]
    fn history_age_buckets() {
        let now = 10_000_000u64;
        assert_eq!(history_age("zh_CN", now - 5, now), "刚刚");
        assert_eq!(history_age("zh_CN", now - 120, now), "2 分钟前");
        assert_eq!(history_age("en_US", now - 7200, now), "2 h ago");
        assert_eq!(history_age("zh_CN", now - 3 * 86400, now), "3 天前");
    }

    fn test_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("{tag}-{}-{n}", std::process::id()))
    }

    #[test]
    fn thumbnail_clamps_long_edge_without_upscale() {
        let make_png = |w: u32, h: u32| {
            let img = image::RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([((x % 251) as u8), ((y % 241) as u8), 7, 255])
            });
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png
        };
        let (bytes, w, h) = thumb_png_of(&make_png(1000, 500)).expect("大图缩略图");
        assert_eq!((w, h), (THUMB_MAX_EDGE, 240));
        use image::GenericImageView;
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!(decoded.dimensions(), (THUMB_MAX_EDGE, 240));
        let (_, w2, h2) = thumb_png_of(&make_png(400, 1200)).expect("竖图缩略图");
        assert_eq!((w2, h2), (160, THUMB_MAX_EDGE));
        let (_, w3, h3) = thumb_png_of(&make_png(300, 200)).expect("小图缩略图");
        assert_eq!((w3, h3), (300, 200));
        assert!(thumb_png_of(b"not a png").is_none());
        let bmp = thumb_bitmap_of(&make_png(1000, 500)).expect("Bitmap 缩略图");
        assert_eq!(bmp.size(), (THUMB_MAX_EDGE, 240));
    }

    #[test]
    fn prune_history_dir_keeps_newest_within_cap() {
        let dir = test_dir("rumi-hist-prune");
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str| std::fs::write(dir.join(name), b"png").unwrap();
        write("2000000100_0.png");
        write("2000000101_0.png");
        write("2000000102_0.png");
        write("2000000103_0.png");
        write("garbage.png");
        let removed = prune_history_dir(&dir, 3);
        assert_eq!(removed, 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            vec![
                "2000000101_0.png".to_string(),
                "2000000102_0.png".to_string(),
                "2000000103_0.png".to_string(),
            ]
        );
        assert_eq!(prune_history_dir(&dir, 10), 0);
        assert_eq!(prune_history_dir(&test_dir("rumi-hist-absent"), 5), 0);
        let saved = save_history_png(&dir, 2000000104, 7, b"png").unwrap();
        assert_eq!(saved, dir.join("2000000104_7.png"));
        assert_eq!(parse_hist_name(&saved), Some((2000000104, 7)));
        remove_history_png(&saved);
        remove_history_png(&saved);
        assert!(!saved.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    fn solid_frame(w: u32, h: u32, c: [u8; 4]) -> Frame {
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for _ in 0..(w as usize) * (h as usize) {
            rgba.extend_from_slice(&c);
        }
        Frame {
            rgba,
            width: w,
            height: h,
        }
    }

    fn px_at(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * frame.width as usize + x as usize) * 4;
        [
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ]
    }

    #[test]
    fn apply_ignore_regions_maps_normalized_rect_to_pixels() {
        let mut f = solid_frame(100, 50, [7, 8, 9, 255]);
        apply_ignore_regions(&mut f, &[[0.1, 0.2, 0.3, 0.4]]);
        assert_eq!(px_at(&f, 10, 10), [255, 255, 255, 255]);
        assert_eq!(px_at(&f, 29, 19), [255, 255, 255, 255]);
        assert_eq!(px_at(&f, 9, 10), [7, 8, 9, 255]);
        assert_eq!(px_at(&f, 30, 10), [7, 8, 9, 255]);
        assert_eq!(px_at(&f, 10, 9), [7, 8, 9, 255]);
        assert_eq!(px_at(&f, 10, 20), [7, 8, 9, 255]);
    }

    #[test]
    fn apply_ignore_regions_clamps_out_of_bounds() {
        let base = [3, 4, 5, 255];
        let mut f = solid_frame(100, 50, base);
        apply_ignore_regions(&mut f, &[[-5.0, 0.5, 2.0, 0.6]]);
        assert_eq!(px_at(&f, 0, 25), [255, 255, 255, 255]);
        assert_eq!(px_at(&f, 99, 29), [255, 255, 255, 255]);
        assert_eq!(px_at(&f, 0, 24), base);
        assert_eq!(px_at(&f, 0, 30), base);
        apply_ignore_regions(&mut f, &[[1.1, 1.1, 1.2, 1.2]]);
        assert_eq!(px_at(&f, 99, 49), base);
        apply_ignore_regions(&mut f, &[[0.0, 0.0, 1.0, 1.0]]);
        assert_eq!(px_at(&f, 0, 0), [255, 255, 255, 255]);
        assert_eq!(px_at(&f, 99, 49), [255, 255, 255, 255]);
    }

    #[test]
    fn apply_ignore_regions_empty_list_leaves_frame_untouched() {
        let mut f = solid_frame(10, 10, [1, 2, 3, 4]);
        apply_ignore_regions(&mut f, &[]);
        assert_eq!(px_at(&f, 0, 0), [1, 2, 3, 4]);
        assert_eq!(px_at(&f, 9, 9), [1, 2, 3, 4]);
    }

    #[test]
    fn crop_frame_region_maps_display_rect_to_pixels() {
        let f = solid_frame(100, 50, [9, 9, 9, 255]);
        let out = crop_frame_region(&f, (200.0, 100.0), (20.0, 10.0, 60.0, 50.0))
            .expect("正常选区应裁出子帧");
        assert_eq!((out.width, out.height), (20, 20));
        assert_eq!(px_at(&out, 0, 0), px_at(&f, 10, 5));
        assert_eq!(px_at(&out, 19, 19), px_at(&f, 29, 24));
    }

    #[test]
    fn crop_frame_region_normalizes_reversed_drag_and_clamps() {
        let f = solid_frame(100, 50, [5, 6, 7, 255]);
        let a = crop_frame_region(&f, (200.0, 100.0), (20.0, 10.0, 60.0, 50.0)).unwrap();
        let b = crop_frame_region(&f, (200.0, 100.0), (60.0, 50.0, 20.0, 10.0)).unwrap();
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_eq!(a.rgba, b.rgba);
        let c = crop_frame_region(&f, (200.0, 100.0), (-30.0, -30.0, 400.0, 400.0))
            .expect("越界拖选钳到整帧");
        assert_eq!((c.width, c.height), (100, 50));
    }

    #[test]
    fn crop_frame_region_rejects_tiny_or_unknown_selection() {
        let f = solid_frame(100, 50, [1, 1, 1, 255]);
        assert!(crop_frame_region(&f, (200.0, 100.0), (0.0, 0.0, 1.0, 1.0)).is_none());
        assert!(crop_frame_region(&f, (0.0, 0.0), (0.0, 0.0, 50.0, 50.0)).is_none());
    }

    #[test]
    fn picker_frame_slot_stores_takes_and_clears() {
        picker_frame_clear();
        assert!(picker_frame_take().is_none());
        picker_frame_store(solid_frame(4, 4, [1, 2, 3, 255]));
        let got = picker_frame_take().expect("存入后应可取走");
        assert_eq!((got.width, got.height), (4, 4));
        assert!(picker_frame_take().is_none());
        picker_frame_store(solid_frame(2, 2, [0, 0, 0, 255]));
        picker_frame_clear();
        assert!(picker_frame_take().is_none());
    }

    #[test]
    fn wait_for_permission_handles_grant_cancel_and_timeout() {
        use rumi_capture::ScreenPermission;

        let cancel = AtomicBool::new(false);
        assert_eq!(
            wait_for_permission_with(&cancel, 5, || ScreenPermission::Granted, || {}),
            WaitPermOutcome::Granted
        );

        let mut polls = 0usize;
        assert_eq!(
            wait_for_permission_with(
                &cancel,
                5,
                || {
                    polls += 1;
                    if polls >= 3 {
                        ScreenPermission::Granted
                    } else {
                        ScreenPermission::Denied
                    }
                },
                || {},
            ),
            WaitPermOutcome::Granted
        );
        assert_eq!(polls, 3);

        let cancel_mid = AtomicBool::new(false);
        let mut sleeps = 0usize;
        assert_eq!(
            wait_for_permission_with(
                &cancel_mid,
                5,
                || ScreenPermission::Denied,
                || {
                    sleeps += 1;
                    if sleeps == 2 {
                        cancel_mid.store(true, Ordering::Relaxed);
                    }
                },
            ),
            WaitPermOutcome::Cancelled
        );
        assert_eq!(sleeps, 2);

        let mut total_checks = 0usize;
        assert_eq!(
            wait_for_permission_with(
                &cancel,
                3,
                || {
                    total_checks += 1;
                    ScreenPermission::Denied
                },
                || {},
            ),
            WaitPermOutcome::TimedOut
        );
        assert_eq!(total_checks, 4);
    }

    #[test]
    fn app_bundle_from_exe_detects_macos_app_layout() {
        assert_eq!(
            app_bundle_from_exe(Path::new("/Applications/Rumi OCR.app/Contents/MacOS/rumi-ui")),
            Some(PathBuf::from("/Applications/Rumi OCR.app"))
        );
        assert_eq!(
            app_bundle_from_exe(Path::new("/usr/local/bin/rumi-ui")),
            None
        );
    }
}
