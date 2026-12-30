//! platform —— 应用标识、本地化展示名、剪贴板、堆回收、macOS Dock 显隐、
//! 跨平台关闭窗口快捷键、静默启动判定与 `.desktop` 转义工具。
//!
//! 内部标识（[`APP_ID`]、可执行文件名 `rumi-ui`、macOS `.app` 目录名与
//! [`APP_BUNDLE_ID`]、配置目录 `~/.config/rumi`、Windows 注册表值名
//! [`APP_AUTOSTART_REG_NAME`]）保持恒定不变，仅将用户可见展示名交由 i18n。

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

#[cfg(not(target_os = "macos"))]
use cpui::Key;
use cpui::{Shortcut, Ui};

/// 应用桌面标识（与 `~/.local/share/applications/rumi-ocr.desktop` 严格对齐）。
pub const APP_ID: &str = "rumi-ocr";
/// 英文展示名。
pub const APP_NAME_EN: &str = "Rumi OCR";
/// 中文展示名（仅用于展示层，不修改任何内部标识）。
pub const APP_NAME_ZH: &str = "如米识图";
/// macOS Bundle Identifier / LaunchAgent label。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const APP_BUNDLE_ID: &str = "io.github.dwdcth.rumi-ocr";
/// Windows `HKCU\...\Run` 注册表值名（稳定不变）。
#[cfg_attr(not(windows), allow(dead_code))]
pub const APP_AUTOSTART_REG_NAME: &str = "RumiOCR";

/// 按当前全局语言返回本地化应用显示名（中文「如米识图」，英文 `Rumi OCR`）。
#[inline]
pub fn app_display_name() -> &'static str {
    crate::i18n::tt(crate::i18n::k::APP_NAME)
}

/// 按指定语言代码返回本地化应用显示名。
#[inline]
pub fn app_display_name_for(lang: &str) -> &'static str {
    crate::i18n::ts(lang, crate::i18n::k::APP_NAME)
}

/// 按当前全局语言返回冻结帧选区窗口标题。
#[inline]
pub fn picker_display_name() -> &'static str {
    crate::i18n::tt(crate::i18n::k::APP_PICKER_TITLE)
}

/// 进程级唯一剪贴板（Wayland 下数据源常驻，支持图像/文本）。
pub fn clipboard() -> Result<MutexGuard<'static, arboard::Clipboard>, String> {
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

/// 将关窗与模型卸载后释放的堆内存归还操作系统。
///
/// 必须在 CPUI `Runner::remove` 销毁 `View`/`Renderer`/`FontSystem` 之后调用。
pub fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        unsafe {
            let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// macOS 动态切换 Dock 图标显隐：`Regular(0)` / `Accessory(1)`（`Info.plist` 不设 `LSUIElement`）。
///
/// 仅应在主事件循环线程调用；非 macOS 平台任务栏图标随顶层窗口自动创建/销毁，此处为空操作。
pub fn set_dock_visible(visible: bool) {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::{AnyObject, Bool};
        use objc2::{class, msg_send};

        let target: isize = if visible { 0 } else { 1 };
        unsafe {
            let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let current: isize = msg_send![ns_app, activationPolicy];
            if current != target {
                let _: Bool = msg_send![ns_app, setActivationPolicy: target];
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = visible;
    }
}

/// 唤窗前置激活（仅在主事件循环调用）。
///
/// macOS 14+/15+ 协作式激活下先恢复 `Regular(0)`，当 `force == true` 或之前处于 `Accessory`
/// 态时不因短暂 `isActive == YES` 提前返回；`allow_open_fallback == false`（如由
/// `applicationShouldHandleReopen:` 触发）时跳过 `/usr/bin/open -a` 以避免自激循环。
pub fn activate_app_foreground(force: bool, allow_open_fallback: bool) {
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};

        use objc2::runtime::{AnyObject, Bool};
        use objc2::{class, msg_send, sel};

        static LAST_OPEN_SECS: AtomicU64 = AtomicU64::new(0);

        let (prev_policy, active_before) = unsafe {
            let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let prev_policy: isize = msg_send![ns_app, activationPolicy];
            if prev_policy != 0 {
                let _: Bool = msg_send![ns_app, setActivationPolicy: 0_isize];
            }
            let active: Bool = msg_send![ns_app, isActive];
            let active_bool = active.as_bool();
            if !force && prev_policy == 0 && active_bool {
                return;
            }
            let _: () = msg_send![ns_app, unhide: std::ptr::null::<AnyObject>()];
            let running: *mut AnyObject =
                msg_send![class!(NSRunningApplication), currentApplication];
            if !running.is_null() {
                // AppKit SDK verified: setActivationPolicy: & activateWithOptions: return BOOL,
                // while activateIgnoringOtherApps: returns void (NSApplication.h:212,296 / NSRunningApplication.h:148).
                // NSApplicationActivateAllWindows | NSApplicationActivateIgnoringOtherApps = 3
                let _: Bool = msg_send![running, activateWithOptions: 3_usize];
            }
            let has_activate: Bool = msg_send![ns_app, respondsToSelector: sel!(activate)];
            if has_activate.as_bool() {
                let _: () = msg_send![ns_app, activate];
            }
            let _: () = msg_send![ns_app, activateIgnoringOtherApps: Bool::YES];
            (prev_policy, active_bool)
        };
        if !allow_open_fallback || (active_before && prev_policy == 0) {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let prev = LAST_OPEN_SECS.load(Ordering::Relaxed);
        if now.saturating_sub(prev) < 2 {
            return;
        }
        let bundle = std::env::current_exe().ok().and_then(|exe| {
            crate::ocr_flow::app_bundle_from_exe(&exe)
                .filter(|p| p.exists())
                .or_else(|| {
                    std::fs::canonicalize(&exe)
                        .ok()
                        .and_then(|canon| crate::ocr_flow::app_bundle_from_exe(&canon))
                        .filter(|p| p.exists())
                })
        });
        if let Some(bundle_path) = bundle {
            LAST_OPEN_SECS.store(now, Ordering::Relaxed);
            let _ = Command::new("/usr/bin/open")
                .arg("-a")
                .arg(bundle_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (force, allow_open_fallback);
    }
}

/// 跨平台关闭窗口快捷键：macOS 为 `⌘W`，Windows / Linux 为 `Alt+F4`（不绑定 `Ctrl+W`）。
pub fn close_window_shortcut() -> Shortcut {
    #[cfg(target_os = "macos")]
    {
        Shortcut::command('w')
    }
    #[cfg(not(target_os = "macos"))]
    {
        Shortcut::new(Key::F4).alt()
    }
}

/// 关窗快捷键展示文本。
pub fn close_window_key_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘W"
    } else {
        "Alt+F4"
    }
}

/// 统一关窗快捷键处理：必须调用 `ui.request_close()` 以完整触发 `App::close_requested`
///（包括 close-to-tray、macOS Dock 隐藏与关窗释放内存）。严禁使用 `ui.close_window()`。
pub fn handle_close_window_shortcut(ui: &mut Ui<'_>) -> bool {
    if ui.shortcut_pressed(close_window_shortcut()) {
        ui.request_close();
        true
    } else {
        false
    }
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

/// 检测命令行是否要求静默后台启动。
pub fn has_background_flag<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_ref(), "--background" | "--minimized"))
}

/// 检测命令行是否显式要求前台显示主窗口（逃生参数）。
pub fn has_show_flag<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_ref(), "--show" | "--foreground"))
}

/// 判定本次启动是否应使用 `cpui::run_in_background` 静默驻留托盘。
///
/// 新安装首启（`first_run == true`）绝不隐身；命令行 `--show` / `--foreground` 总是优先显窗。
pub fn should_start_silent<S: AsRef<str>>(
    args: &[S],
    launch_minimized: bool,
    first_run: bool,
) -> bool {
    has_background_flag(args) || (launch_minimized && !first_run && !has_show_flag(args))
}

/// 按 FreeDesktop Desktop Entry Exec 规范转义可执行文件路径。
///
/// 拒绝含 CR/LF/NUL 的异常路径，避免注入额外 `.desktop` 字段。
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub fn escape_desktop_exec(path: &Path) -> Result<String, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| crate::i18n::tt(crate::i18n::k::SYS_ERR_INVALID_PATH).to_string())?;
    if raw.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err(crate::i18n::tt(crate::i18n::k::SYS_ERR_INVALID_PATH).to_string());
    }
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            other => out.push(other),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_follows_language_and_keeps_app_id() {
        assert_eq!(APP_ID, "rumi-ocr");
        assert_eq!(APP_BUNDLE_ID, "io.github.dwdcth.rumi-ocr");
        assert_eq!(app_display_name_for("zh_CN"), "如米识图");
        assert_eq!(app_display_name_for("zh_TW"), "如米识图");
        assert_eq!(app_display_name_for("en_US"), "Rumi OCR");
    }

    #[test]
    fn silent_start_respects_first_run_and_show_escape() {
        let empty: [&str; 0] = [];
        assert!(!should_start_silent(&empty, false, false));
        assert!(!should_start_silent(&empty, true, true), "首启绝不隐身");
        assert!(should_start_silent(&empty, true, false));
        assert!(!should_start_silent(&["--show"], true, false));
        assert!(!should_start_silent(&["--foreground"], true, false));
        assert!(should_start_silent(&["--background"], false, true));
        assert!(should_start_silent(&["--minimized"], false, false));
    }

    #[test]
    fn escape_desktop_exec_handles_special_chars_and_rejects_crlf() {
        let ok = escape_desktop_exec(Path::new(r#"/opt/a"b$c`d%e\f/rumi-ui"#)).unwrap();
        assert_eq!(ok, r#"/opt/a\"b\$c\`d%%e\\f/rumi-ui"#);
        assert!(escape_desktop_exec(Path::new("/opt/bad\nExec=evil")).is_err());
        assert!(escape_desktop_exec(Path::new("/opt/bad\rpath")).is_err());
        assert!(escape_desktop_exec(Path::new("/opt/bad\0path")).is_err());
    }

    #[test]
    fn close_window_shortcut_requests_close_per_platform() {
        struct CloseApp(bool);
        impl cpui::App for CloseApp {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                self.0 |= handle_close_window_shortcut(ui);
            }
        }
        let mut target = cpui::Offscreen::new(320.0, 120.0, 1.0).expect("offscreen");
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut app = CloseApp(false);
        ctx.input.push_shortcut(close_window_shortcut());
        let out = ctx.frame(&mut target, &mut app);
        assert!(app.0, "关窗快捷键应命中");
        assert!(out.request_close, "必须触发 request_close");
        assert!(!out.close_window, "严禁直接触发 close_window 绕过 close_requested");
    }
}
