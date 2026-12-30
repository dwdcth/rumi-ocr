//! rumi-ui：如米识图（Rumi OCR）的 CPUI 0.4.3 桌面壳（纯 CPU 渲染，零 WebKitGTK/GPU 依赖）。
//!
//! 模块职责：
//! - [`platform`]：本地化显示名、剪贴板、`trim_heap()`、macOS Dock 显隐、关窗快捷键与静默启动判定
//! - [`autostart`] / [`desktop_shortcut`]：三平台开机自启与 Linux/Windows 桌面快捷方式
//! - [`theme`]：明/暗双主题 Design Tokens 与统一状态行
//! - [`app`]：`RumiApp` 状态机、壳层布局、生命周期与均衡模式关窗释放内存
//! - [`views`]：拆分后的识别页、设置页与弹窗渲染模块

mod app;
mod autostart;
mod batch;
mod bus;
#[cfg(not(target_os = "macos"))]
mod desktop_shortcut;
mod hotkey;
mod i18n;
mod icon;
mod logger;
mod ocr_flow;
mod picker;
mod platform;
mod plugins_ui;
mod settings;
mod theme;
mod translate_ui;
mod tray;
mod views;

pub use platform::{
    clipboard, copy_image, copy_text, enter_shortcut_label, shift_shortcut_label, shortcut_label,
};
pub use theme::draw_page_status_line;

use cpui_desktop::{Acquired, SingleInstance};

fn main() -> Result<(), cpui::Error> {
    let first_run = !settings::config_path().exists();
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
        Ok(Acquired::Forwarded) => {
            logger::info(
                "instance",
                "[instance] 检测到已有运行实例，已转发唤窗请求并退出".into(),
            );
            return Ok(());
        }
        Err(e) => {
            logger::err("instance", format!("[instance] 单实例锁不可用，继续启动: {e}"));
            None
        }
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch_minimized = settings::get().launch_minimized;
    let silent = platform::should_start_silent(&args, launch_minimized, first_run);
    logger::info(
        "window",
        format!(
            "[window] 启动参数 first_run={first_run} launch_minimized={launch_minimized} silent={silent} args={args:?}"
        ),
    );
    let mut app = app::RumiApp::new(instance);
    let res = if silent {
        app.background_hold = true;
        logger::info("window", "[window] 以静默后台模式启动驻留托盘".into());
        cpui::run_in_background(app.main_window_options(), app)
    } else {
        cpui::run(app.main_window_options(), app)
    };
    if let Err(ref e) = res {
        logger::err("window", format!("[window] 事件循环异常退出: {e}"));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::app::{
        resolve_main_escape, resolve_should_quit, should_remember_normal_size, tab_shortcut_target,
        RumiApp, TAB_BATCH, TAB_MAIN, TAB_PLUGINS, TAB_SETTINGS, TAB_TRANSLATE,
    };
    use super::bus::UiBus;
    use super::ocr_flow::{EngineState, HistoryItem, UiLine};
    use super::views::main_tab::hit_line_box;
    use super::views::settings_tab::{apply_settings_form, SettingsForm};
    use super::{batch, i18n, ocr_flow, settings, theme};
    use super::app::ToastKind;
    use cpui::{Appearance, Rect};
    use rumi_capture::Frame as CaptureFrame;
    use std::collections::HashSet;
    use std::path::PathBuf;

    #[test]
    fn rumi_themes_light_and_dark_differ() {
        let light = theme::rumi_light_theme();
        let dark = theme::rumi_dark_theme();
        assert_ne!(light.background, dark.background);
        assert_ne!(light.accent, dark.accent);
        assert_ne!(light.background, light.surface);
        assert_ne!(light.muted, light.surface);
        assert_ne!(light.border_strong, light.background);
        assert_eq!(theme::appearance_from_theme("light"), Appearance::Light);
        assert_eq!(theme::appearance_from_theme("dark"), Appearance::Dark);
        assert_eq!(theme::appearance_from_theme("other"), Appearance::Dark);
    }

    #[test]
    fn apply_settings_form_returns_theme_for_hot_switch_and_fills_snapshot() {
        let mut st = settings::Settings::default();
        assert_eq!(st.theme, settings::DEFAULT_THEME);
        let (theme_name, lang) = apply_settings_form(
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
        assert_eq!(theme_name, "dark");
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
    fn esc_hide_to_tray_decision() {
        assert!(resolve_main_escape(true, false, false, true, false));
        assert!(!resolve_main_escape(true, false, false, false, false));
        assert!(!resolve_main_escape(true, true, false, true, false));
        assert!(!resolve_main_escape(true, false, true, true, false));
        assert!(!resolve_main_escape(true, false, false, true, true));
        assert!(!resolve_main_escape(false, false, false, true, false));
    }

    #[test]
    fn resolve_should_quit_handles_opened_this_tick_and_background_hold() {
        assert!(resolve_should_quit(true, false, false, false, true, false, true));
        assert!(!resolve_should_quit(false, false, false, false, false, false, false));
        assert!(!resolve_should_quit(false, true, true, false, false, false, false));
        assert!(!resolve_should_quit(false, true, false, true, false, false, true));
        assert!(!resolve_should_quit(false, true, false, false, true, false, true));
        assert!(!resolve_should_quit(false, true, false, false, false, true, true));
        assert!(resolve_should_quit(false, true, false, false, true, true, false));
        assert!(resolve_should_quit(false, true, false, false, false, false, true));
    }

    #[test]
    fn clear_ui_caches_for_tray_releases_bitmaps_and_marks_reload() {
        let mut app = RumiApp::new(None);
        let dir = std::env::temp_dir().join(format!("rumi-tray-cache-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk_png = dir.join("1_0.png");
        std::fs::write(&disk_png, b"fake").unwrap();

        app.set_preview_frame(Some(make_demo_frame(64, 64)));
        app.shot_frame_disk_path = Some((app.shot_frame_gen, 1, disk_png.clone()));
        app.preview_scaled = Some((app.shot_frame_gen, 32, 32, vec![0; 32 * 32 * 4]));
        app.preview_fallback = Some(make_demo_thumb([1, 2, 3]));
        app.batch.qr_bitmap = Some(make_demo_thumb([4, 5, 6]));
        app.batch.qr_png_bytes = Some(vec![1, 2, 3]);
        app.form.log_show = true;
        app.form.log_text = "lots of logs".into();
        app.push_toast("hello", ToastKind::Info);

        app.clear_ui_caches_for_tray();
        assert!(app.preview_scaled.is_none());
        assert!(app.preview_fallback.is_none());
        assert!(app.batch.qr_bitmap.is_none());
        assert!(app.batch.qr_png_bytes.is_some(), "保留 PNG 字节以便重开懒解码");
        assert!(app.form.log_text.is_empty() && !app.form.log_show);
        assert!(app.pending_toasts.is_empty());
        assert!(app.shot_frame.is_none(), "磁盘 PNG 存在且空闲时应释放原图帧");
        assert!(app.reload_shot_frame_on_open);

        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(
            hit_line_box(&lines, 60.0, 40.0),
            Some((2, [40.0, 20.0, 120.0, 60.0]))
        );
        assert_eq!(
            hit_line_box(&lines, 10.0, 10.0),
            Some((1, [0.0, 0.0, 200.0, 100.0]))
        );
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
    fn offscreen_renders_all_tabs() {
        let mut app = RumiApp::new(None);
        app.bus = Some(UiBus::new(app.tx.clone(), cpui::Waker::new(|| {})));
        let mut target = cpui::Offscreen::new(1000.0, 760.0, 1.0)
            .expect("Offscreen 应能找到可用字体（含 CJK）");
        let mut ctx = cpui::Context::new(theme::rumi_light_theme());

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

    fn make_demo_frame(w: u32, h: u32) -> CaptureFrame {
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
        CaptureFrame {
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

        let make_app = |theme_name: &str, lang: &str| {
            i18n::set_lang(lang);
            let mut app = RumiApp::new(None);
            app.bus = Some(UiBus::new(app.tx.clone(), cpui::Waker::new(|| {})));
            app.theme = theme_name.to_string();
            app.lang = lang.to_string();
            app.applied_title_lang = lang.to_string();
            app.form.theme = theme_name.to_string();
            app.form.lang = lang.to_string();
            app.form.saved.theme = theme_name.to_string();
            app.form.saved.lang = lang.to_string();
            app.engine_st = EngineState::Ready;
            app.backend = "xcap".to_string();
            app.caps_text = "region=true fullscreen=true".to_string();
            app.session = "wayland".to_string();
            app
        };

        let render_and_save =
            |app: &mut RumiApp, dark: bool, w: f32, h: f32, filename: &str, settle_ms: u64| {
                let t = if dark {
                    theme::rumi_dark_theme()
                } else {
                    theme::rumi_light_theme()
                };
                let mut target = cpui::Offscreen::new(w, h, 1.0).expect("Offscreen ok");
                let mut ctx = cpui::Context::new(t);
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
                save_snapshot_png(snap, &out_dir.join(filename));
            };

        for (dark, mode) in [(false, "light"), (true, "dark")] {
            let mut app = make_app(mode, "zh_CN");
            app.tab = TAB_MAIN;
            app.set_preview_frame(Some(make_demo_frame(640, 440)));
            let demo_lines = vec![
                UiLine {
                    text: "如米识图 桌面识别引擎 v0.1.0".into(),
                    score: "0.99".into(),
                    box_px: Some([36.0, 18.0, 420.0, 52.0]),
                },
                UiLine {
                    text: "纯 CPU 零 WebKitGTK 渲染，关闭窗口释放内存".into(),
                    score: "0.98".into(),
                    box_px: Some([36.0, 92.0, 566.0, 140.0]),
                },
                UiLine {
                    text: "支持点击预览框反向高亮右侧对应行".into(),
                    score: "0.97".into(),
                    box_px: Some([36.0, 160.0, 516.0, 204.0]),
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
                    summary: "如米识图 桌面识别引擎与超长摘要截断测试".into(),
                    count: 3,
                    png_path: None,
                    thumb: Some(make_demo_thumb([63, 91, 224])),
                    w: 640,
                    h: 440,
                    texts: app.texts.clone(),
                    scores: vec!["0.99".into(); 3],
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
            ];
            app.status = "✅ 区域(原生)识别完成：3 行 · 0.3s".into();
            app.push_toast("已复制到剪贴板", ToastKind::Success);
            render_and_save(&mut app, dark, 1280.0, 800.0, &format!("main_filled_{mode}_zh.png"), 260);

            let mut app = make_app(mode, "zh_CN");
            app.tab = TAB_SETTINGS;
            app.form.port = "4399".into();
            render_and_save(&mut app, dark, 1280.0, 800.0, &format!("settings_{mode}_zh.png"), 0);

            let mut app = make_app(mode, "zh_CN");
            app.tab = TAB_MAIN;
            app.shortcuts_help_open = true;
            app.need_open_shortcuts_dialog = true;
            render_and_save(&mut app, dark, 1280.0, 800.0, &format!("shortcuts_dialog_{mode}_zh.png"), 260);
        }

        // 英文主界面 + 窄屏 720×520 + 权限等待弹窗 + 批量/翻译/插件页
        let mut app_en = make_app("light", "en_US");
        app_en.tab = TAB_MAIN;
        render_and_save(&mut app_en, false, 1280.0, 800.0, "main_empty_light_en.png", 0);

        let mut app_narrow = make_app("light", "zh_CN");
        app_narrow.tab = TAB_SETTINGS;
        render_and_save(&mut app_narrow, false, 720.0, 520.0, "settings_narrow_light_zh.png", 0);

        let mut app_perm = make_app("light", "zh_CN");
        app_perm.tab = TAB_MAIN;
        app_perm.perm_wait.open = true;
        app_perm.perm_wait.need_open_dialog = true;
        app_perm.perm_wait.note = i18n::ts("zh_CN", i18n::k::PERM_STILL_DENIED).to_string();
        render_and_save(&mut app_perm, false, 1280.0, 800.0, "perm_dialog_light_zh.png", 260);

        let mut app_batch = make_app("light", "zh_CN");
        app_batch.tab = TAB_BATCH;
        app_batch.batch.files = vec!["/home/user/docs/report_01.png".into()];
        app_batch.batch.results = Some(vec![batch::BatchFileOut::ok(
            "/home/user/docs/report_01.png".into(),
            vec![vec![UiLine {
                text: "季度同比增长 18.4%".into(),
                score: "0.99".into(),
                box_px: None,
            }]],
            vec![],
            vec![],
            vec![],
        )]);
        render_and_save(&mut app_batch, false, 1280.0, 800.0, "batch_light_zh.png", 0);

        let mut app_tr = make_app("light", "zh_CN");
        app_tr.tab = TAB_TRANSLATE;
        app_tr.translate.source = "如米识图是一款基于纯 CPU 渲染的轻量级桌面识别工具。".into();
        app_tr.translate.recount_source();
        app_tr.translate.result = "Rumi OCR is a lightweight desktop OCR tool powered by pure CPU rendering.".into();
        app_tr.translate.recount_result();
        render_and_save(&mut app_tr, false, 1280.0, 800.0, "translate_light_zh.png", 0);

        let mut app_plugins = make_app("light", "zh_CN");
        app_plugins.tab = TAB_PLUGINS;
        render_and_save(&mut app_plugins, false, 1280.0, 800.0, "plugins_light_zh.png", 0);

        i18n::set_lang("zh_CN");
    }
}
