//! views::settings_tab —— 设置页表单缓存、系统启动/快捷方式卡片与保存逻辑。
//!
//! 关键工程纪律：
//! - `SettingsForm` 缓存 `saved: settings::Settings`、`cfg_path` 与 `log_path`，
//!   渲染期 `is_dirty()` 零全局锁竞争、零文件元信息重复查询；
//! - 首帧外部开机自启 / 桌面快捷方式状态同步仅限 `#[cfg(unix)]`（纯 `Path::is_file()`），
//!   严禁在 UI 帧内调用 Windows `reg.exe` 或 `powershell.exe`；
//! - 所有单行 `text_input` 统一接入 `.submitted()` 支持回车保存。

use cpui::{FileDialog, IconName, Shortcut, Ui};

use crate::app::{RumiApp, ToastKind, TAB_PLUGINS};
use crate::bus::AppMsg;
use crate::hotkey::StatusTone;
use crate::ocr_flow::EngineState;
use crate::{autostart, i18n, logger, platform, plugins_ui, settings, theme, translate_ui};

/// 设置页"保存 → 生效"纯函数层（保持与既有单测一致的签名与语义）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_settings_form(
    st: &mut settings::Settings,
    hotkey: &str,
    port: u16,
    lang: &str,
    theme_name: &str,
    ignore_rules: Vec<String>,
    notify: bool,
    sound: bool,
    picker_mode: &str,
) -> (String, String) {
    st.hotkey = hotkey.trim().to_string();
    st.http_port = port;
    st.lang = lang.to_string();
    st.theme = theme_name.to_string();
    st.ignore_rules = ignore_rules;
    st.notify = notify;
    st.sound = sound;
    st.frameless = false;
    st.picker_mode = picker_mode.to_string();
    (theme_name.to_string(), lang.to_string())
}

pub(crate) struct SettingsForm {
    pub(crate) saved: settings::Settings,
    pub(crate) cfg_path: String,
    pub(crate) log_path: String,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) sys_synced: bool,

    pub(crate) hotkey: String,
    pub(crate) port: String,
    pub(crate) lang: String,
    pub(crate) theme: String,
    pub(crate) picker_mode: String,
    pub(crate) close_action: String,
    pub(crate) notify: bool,
    pub(crate) sound: bool,
    pub(crate) hide_on_capture: bool,
    pub(crate) launch_at_login: bool,
    pub(crate) launch_minimized: bool,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) desktop_shortcut: bool,
    pub(crate) ignore_text: String,
    pub(crate) log_show: bool,
    pub(crate) log_text: String,
    pub(crate) tr_engine: String,
    pub(crate) tr_compute: String,
    pub(crate) tr_polish: bool,
    pub(crate) tr_auto_ocr: bool,
    pub(crate) tr_doc_layout: String,
    pub(crate) tr_deepl_key: String,
    pub(crate) tr_deepl_pro: bool,
    pub(crate) tr_deeplx_url: String,
    pub(crate) tr_openai_base: String,
    pub(crate) tr_openai_key: String,
    pub(crate) tr_openai_model: String,
    pub(crate) tr_glossary: String,
    pub(crate) tr_mirror_argos: String,
    pub(crate) tr_mirror_hf: String,
    pub(crate) tr_mirror_github: String,
}

impl SettingsForm {
    pub(crate) fn from_settings() -> Self {
        let s = settings::get();
        let tr = &s.translate;
        Self {
            cfg_path: settings::config_path().display().to_string(),
            log_path: logger::log_path().display().to_string(),
            sys_synced: false,

            hotkey: s.hotkey.clone(),
            port: s.http_port.to_string(),
            lang: s.lang.clone(),
            theme: s.theme.clone(),
            picker_mode: s.picker_mode.clone(),
            close_action: if s.close_to_tray {
                "tray".to_string()
            } else {
                "quit".to_string()
            },
            notify: s.notify,
            sound: s.sound,
            hide_on_capture: s.hide_on_capture,
            launch_at_login: s.launch_at_login,
            launch_minimized: s.launch_minimized,
            desktop_shortcut: s.desktop_shortcut,
            ignore_text: s.ignore_rules.join("\n"),
            log_show: false,
            log_text: String::new(),
            tr_engine: tr.engine.clone(),
            tr_compute: tr.compute.clone(),
            tr_polish: tr.polish,
            tr_auto_ocr: tr.auto_ocr,
            tr_doc_layout: tr.doc_layout.clone(),
            tr_deepl_key: tr.deepl_api_key.clone(),
            tr_deepl_pro: tr.deepl_pro,
            tr_deeplx_url: tr.deeplx_url.clone(),
            tr_openai_base: tr.openai_base_url.clone(),
            tr_openai_key: tr.openai_api_key.clone(),
            tr_openai_model: tr.openai_model.clone(),
            tr_glossary: tr.glossary.clone(),
            tr_mirror_argos: tr.mirror_argos.clone(),
            tr_mirror_hf: tr.mirror_hf.clone(),
            tr_mirror_github: tr.mirror_github.clone(),
            saved: s,
        }
    }

    /// 检测表单中是否存在尚未写入磁盘的更改（纯内存对比缓存快照，零锁竞争）。
    ///
    /// 注意：`launch_at_login` / `launch_minimized` / `desktop_shortcut` 均在切换瞬间即时持久化，
    /// 因此刻意不纳入表单脏状态判定。
    pub(crate) fn is_dirty(&self) -> bool {
        let s = &self.saved;
        let tr = &s.translate;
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

    #[cfg(unix)]
    fn sync_unix_external_state(&mut self) {
        if self.sys_synced {
            return;
        }
        self.sys_synced = true;
        let auto_on = autostart::is_enabled();
        self.launch_at_login = auto_on;
        self.saved.launch_at_login = auto_on;
        #[cfg(target_os = "linux")]
        {
            let sc_on = crate::desktop_shortcut::is_enabled();
            self.desktop_shortcut = sc_on;
            self.saved.desktop_shortcut = sc_on;
        }
    }
}

pub(crate) fn render(app: &mut RumiApp, ui: &mut Ui<'_>) {
    // 日志导出文件对话框结果已在 App::ui 顶层统一轮询
    #[cfg(unix)]
    app.form.sync_unix_external_state();

    let lang = app.lang.clone();
    let t = |k: &'static str| i18n::ts(&lang, k);
    let cfg_path = app.form.cfg_path.clone();
    let log_path_str = app.form.log_path.clone();
    let load_warn = settings::load_warning();
    let pid = plugins_ui::active_worker_pid();

    let (eng_title, eng_sub, eng_tone) = if app.engine_text.starts_with("plugin:") {
        match pid {
            Some(p) => (
                app.engine_text.clone(),
                i18n::fill(t(i18n::k::ENGINE_RUNNING), p),
                StatusTone::Ok,
            ),
            None => (
                app.engine_text.clone(),
                t(i18n::k::ENGINE_CONFIGURED).to_string(),
                StatusTone::Warn,
            ),
        }
    } else {
        let (tone, sub) = match &app.engine_st {
            EngineState::Ready => (StatusTone::Ok, t(i18n::k::ENG_READY).to_string()),
            EngineState::Init => (StatusTone::Warn, t(i18n::k::ENG_CARD_INIT).to_string()),
            EngineState::Busy => (StatusTone::Warn, t(i18n::k::ENG_BUSY).to_string()),
            EngineState::Error(e) => (StatusTone::Bad, i18n::fill(t(i18n::k::ENG_ERROR), e)),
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
    let is_dirty = app.form.is_dirty();
    let narrow = ui.window_size().0 < 920.0;
    let label_w = if narrow { 112.0 } else { 160.0 };
    let mut trigger_save = false;

    let field_row = |ui: &mut Ui<'_>,
                     label: &str,
                     hint: Option<&str>,
                     render_ctrl: &mut dyn FnMut(&mut Ui<'_>)| {
        if narrow {
            ui.column().w_fill().gap(4).children(|ui| {
                ui.row().w_fill().gap(10).items_center().children(|ui| {
                    ui.text(label).w(label_w).text_sm();
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        render_ctrl(ui);
                    });
                });
                if let Some(h) = hint {
                    ui.text(h).text_sm().muted();
                }
            });
        } else {
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                ui.text(label).w(label_w);
                render_ctrl(ui);
                if let Some(h) = hint {
                    ui.text(h).text_sm().muted();
                }
            });
        }
    };

    ui.column().w_fill().gap(12).children(|ui| {
        // 页头 + 未保存标记 + 快速保存（路径放在副行，确保 720px 窄屏保存按钮不被挤出）
        ui.column().w_fill().gap(4).children(|ui| {
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                ui.title(t(i18n::k::PAGE_SETTINGS));
                if is_dirty {
                    ui.badge(t(i18n::k::SET_UNSAVED)).warning();
                }
                ui.spacer();
                if ui
                    .button(t(i18n::k::SET_SAVE))
                    .icon(IconName::Save)
                    .primary()
                    .small()
                    .tooltip(platform::shortcut_label("S"))
                    .clicked()
                {
                    trigger_save = true;
                }
            });
            ui.text(i18n::fill(t(i18n::k::SET_CONFIG_FILE), cfg_path))
                .text_sm()
                .muted()
                .mono()
                .truncate();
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
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(format!("{} · {eng_title}", t(i18n::k::SET_ENGINE)))
                        .font_semibold()
                        .truncate();
                    ui.text(eng_sub).text_sm().muted().truncate();
                });
                if ui
                    .button(t(i18n::k::SET_MANAGE_ENGINE))
                    .small()
                    .outline()
                    .clicked()
                {
                    app.tab = TAB_PLUGINS;
                    if let Some(bus) = &app.bus {
                        app.plugins
                            .request_load_if_needed(bus, &mut app.page_status);
                    }
                }
            });
        });

        theme::draw_page_status_line(ui, &app.settings_status);
        if let Some(w) = load_warn {
            let warn_color = ui.theme().warning;
            ui.text(w).text_sm().text_color(warn_color);
        }

        // 卡片 2：常规、热键与截图
        ui.card().w_fill().p(14).gap(10).children(|ui| {
            ui.heading(t(i18n::k::SET_SEC_GENERAL));
            let hk_hint = i18n::fill(t(i18n::k::SET_HOTKEY_HINT), &app.hotkey_hint);
            field_row(ui, t(i18n::k::SET_HOTKEY), Some(&hk_hint), &mut |ui| {
                let inp = ui.text_input(&mut app.form.hotkey).mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(220).submitted()
                };
            });

            field_row(
                ui,
                t(i18n::k::SET_PORT),
                Some(t(i18n::k::SET_PORT_HINT)),
                &mut |ui| {
                    let inp = ui.text_input(&mut app.form.port).mono();
                    trigger_save |= if narrow {
                        inp.w_fill().submitted()
                    } else {
                        inp.w(220).submitted()
                    };
                },
            );

            field_row(
                ui,
                t(i18n::k::SET_LANG),
                Some(t(i18n::k::SET_LANG_HINT)),
                &mut |ui| {
                    let sel = ui.select(&mut app.form.lang, &lang_opts);
                    if narrow {
                        let _ = sel.w_fill();
                    } else {
                        let _ = sel.w(220);
                    }
                },
            );

            field_row(ui, t(i18n::k::SET_THEME), None, &mut |ui| {
                let sel = ui.select(&mut app.form.theme, &theme_opts);
                let changed = if narrow {
                    sel.w_fill().changed()
                } else {
                    sel.w(220).changed()
                };
                if changed {
                    let v = app.form.theme.clone();
                    match settings::update(|s| {
                        s.theme = v.clone();
                        Ok(())
                    }) {
                        Ok(()) => {
                            app.form.saved.theme = v.clone();
                            app.theme = v.clone();
                            ui.set_appearance(theme::appearance_from_theme(&v));
                            let msg = if v == "light" {
                                t(i18n::k::TOAST_THEME_LIGHT)
                            } else {
                                t(i18n::k::TOAST_THEME_DARK)
                            };
                            app.push_toast(msg, ToastKind::Info);
                        }
                        Err(e) => {
                            let prev = app.form.saved.theme.clone();
                            app.form.theme = prev.clone();
                            app.theme = prev.clone();
                            ui.set_appearance(theme::appearance_from_theme(&prev));
                            let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                            app.settings_status = msg.clone();
                            app.push_toast(msg, ToastKind::Danger);
                        }
                    }
                }
            });

            field_row(
                ui,
                t(i18n::k::SET_PICKER),
                Some(t(i18n::k::SET_PICKER_HINT)),
                &mut |ui| {
                    let sel = ui.select(&mut app.form.picker_mode, &picker_opts);
                    let changed = if narrow {
                        sel.w_fill().changed()
                    } else {
                        sel.w(220).changed()
                    };
                    if changed {
                        let v = app.form.picker_mode.clone();
                        match settings::update(|s| {
                            s.picker_mode = v.clone();
                            Ok(())
                        }) {
                            Ok(()) => {
                                app.form.saved.picker_mode = v;
                                app.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                            }
                            Err(e) => {
                                app.form.picker_mode = app.form.saved.picker_mode.clone();
                                let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                                app.settings_status = msg.clone();
                                app.push_toast(msg, ToastKind::Danger);
                            }
                        }
                    }
                },
            );

            field_row(
                ui,
                t(i18n::k::SET_CLOSE_ACTION),
                Some(t(i18n::k::SET_CLOSE_HINT)),
                &mut |ui| {
                    let sel = ui.select(&mut app.form.close_action, &close_opts);
                    let changed = if narrow {
                        sel.w_fill().changed()
                    } else {
                        sel.w(220).changed()
                    };
                    if changed {
                        let to_tray = app.form.close_action == "tray";
                        match settings::update(|s| {
                            s.close_to_tray = to_tray;
                            Ok(())
                        }) {
                            Ok(()) => {
                                app.close_to_tray = to_tray;
                                app.form.saved.close_to_tray = to_tray;
                                app.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                            }
                            Err(e) => {
                                let prev = app.form.saved.close_to_tray;
                                app.close_to_tray = prev;
                                app.form.close_action = if prev { "tray" } else { "quit" }.to_string();
                                let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                                app.settings_status = msg.clone();
                                app.push_toast(msg, ToastKind::Danger);
                            }
                        }
                    }
                },
            );

            ui.separator();
            ui.flow().w_fill().gap(18).children(|ui| {
                if ui
                    .switch(&mut app.form.notify, t(i18n::k::SET_NOTIFY))
                    .tooltip(t(i18n::k::SET_NOTIFY_HINT))
                    .changed()
                {
                    let on = app.form.notify;
                    match settings::update(|s| {
                        s.notify = on;
                        Ok(())
                    }) {
                        Ok(()) => {
                            app.form.saved.notify = on;
                            app.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                        }
                        Err(e) => {
                            app.form.notify = app.form.saved.notify;
                            let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                            app.settings_status = msg.clone();
                            app.push_toast(msg, ToastKind::Danger);
                        }
                    }
                }
                if ui
                    .switch(&mut app.form.sound, t(i18n::k::SET_SOUND))
                    .tooltip(t(i18n::k::SET_SOUND_HINT))
                    .changed()
                {
                    let on = app.form.sound;
                    match settings::update(|s| {
                        s.sound = on;
                        Ok(())
                    }) {
                        Ok(()) => {
                            app.form.saved.sound = on;
                            app.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                        }
                        Err(e) => {
                            app.form.sound = app.form.saved.sound;
                            let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                            app.settings_status = msg.clone();
                            app.push_toast(msg, ToastKind::Danger);
                        }
                    }
                }
                if ui
                    .switch(
                        &mut app.form.hide_on_capture,
                        t(i18n::k::SET_HIDE_ON_CAPTURE),
                    )
                    .tooltip(t(i18n::k::SET_HIDE_ON_CAPTURE_HINT))
                    .changed()
                {
                    let on = app.form.hide_on_capture;
                    match settings::update(|s| {
                        s.hide_on_capture = on;
                        Ok(())
                    }) {
                        Ok(()) => {
                            app.form.saved.hide_on_capture = on;
                            app.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                        }
                        Err(e) => {
                            app.form.hide_on_capture = app.form.saved.hide_on_capture;
                            let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                            app.settings_status = msg.clone();
                            app.push_toast(msg, ToastKind::Danger);
                        }
                    }
                }
            });

            ui.separator();
            ui.text(t(i18n::k::SET_SEC_FILTER)).font_semibold().text_sm();
            ui.textarea(&mut app.form.ignore_text)
                .placeholder(t(i18n::k::SET_IGNORE_PLACEHOLDER))
                .multiline(4)
                .w_fill();
            ui.text(t(i18n::k::SET_IGNORE_HINT)).text_sm().muted();
        });

        // 卡片 3：系统启动与桌面集成（macOS 编译期隐藏桌面快捷方式开关）
        ui.card().w_fill().p(14).gap(10).children(|ui| {
            ui.heading(t(i18n::k::SET_SEC_SYSTEM));
            ui.flow().w_fill().gap(18).children(|ui| {
                if ui
                    .switch(
                        &mut app.form.launch_at_login,
                        t(i18n::k::SET_LAUNCH_AT_LOGIN),
                    )
                    .tooltip(t(i18n::k::SET_LAUNCH_AT_LOGIN_HINT))
                    .changed()
                {
                    let on = app.form.launch_at_login;
                    let minimized = app.form.launch_minimized;
                    if let Some(bus) = app.bus.clone() {
                        bus.spawn(move |bus| {
                            let result = autostart::set_enabled(on, minimized);
                            bus.send(AppMsg::AutostartUpdated { enabled: on, result });
                        });
                    } else {
                        app.form.launch_at_login = !on;
                        let msg = t(i18n::k::ERR_BUS_UNAVAILABLE).to_string();
                        app.settings_status = format!("{}{msg}", t(i18n::k::ERR_MARK));
                        app.push_toast(msg, ToastKind::Danger);
                    }
                }
                if ui
                    .switch(
                        &mut app.form.launch_minimized,
                        t(i18n::k::SET_LAUNCH_MINIMIZED),
                    )
                    .tooltip(t(i18n::k::SET_LAUNCH_MINIMIZED_HINT))
                    .changed()
                {
                    let minimized = app.form.launch_minimized;
                    match settings::update(|s| {
                        s.launch_minimized = minimized;
                        Ok(())
                    }) {
                        Ok(()) => {
                            app.form.saved.launch_minimized = minimized;
                            if app.form.launch_at_login {
                                if let Some(bus) = app.bus.clone() {
                                    bus.spawn(move |bus| {
                                        let result = autostart::set_enabled(true, minimized);
                                        bus.send(AppMsg::AutostartUpdated {
                                            enabled: true,
                                            result,
                                        });
                                    });
                                } else {
                                    let msg = t(i18n::k::ERR_BUS_UNAVAILABLE).to_string();
                                    app.settings_status = format!("{}{msg}", t(i18n::k::ERR_MARK));
                                    app.push_toast(msg, ToastKind::Danger);
                                }
                            } else {
                                app.push_toast(t(i18n::k::TOAST_SAVED), ToastKind::Success);
                            }
                        }
                        Err(e) => {
                            app.form.launch_minimized = app.form.saved.launch_minimized;
                            let msg = format!("{}{e}", t(i18n::k::ERR_MARK));
                            app.settings_status = msg.clone();
                            app.push_toast(msg, ToastKind::Danger);
                        }
                    }
                }
                #[cfg(not(target_os = "macos"))]
                if ui
                    .switch(
                        &mut app.form.desktop_shortcut,
                        t(i18n::k::SET_DESKTOP_SHORTCUT),
                    )
                    .tooltip(t(i18n::k::SET_DESKTOP_SHORTCUT_HINT))
                    .changed()
                {
                    let on = app.form.desktop_shortcut;
                    if let Some(bus) = app.bus.clone() {
                        bus.spawn(move |bus| {
                            let result = crate::desktop_shortcut::set_enabled(on);
                            bus.send(AppMsg::DesktopShortcutUpdated { enabled: on, result });
                        });
                    } else {
                        app.form.desktop_shortcut = !on;
                        let msg = t(i18n::k::ERR_BUS_UNAVAILABLE).to_string();
                        app.settings_status = format!("{}{msg}", t(i18n::k::ERR_MARK));
                        app.push_toast(msg, ToastKind::Danger);
                    }
                }
            });
            ui.text(t(i18n::k::SET_TRAY_MEM_HINT)).text_sm().muted();
        });

        // 卡片 4：翻译引擎与镜像
        ui.card().w_fill().p(14).gap(10).children(|ui| {
            ui.heading(t(i18n::k::SET_SEC_TRANSLATE));
            let tr_engine_opts = [
                (
                    "offline".to_string(),
                    t(translate_ui::tr::ENGINE_OFFLINE).to_string(),
                ),
                (
                    "google".to_string(),
                    t(translate_ui::tr::ENGINE_GOOGLE).to_string(),
                ),
                (
                    "microsoft".to_string(),
                    t(translate_ui::tr::ENGINE_MICROSOFT).to_string(),
                ),
                (
                    "deepl".to_string(),
                    t(translate_ui::tr::ENGINE_DEEPL).to_string(),
                ),
                (
                    "deeplx".to_string(),
                    t(translate_ui::tr::ENGINE_DEEPLX).to_string(),
                ),
                (
                    "openai".to_string(),
                    t(translate_ui::tr::ENGINE_OPENAI).to_string(),
                ),
            ];
            let tr_compute_opts = [
                (
                    "int8".to_string(),
                    t(translate_ui::tr::SET_COMPUTE_INT8).to_string(),
                ),
                (
                    "float32".to_string(),
                    t(translate_ui::tr::SET_COMPUTE_FLOAT32).to_string(),
                ),
            ];
            let tr_layout_opts = [
                (
                    "inline".to_string(),
                    t(translate_ui::tr::SET_LAYOUT_INLINE).to_string(),
                ),
                (
                    "page".to_string(),
                    t(translate_ui::tr::SET_LAYOUT_PAGE).to_string(),
                ),
                (
                    "only".to_string(),
                    t(translate_ui::tr::SET_LAYOUT_ONLY).to_string(),
                ),
            ];
            field_row(ui, t(translate_ui::tr::SET_ENGINE), None, &mut |ui| {
                let sel = ui.select(&mut app.form.tr_engine, &tr_engine_opts);
                let _ = if narrow { sel.w_fill() } else { sel.w(220) };
            });
            field_row(ui, t(translate_ui::tr::SET_COMPUTE), None, &mut |ui| {
                let sel = ui.select(&mut app.form.tr_compute, &tr_compute_opts);
                let _ = if narrow { sel.w_fill() } else { sel.w(220) };
            });
            field_row(ui, t(translate_ui::tr::SET_LAYOUT), None, &mut |ui| {
                let sel = ui.select(&mut app.form.tr_doc_layout, &tr_layout_opts);
                let _ = if narrow { sel.w_fill() } else { sel.w(220) };
            });
            ui.flow().w_fill().gap(18).children(|ui| {
                ui.switch(&mut app.form.tr_polish, t(translate_ui::tr::SET_POLISH));
                ui.switch(&mut app.form.tr_auto_ocr, t(translate_ui::tr::SET_AUTO_OCR));
            });

            field_row(ui, t(translate_ui::tr::SET_DEEPL_KEY), None, &mut |ui| {
                let inp = ui
                    .text_input(&mut app.form.tr_deepl_key)
                    .password()
                    .revealable();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(280).submitted()
                };
                ui.checkbox(
                    &mut app.form.tr_deepl_pro,
                    t(translate_ui::tr::SET_DEEPL_PRO),
                );
            });
            field_row(ui, t(translate_ui::tr::SET_DEEPLX_URL), None, &mut |ui| {
                let inp = ui.text_input(&mut app.form.tr_deeplx_url).mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(320).submitted()
                };
            });
            field_row(ui, t(translate_ui::tr::SET_OPENAI_BASE), None, &mut |ui| {
                let inp = ui.text_input(&mut app.form.tr_openai_base).mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(320).submitted()
                };
            });
            field_row(ui, t(translate_ui::tr::SET_OPENAI_KEY), None, &mut |ui| {
                let inp = ui
                    .text_input(&mut app.form.tr_openai_key)
                    .password()
                    .revealable();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(320).submitted()
                };
            });
            field_row(ui, t(translate_ui::tr::SET_OPENAI_MODEL), None, &mut |ui| {
                let inp = ui.text_input(&mut app.form.tr_openai_model).mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(220).submitted()
                };
            });
            ui.text(t(translate_ui::tr::SET_GLOSSARY))
                .font_semibold()
                .text_sm();
            ui.textarea(&mut app.form.tr_glossary)
                .placeholder(t(translate_ui::tr::SET_GLOSSARY_PH))
                .multiline(3)
                .w_fill();
            ui.text(t(translate_ui::tr::SET_MIRROR))
                .font_semibold()
                .text_sm();
            field_row(ui, t(translate_ui::tr::SET_MIRROR_ARGOS), None, &mut |ui| {
                let inp = ui
                    .text_input(&mut app.form.tr_mirror_argos)
                    .placeholder(t(translate_ui::tr::SET_MIRROR_PH))
                    .mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(320).submitted()
                };
            });
            field_row(ui, t(translate_ui::tr::SET_MIRROR_HF), None, &mut |ui| {
                let inp = ui
                    .text_input(&mut app.form.tr_mirror_hf)
                    .placeholder(t(translate_ui::tr::SET_MIRROR_PH))
                    .mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(320).submitted()
                };
            });
            field_row(ui, t(translate_ui::tr::SET_MIRROR_GITHUB), None, &mut |ui| {
                let inp = ui
                    .text_input(&mut app.form.tr_mirror_github)
                    .placeholder(t(translate_ui::tr::SET_MIRROR_PH))
                    .mono();
                trigger_save |= if narrow {
                    inp.w_fill().submitted()
                } else {
                    inp.w(320).submitted()
                };
            });

            ui.row().gap(8).children(|ui| {
                if ui
                    .button(t(i18n::k::SET_SAVE))
                    .icon(IconName::Save)
                    .primary()
                    .tooltip(platform::shortcut_label("S"))
                    .clicked()
                {
                    trigger_save = true;
                }
                if ui.button(t(i18n::k::SET_EFFECT)).outline().clicked() {
                    app.settings_status = t(i18n::k::SET_EFFECT_TIP).to_string();
                }
            });
        });

        // 卡片 5：运行日志（折叠置于底部）
        ui.card().w_fill().p(14).gap(10).children(|ui| {
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.heading(t(i18n::k::SET_LOG_TITLE));
                    ui.text(t(i18n::k::SET_LOG_HINT)).text_sm().muted();
                });
                ui.spacer();
                let view_lbl = if app.form.log_show {
                    t(i18n::k::SET_LOG_HIDE)
                } else {
                    t(i18n::k::SET_LOG_VIEW)
                };
                if ui.button(view_lbl).small().outline().clicked() {
                    if app.form.log_show {
                        app.form.log_show = false;
                        app.form.log_text.clear();
                    } else {
                        app.form.log_text = logger::tail(64 * 1024);
                        if app.form.log_text.is_empty() {
                            app.form.log_text = t(i18n::k::SET_LOG_EMPTY).to_string();
                        }
                        app.form.log_show = true;
                    }
                }
                if ui
                    .button(t(i18n::k::SET_LOG_COPY))
                    .icon(IconName::Copy)
                    .small()
                    .outline()
                    .clicked()
                {
                    if let Some(bus) = app.bus.clone() {
                        bus.spawn(|bus| {
                            let text = logger::read_all();
                            bus.send(AppMsg::LogReadyForCopy(text));
                        });
                    } else {
                        match platform::copy_text(&logger::read_all()) {
                            Ok(()) => {
                                app.settings_status = t(i18n::k::SET_LOG_COPIED).to_string();
                                app.push_toast(t(i18n::k::TOAST_COPIED), ToastKind::Success);
                            }
                            Err(e) => {
                                let msg = i18n::fill(t(i18n::k::SET_LOG_EXPORT_FAIL), e);
                                app.settings_status = msg.clone();
                                app.push_toast(msg, ToastKind::Danger);
                            }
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
            if app.form.log_show {
                ui.textarea(&mut app.form.log_text)
                    .read_only()
                    .mono()
                    .multiline(10)
                    .w_fill();
                ui.text(i18n::fill(t(i18n::k::SET_LOG_FILE), log_path_str))
                    .text_sm()
                    .muted()
                    .mono();
            }
        });
    });

    if trigger_save
        || (!app.win_picker.open
            && !app.perm_wait.open
            && !app.shortcuts_help_open
            && ui.shortcut_pressed(Shortcut::command('s')))
    {
        save_settings_form(app, ui);
    }
}

fn save_settings_form(app: &mut RumiApp, ui: &mut Ui<'_>) {
    let hotkey_v = app.form.hotkey.clone();
    let port_v = app.form.port.clone();
    let lang_v = app.form.lang.clone();
    let theme_v = app.form.theme.clone();
    let picker_v = app.form.picker_mode.clone();
    let notify_v = app.form.notify;
    let sound_v = app.form.sound;
    let old_lang = app.form.saved.lang.clone();
    let ignore_rules = settings::parse_ignore_textarea(&app.form.ignore_text);
    let bad = settings::bad_ignore_rules(&ignore_rules);

    let Ok(port_n) = port_v.trim().parse::<u16>() else {
        let msg = i18n::ts(&app.lang, i18n::k::SET_ERR_PORT_NUM).to_string();
        app.settings_status = msg.clone();
        app.push_toast(msg, ToastKind::Danger);
        return;
    };
    if port_n == 0 {
        let msg = i18n::ts(&app.lang, i18n::k::SET_ERR_PORT_RANGE).to_string();
        app.settings_status = msg.clone();
        app.push_toast(msg, ToastKind::Danger);
        return;
    }
    if let Err(e) = crate::hotkey::validate(hotkey_v.trim()) {
        let msg = i18n::fill(i18n::ts(&app.lang, i18n::k::SET_ERR_HOTKEY), e);
        app.settings_status = msg.clone();
        app.push_toast(msg, ToastKind::Danger);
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
        st.hide_on_capture = app.form.hide_on_capture;
        st.launch_at_login = app.form.launch_at_login;
        st.launch_minimized = app.form.launch_minimized;
        #[cfg(not(target_os = "macos"))]
        {
            st.desktop_shortcut = app.form.desktop_shortcut;
        }
        st.translate.engine = app.form.tr_engine.clone();
        st.translate.compute = app.form.tr_compute.clone();
        st.translate.polish = app.form.tr_polish;
        st.translate.auto_ocr = app.form.tr_auto_ocr;
        st.translate.doc_layout = app.form.tr_doc_layout.clone();
        st.translate.deepl_api_key = app.form.tr_deepl_key.clone();
        st.translate.deepl_pro = app.form.tr_deepl_pro;
        st.translate.deeplx_url = app.form.tr_deeplx_url.clone();
        st.translate.openai_base_url = app.form.tr_openai_base.clone();
        st.translate.openai_api_key = app.form.tr_openai_key.clone();
        st.translate.openai_model = app.form.tr_openai_model.clone();
        st.translate.glossary = app.form.tr_glossary.clone();
        st.translate.mirror_argos = app.form.tr_mirror_argos.clone();
        st.translate.mirror_hf = app.form.tr_mirror_hf.clone();
        st.translate.mirror_github = app.form.tr_mirror_github.clone();
        Ok(())
    });

    match res {
        Ok(()) => {
            let latest = settings::get();
            app.translate.sync_from_settings(&latest.translate);
            app.form.saved = latest;
            app.theme = theme_v.clone();
            ui.set_appearance(theme::appearance_from_theme(&theme_v));

            let new_hk = hotkey_v.trim().to_string();
            if new_hk != app.hotkey_hint {
                app.hotkey_hint = new_hk.clone();
                if let Some(mgr) = &mut app.hotkeys {
                    mgr.rebind(&new_hk);
                }
            }

            i18n::set_lang(&lang_v);
            app.lang = lang_v.clone();
            // 下一帧 App::ui 顶部的 applied_title_lang 检查会即时调用 ui.set_title(...)
            app.refresh_tray();

            app.settings_status = if bad.is_empty() {
                let msg = i18n::ts(&app.lang, i18n::k::SET_SAVED).to_string();
                app.push_toast(
                    i18n::ts(&app.lang, i18n::k::TOAST_SAVED),
                    ToastKind::Success,
                );
                msg
            } else {
                let msg = i18n::filln(
                    i18n::ts(&app.lang, i18n::k::SET_BAD_REGEX),
                    &[&bad.len(), &format!("{bad:?}")],
                );
                app.push_toast(msg.clone(), ToastKind::Warning);
                msg
            };

            if lang_v != old_lang {
                // 下帧 App::update 按新语言重建系统通知实例，刷新通知来源显示名
                app.notify_tried = false;
                app.notifications = None;
                #[cfg(windows)]
                if app.form.desktop_shortcut
                    && let Some(bus) = app.bus.clone()
                {
                    bus.spawn(move |bus| {
                        let result = crate::desktop_shortcut::set_enabled(true);
                        bus.send(AppMsg::DesktopShortcutUpdated {
                            enabled: true,
                            result,
                        });
                    });
                }
                if let Some(bus) = app.bus.clone() {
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
            let msg = format!("{}{e}", i18n::ts(&app.lang, i18n::k::ERR_MARK));
            app.settings_status = msg.clone();
            app.push_toast(msg, ToastKind::Danger);
        }
    }
}
