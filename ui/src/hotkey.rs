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

const SHORTCUT_DESC: &str = "Rumi OCR: 区域截图识别";

/// 热键状态行色调（页脚 Badge 显示用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Ok,
    Warn,
    Bad,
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
    status: (StatusTone, String),
}

impl HotkeyManager {
    pub fn init(waker: Waker, hotkey: &str) -> Self {
        let backend = match GlobalShortcuts::new(crate::tray::APP_ID) {
            Ok(s) => {
                s.wake_with(waker);
                Some(s)
            }
            Err(e) => {
                let msg = format!("全局热键不可用：{e}，可用托盘菜单触发");
                crate::logger::err("hotkey", format!("[hotkey] {msg}"));
                return Self {
                    backend: None,
                    active: None,
                    status: (StatusTone::Bad, msg),
                };
            }
        };
        let mut mgr = Self {
            backend,
            active: None,
            status: (StatusTone::Warn, "全局热键初始化中…".into()),
        };
        mgr.register_hotkey(hotkey);
        mgr
    }

    pub fn status(&self) -> (StatusTone, &str) {
        (self.status.0, &self.status.1)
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
            self.status = (StatusTone::Bad, format!("热键配置无效（{e}），可用托盘菜单触发"));
            return;
        }
        let Some(shortcut) = parse_shortcut(hotkey) else {
            self.status = (
                StatusTone::Bad,
                format!("热键 {hotkey} 暂不被 CPUI 快捷键格式支持，可用托盘菜单触发"),
            );
            return;
        };
        let Some(backend) = &self.backend else {
            return;
        };
        match backend.register(shortcut, SHORTCUT_DESC) {
            Ok(()) => {
                self.active = Some(shortcut);
                let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
                if is_wayland {
                    self.status = (
                        StatusTone::Ok,
                        format!("全局热键 {shortcut} 已注册（Wayland Portal）"),
                    );
                } else {
                    self.status = (StatusTone::Ok, format!("全局热键 {shortcut} 已生效"));
                }
                crate::logger::info("hotkey", format!("[hotkey] 已请求注册 {shortcut}"));
            }
            Err(e) => {
                let msg = format!("热键 {hotkey} 注册失败（{e}），可用托盘菜单触发");
                self.status = (StatusTone::Bad, msg.clone());
                crate::logger::err("hotkey", format!("[hotkey] {msg}"));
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
                let msg = format!(
                    "热键 {sc} 被桌面拒绝（需 ~/.local/share/applications/{}.desktop 并在弹窗中允许）",
                    crate::tray::APP_ID
                );
                self.status = (StatusTone::Bad, msg.clone());
                crate::logger::err("hotkey", format!("[hotkey] {msg}"));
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
