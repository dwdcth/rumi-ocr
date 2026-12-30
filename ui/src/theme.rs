//! theme —— Rumi（「如米识图」）明/暗双主题 Design Tokens 与通用状态行组件。

use cpui::{Appearance, Color, Theme, Ui};

/// Rumi 自定义浅色主题：三层冷灰阶（画布 < 卡片 < 标题栏/提示条）+ 统一几何圆角。
pub fn rumi_light_theme() -> Theme {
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
    t.radius_sm = 6.0;
    t.radius = 9.0;
    t.radius_lg = 12.0;
    t
}

/// Rumi 自定义深色主题：匹配三层深板岩灰阶与统一几何圆角。
pub fn rumi_dark_theme() -> Theme {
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
    t.radius_sm = 6.0;
    t.radius = 9.0;
    t.radius_lg = 12.0;
    t
}

pub fn appearance_from_theme(theme: &str) -> Appearance {
    if theme == "light" {
        Appearance::Light
    } else {
        Appearance::Dark
    }
}

/// 页面状态行（设置页 / 插件页 / 识别页共用）。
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
    ui.text(status).text_sm().text_color(color).truncate();
}
