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
    ///
    /// 内置 `catch_unwind`：若后台线程意外 panic，记录日志并投递
    /// [`AppMsg::BackgroundPanicked`] 复位主线程 busy/loading 状态，避免界面永久卡死。
    pub fn spawn<F>(&self, f: F)
    where
        F: FnOnce(UiBus) + Send + 'static,
    {
        let bus_work = self.clone();
        let bus_err = self.clone();
        std::thread::spawn(move || {
            run_guarded(
                move || f(bus_work),
                move |msg| {
                    crate::logger::err("bus", format!("[bus] 后台任务 panic: {msg}"));
                    bus_err.send(AppMsg::BackgroundPanicked(msg));
                },
            );
        });
    }
}

fn panic_payload_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn run_guarded<F, E>(f: F, on_panic: E)
where
    F: FnOnce(),
    E: FnOnce(String),
{
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        on_panic(panic_payload_message(payload));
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
        silent: bool,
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

    // ── 系统启动 / 桌面集成 / 内存释放 ──
    AutostartUpdated {
        enabled: bool,
        result: Result<(), String>,
    },
    #[cfg(not(target_os = "macos"))]
    DesktopShortcutUpdated {
        enabled: bool,
        result: Result<(), String>,
    },
    MemoryReleased {
        translate_models: usize,
        formula_unloaded: bool,
    },
    BackgroundPanicked(String),
    LogReadyForCopy(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_guarded_catches_panic_and_extracts_message() {
        let mut got = None;
        run_guarded(
            || panic!("boom str"),
            |m| got = Some(m),
        );
        assert_eq!(got.as_deref(), Some("boom str"));

        let mut got2 = None;
        run_guarded(
            || panic!("{}", String::from("boom owned")),
            |m| got2 = Some(m),
        );
        assert_eq!(got2.as_deref(), Some("boom owned"));

        let mut got3 = None;
        run_guarded(
            || std::panic::panic_any(42_u32),
            |m| got3 = Some(m),
        );
        assert_eq!(got3.as_deref(), Some("unknown panic"));
    }
}
