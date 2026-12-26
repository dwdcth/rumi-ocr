//! bus —— 后台线程 → CPUI 主循环的事件通道与唤醒器。
//!
//! 取代原 Dioxus `!Send` Signal + `oneshot` + `spawn_forever`：
//! 所有后台任务（截图探测、引擎预热、捕获、识别、历史懒加载、批量/PDF/QR、插件 IPC）
//! 统一通过 [`UiBus::spawn`] 在 std 线程执行，完成后 [`UiBus::send`] 投递 [`AppMsg`]
//! 并调用 `cpui::Waker::wake()`，由 `RumiApp::update` 集中消费。

use std::sync::mpsc;
use std::time::Duration;

use rumi_capture::{Caps, Frame, WindowInfo};
use rumi_ocr::OcrLine;

use crate::batch::BatchFileOut;
use crate::ocr_flow::{HistoryItem, ProcKind, UiLine};
use crate::plugins_ui::PluginInfoView;

/// 跨线程消息总线（可 Clone / Send，仅持有 `Sender` 与 `Waker`）。
#[derive(Clone)]
pub struct UiBus {
    tx: mpsc::Sender<AppMsg>,
    waker: cpui::Waker,
}

impl UiBus {
    pub fn new(tx: mpsc::Sender<AppMsg>, waker: cpui::Waker) -> Self {
        Self { tx, waker }
    }

    /// 投递一条消息到主循环并唤醒 `App::update`。
    pub fn send(&self, msg: AppMsg) {
        if self.tx.send(msg).is_ok() {
            self.waker.wake();
        }
    }

    /// 在后台 std 线程执行任务（闭包拿到克隆后的 `UiBus` 自行回传进度与结果）。
    pub fn spawn<F>(&self, f: F)
    where
        F: FnOnce(UiBus) + Send + 'static,
    {
        let bus = self.clone();
        std::thread::spawn(move || f(bus));
    }
}

/// 后台任务回传主线程的消息。
pub enum AppMsg {
    // ── 启动初始化 ──
    CapturerProbed(Result<(String, Caps), String>),
    NativeWarmed(Result<(), String>),
    FormulaWarmed {
        expected_status: String,
        result: Result<(), String>,
    },

    // ── 捕获与 OCR ──
    ScreenPermissionGranted { seq: u64 },
    ScreenPermissionTimedOut { seq: u64 },
    BeginBuiltinPicker,
    BeginNativeCaptureHidden,
    BuiltinPickerReady(Result<Frame, String>),
    FrameCaptured {
        frame: Frame,
        label: String,
    },
    CaptureCancelled,
    CaptureFailed(String),
    RecognizeDone {
        frame: Frame,
        label: String,
        raw: Vec<OcrLine>,
        kind: ProcKind,
        lines: Vec<UiLine>,
        elapsed: Duration,
        history: HistoryItem,
    },
    RecognizeFailed(String),
    HistoryFullLoaded {
        at: u64,
        frame: Option<Frame>,
    },
    AreaCropDone(Result<(), String>),

    // ── xcap 窗口列表选择器 ──
    WindowsListed(Result<Vec<WindowInfo>, String>),

    // ── 批量 / 双层 PDF / QR ──
    BatchFolderCollected {
        files: Vec<String>,
        truncated: bool,
    },
    BatchProgress {
        done: usize,
        total: usize,
    },
    BatchDone(Vec<BatchFileOut>),
    BatchDualPdfDone(String),
    QrGenerated(Result<Vec<u8>, String>),

    // ── 插件与设置 ──
    PluginInfoLoaded {
        name: String,
        result: Result<PluginInfoView, String>,
    },
    PluginSwitched {
        name: String,
        result: Result<(), String>,
    },
    WorkerLangRespawned {
        lang: String,
        result: Result<(), String>,
    },

    // ── 翻译与离线语言包 ──
    TranslateDone {
        from: String,
        to: String,
        result: Result<String, String>,
        secs: f64,
    },
    TranslateDocProgress {
        done: usize,
        total: usize,
        chapter: Option<String>,
    },
    TranslateDocDone(crate::translate_ui::DocOutcome),
    TranslateModelsRefreshed(Vec<rumi_translate::engine::InstalledInfo>),
    TranslateDownloadProgress {
        key: String,
        downloaded: u64,
        total: Option<u64>,
    },
    TranslateDownloadDone {
        key: String,
        result: Result<(), String>,
    },
    TranslateDeleteDone {
        key: String,
        result: Result<(), String>,
    },
    TranslateImportDone(Result<String, String>),
    TranslateCatalogFetched(Result<Vec<rumi_translate::download::CatalogEntry>, String>),
}
