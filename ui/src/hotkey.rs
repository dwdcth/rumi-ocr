//! hotkey —— 全局热键（基于 `cpui-desktop::GlobalShortcuts`）。
//!
//! 跨平台后端：
//! - Linux Wayland：走 XDG `GlobalShortcuts` Portal（需 `~/.local/share/applications/rumi-ocr.desktop`
//!   与 `tray::APP_ID` 一致，并在桌面弹窗中授权）；
//! - Linux X11：走 X11 key grab；
//! - Windows / macOS：原生全局热键。
//!
//! 本模块保留 [`validate`] 校验规则（供设置页保存校验与单测），
//! 并支持通过 [`HotkeyManager::rebind`] 在保存新热键后尝试即时重绑。

use cpui::{Shortcut, Waker};
use cpui_desktop::{Event as ShortcutEvent, GlobalShortcuts};

const MODIFIERS: &[&str] = &[
    "alt", "ctrl", "control", "shift", "super", "meta", "cmd", "command", "option",
];

/// 热键状态行色调（页脚 Badge 显示用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Ok,
    Warn,
    Bad,
}

/// 结构化热键状态，使切语言时底栏热键徽章即时本地化。
#[derive(Debug, Clone, PartialEq, Eq)]
enum HotkeyStatus {
    Init,
    Unavailable(String),
    Invalid(String),
    Unsupported(String),
    RegisteredWayland(String),
    Registered(String),
    RegFailed { hotkey: String, err: String },
    Rejected(String),
}

impl HotkeyStatus {
    fn tone(&self) -> StatusTone {
        match self {
            HotkeyStatus::Init => StatusTone::Warn,
            HotkeyStatus::RegisteredWayland(_) | HotkeyStatus::Registered(_) => StatusTone::Ok,
            _ => StatusTone::Bad,
        }
    }

    fn format_for(&self, lang: &str) -> String {
        use crate::i18n::{self, k};
        match self {
            HotkeyStatus::Init => i18n::ts(lang, k::HOTKEY_INIT).to_string(),
            HotkeyStatus::Unavailable(e) => i18n::fill(i18n::ts(lang, k::HOTKEY_UNAVAILABLE), e),
            HotkeyStatus::Invalid(e) => i18n::fill(i18n::ts(lang, k::HOTKEY_INVALID), e),
            HotkeyStatus::Unsupported(hk) => i18n::fill(i18n::ts(lang, k::HOTKEY_UNSUPPORTED), hk),
            HotkeyStatus::RegisteredWayland(sc) => {
                i18n::fill(i18n::ts(lang, k::HOTKEY_OK_WAYLAND), sc)
            }
            HotkeyStatus::Registered(sc) => i18n::fill(i18n::ts(lang, k::HOTKEY_OK), sc),
            HotkeyStatus::RegFailed { hotkey, err } => {
                i18n::filln(i18n::ts(lang, k::HOTKEY_REG_FAIL), &[hotkey, err])
            }
            HotkeyStatus::Rejected(sc) => {
                i18n::filln(i18n::ts(lang, k::HOTKEY_REJECTED), &[sc, &crate::tray::APP_ID])
            }
        }
    }
}

/// 校验配置串（规则：`+` 分段；末段为主键，其余为修饰键白名单）。
pub fn validate(hotkey: &str) -> Result<(), String> {
    let parts: Vec<&str> = hotkey.split('+').map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(format!("空段：{hotkey:?}"));
    }
    let (mods, keys) = parts.split_at(parts.len() - 1);
    let key = keys[0];
    let key_ok = {
        let up = key.to_uppercase();
        let single = up.chars().count() == 1
            && up.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        let fnkey = up.starts_with('F')
            && up.len() <= 3
            && up[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n));
        single || fnkey
    };
    if !key_ok {
        const WORDS: &[&str] = &[
            "space", "tab", "enter", "escape", "esc", "backspace", "delete", "insert", "home",
            "end", "pageup", "pagedown", "left", "right", "up", "down", "comma", "period",
            "semicolon", "quote", "minus", "equal",
        ];
        if !WORDS.contains(&key.to_lowercase().as_str()) {
            return Err(format!("无法识别的键：{key:?}"));
        }
    }
    for m in mods {
        if !MODIFIERS.contains(&m.to_lowercase().as_str()) {
            return Err(format!("无法识别的修饰键：{m:?}"));
        }
    }
    Ok(())
}

/// 将 Rumi 配置中的热键写法（如 `"alt+q"`、`"Ctrl + Shift + A"`）或 CPUI 写法（`"alt-q"`）
/// 规范化后交给 `cpui::Shortcut::parse`。
pub fn parse_shortcut(raw: &str) -> Option<Shortcut> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = if trimmed.contains('+') {
        trimmed.split('+').map(str::trim).collect()
    } else {
        trimmed.split('-').map(str::trim).collect()
    };
    if parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let mut normalized = Vec::with_capacity(parts.len());
    let last_idx = parts.len() - 1;
    for (i, seg) in parts.iter().enumerate() {
        let lower = seg.to_ascii_lowercase();
        if i < last_idx {
            let mapped = match lower.as_str() {
                "control" | "ctrl" => "ctrl",
                "command" | "cmd" | "meta" | "super" => "super",
                "option" | "alt" => "alt",
                "shift" => "shift",
                "mod" => "mod",
                _ => return None,
            };
            normalized.push(mapped.to_string());
        } else {
            normalized.push(lower);
        }
    }
    Shortcut::parse(&normalized.join("-"))
}

/// 全局热键管理器（由 `RumiApp` 持有，在 `App::update` 懒初始化与轮询事件）。
pub struct HotkeyManager {
    backend: Option<GlobalShortcuts>,
    active: Option<Shortcut>,
    status: HotkeyStatus,
}

impl HotkeyManager {
    pub fn init(waker: Waker, hotkey: &str) -> Self {
        let backend = match GlobalShortcuts::new(crate::tray::APP_ID) {
            Ok(s) => {
                s.wake_with(waker);
                Some(s)
            }
            Err(e) => {
                let status = HotkeyStatus::Unavailable(e.to_string());
                crate::logger::err("hotkey", format!("[hotkey] {}", status.format_for("zh_CN")));
                return Self {
                    backend: None,
                    active: None,
                    status,
                };
            }
        };
        let mut mgr = Self {
            backend,
            active: None,
            status: HotkeyStatus::Init,
        };
        mgr.register_hotkey(hotkey);
        mgr
    }

    pub fn status_for(&self, lang: &str) -> (StatusTone, String) {
        (self.status.tone(), self.status.format_for(lang))
    }

    /// 切换 / 重绑热键（设置页保存后调用，即时生效）。
    pub fn rebind(&mut self, hotkey: &str) {
        if let (Some(backend), Some(prev)) = (&self.backend, self.active.take()) {
            backend.unregister(prev);
        }
        if self.backend.is_none() {
            return;
        }
        self.register_hotkey(hotkey);
    }

    fn register_hotkey(&mut self, hotkey: &str) {
        if let Err(e) = validate(hotkey) {
            self.status = HotkeyStatus::Invalid(e);
            return;
        }
        let Some(shortcut) = parse_shortcut(hotkey) else {
            self.status = HotkeyStatus::Unsupported(hotkey.to_string());
            return;
        };
        let Some(backend) = &self.backend else {
            return;
        };
        let desc = crate::i18n::tt(crate::i18n::k::HOTKEY_DESC);
        match backend.register(shortcut, desc) {
            Ok(()) => {
                self.active = Some(shortcut);
                let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
                self.status = if is_wayland {
                    HotkeyStatus::RegisteredWayland(shortcut.to_string())
                } else {
                    HotkeyStatus::Registered(shortcut.to_string())
                };
                crate::logger::info("hotkey", format!("[hotkey] 已请求注册 {shortcut}"));
            }
            Err(e) => {
                let status = HotkeyStatus::RegFailed {
                    hotkey: hotkey.to_string(),
                    err: e.to_string(),
                };
                crate::logger::err("hotkey", format!("[hotkey] {}", status.format_for("zh_CN")));
                self.status = status;
            }
        }
    }

    /// 排空待处理热键事件；若桌面拒绝了某热键（Wayland Portal），同步更新状态文案。
    pub fn poll_events(&mut self) -> Vec<ShortcutEvent> {
        let Some(backend) = &self.backend else {
            return Vec::new();
        };
        let events: Vec<ShortcutEvent> = backend.events().collect();
        for ev in &events {
            if let ShortcutEvent::Rejected(sc) = ev {
                let status = HotkeyStatus::Rejected(sc.to_string());
                crate::logger::err("hotkey", format!("[hotkey] {}", status.format_for("zh_CN")));
                self.status = status;
                if self.active == Some(*sc) {
                    self.active = None;
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_accepts_umi_default() {
        assert!(validate("alt+q").is_ok());
        assert!(validate("Ctrl + Shift + A").is_ok());
        assert!(validate("F9").is_ok());
        assert!(validate("super+Space").is_ok());
    }

    #[test]
    fn validate_rejects_garbage() {
        assert!(validate("").is_err());
        assert!(validate("alt+").is_err());
        assert!(validate("alt+q+win").is_err());
        assert!(validate("banana+q").is_err());
        assert!(validate("alt+F99").is_err());
    }

    #[test]
    fn parse_shortcut_handles_rumi_and_cpui_formats() {
        assert!(parse_shortcut("alt+q").is_some());
        assert!(parse_shortcut("Ctrl + Shift + A").is_some());
        assert!(parse_shortcut("F9").is_some());
        assert!(parse_shortcut("alt-q").is_some());
        assert!(parse_shortcut("Option+Q").is_some());

        assert!(parse_shortcut("").is_none());
        assert!(parse_shortcut("alt+").is_none());
        assert!(parse_shortcut("banana+q").is_none());
    }
}
