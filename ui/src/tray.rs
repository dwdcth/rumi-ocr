//! tray —— 系统托盘（基于 `cpui-desktop::Tray`）。
//!
//! Linux 上为纯 Rust `zbus` `StatusNotifierItem` + `com.canonical.dbusmenu`：
//! - `item_is_menu = false`：KDE 上支持左键点击托盘直接唤出主窗口（`TrayEvent::Clicked`）；
//! - `set_menu` 按 revision 通知面板更新，语言 / 热键暂停态 / 热键提示变化可直接刷新，
//!   不再存在原 Dioxus/muda 的 OnceCell 冲突、默认灰显及重建断链问题；
//! - `APP_ID` 必须与 `~/.local/share/applications/rumi-ocr.desktop` 文件名严格一致，
//!   否则 Wayland `GlobalShortcuts` Portal 的 `Registry.Register` 会被拒绝。

use cpui::Waker;
use cpui_desktop::{Error, Tray, TrayItem, TrayMenu};

/// 应用桌面标识（与 `~/.local/share/applications/rumi-ocr.desktop` 对齐）。
pub const APP_ID: &str = crate::platform::APP_ID;

/// 托盘菜单项 ID（`TrayEvent::Menu(id)` 匹配用）。
pub const ID_SHOW: &str = "rumi-show";
pub const ID_OCR: &str = "rumi-ocr";
pub const ID_BATCH: &str = "rumi-batch";
pub const ID_HOTKEY_TOGGLE: &str = "rumi-hotkey-toggle";
pub const ID_QUIT: &str = "rumi-quit";

/// 构建本地化托盘菜单：打开主窗口 / 截图 OCR / 批量识别 / 暂停热键(勾选态) / 退出。
pub fn build_menu(hotkey: &str, hotkey_paused: bool) -> TrayMenu {
    use crate::i18n::{self, k};
    let ocr_text = if hotkey_paused {
        i18n::tt(k::TRAY_OCR_PAUSED).to_string()
    } else {
        i18n::fill(i18n::tt(k::TRAY_OCR), hotkey)
    };
    TrayMenu::new()
        .item(TrayItem::new(ID_SHOW, i18n::tt(k::TRAY_SHOW)))
        .separator()
        .item(TrayItem::new(ID_OCR, ocr_text))
        .item(TrayItem::new(ID_BATCH, i18n::tt(k::TRAY_BATCH)))
        .separator()
        .item(TrayItem::new(ID_HOTKEY_TOGGLE, i18n::tt(k::TRAY_PAUSE_HOTKEY)).checked(hotkey_paused))
        .separator()
        .item(TrayItem::new(ID_QUIT, i18n::tt(k::TRAY_QUIT)))
}

/// 在主线程（`App::update`）创建系统托盘并绑定唤醒器。
pub fn create(waker: Waker, hotkey: &str, hotkey_paused: bool) -> Result<Tray, Error> {
    let tray = Tray::new(APP_ID, &crate::icon::tray_bitmap())?;
    tray.wake_with(waker);
    tray.set_tooltip(crate::platform::app_display_name());
    tray.set_menu(&build_menu(hotkey, hotkey_paused));
    Ok(tray)
}

/// 语言 / 热键提示 / 暂停态变化时刷新托盘菜单与 Tooltip（Linux DBusMenu 按 revision 原地通知面板）。
pub fn refresh(tray: &Tray, hotkey: &str, hotkey_paused: bool) {
    tray.set_tooltip(crate::platform::app_display_name());
    tray.set_menu(&build_menu(hotkey, hotkey_paused));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_builds_in_both_languages_and_pause_states() {
        crate::i18n::set_lang("zh_CN");
        let active_zh = build_menu("alt+q", false);
        let paused_zh = build_menu("alt+q", true);
        assert_ne!(active_zh, paused_zh, "暂停态菜单文案与勾选态应不同");

        crate::i18n::set_lang("en_US");
        let active_en = build_menu("ctrl+shift+a", false);
        let paused_en = build_menu("ctrl+shift+a", true);
        assert_ne!(active_en, paused_en);
        assert_ne!(active_zh, active_en, "中英文菜单应不同");

        // 恢复默认语言，避免影响并行单测
        crate::i18n::set_lang("zh_CN");
    }

    #[test]
    fn menu_id_constants_are_distinct() {
        let ids = [ID_SHOW, ID_OCR, ID_BATCH, ID_HOTKEY_TOGGLE, ID_QUIT];
        let set: std::collections::BTreeSet<&str> = ids.into_iter().collect();
        assert_eq!(set.len(), ids.len());
    }
}
