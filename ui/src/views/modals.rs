//! views::modals —— 统一收口屏幕录制权限等待弹窗与快捷键一览弹窗。
//!
//! 约束：CPUI `ui.dialog` 固定最大宽 512px；内容统一使用 `.w_fill()` + 限高 `ui.scroll()`，
//! 确保 720p 矮屏与高缩放比下均不裁切按钮或文字。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cpui::Ui;

use crate::app::{PendingCapture, RumiApp};
use crate::{i18n, logger, ocr_flow, platform};

#[derive(Default)]
pub(crate) struct ScreenPermWaitState {
    pub(crate) open: bool,
    pub(crate) need_open_dialog: bool,
    pub(crate) need_close_dialog: bool,
    pub(crate) seq: u64,
    pub(crate) pending: Option<PendingCapture>,
    pub(crate) cancel: Option<Arc<AtomicBool>>,
    pub(crate) note: String,
}

impl RumiApp {
    pub(crate) fn cancel_perm_wait(&mut self) {
        if let Some(flag) = self.perm_wait.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.perm_wait.open = false;
        self.perm_wait.need_open_dialog = false;
        self.perm_wait.need_close_dialog = true;
        self.perm_wait.pending = None;
        self.perm_wait.note.clear();
        self.hotkey_capture_pending = false;
    }

    pub(crate) fn start_perm_polling(&mut self) {
        if let Some(old) = self.perm_wait.cancel.take() {
            old.store(true, Ordering::Relaxed);
        }
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.perm_wait.seq = self.perm_wait.seq.wrapping_add(1);
        let seq = self.perm_wait.seq;
        let cancel = Arc::new(AtomicBool::new(false));
        self.perm_wait.cancel = Some(cancel.clone());
        ocr_flow::spawn_wait_screen_permission(bus, seq, cancel);
    }

    pub(crate) fn ensure_screen_permission_or_wait(&mut self, pending: PendingCapture) -> bool {
        if rumi_capture::screen_capture_permission() == rumi_capture::ScreenPermission::Granted {
            return true;
        }
        if rumi_capture::request_screen_capture_permission()
            == rumi_capture::ScreenPermission::Granted
        {
            return true;
        }
        self.perm_wait.open = true;
        self.perm_wait.need_open_dialog = true;
        self.perm_wait.need_close_dialog = false;
        self.perm_wait.pending = Some(pending);
        self.perm_wait.note.clear();
        self.start_perm_polling();
        self.status = i18n::tt(i18n::k::PERM_WAIT_STATUS).to_string();
        self.request_open_main(None);
        logger::info(
            "perm",
            "[perm] 未获屏幕录制权限，已发起授权请求并进入等待".into(),
        );
        false
    }
}

pub(crate) fn render_all(app: &mut RumiApp, ui: &mut Ui<'_>) {
    draw_screen_perm_dialog(app, ui);
    draw_shortcuts_dialog(app, ui);
}

fn draw_screen_perm_dialog(app: &mut RumiApp, ui: &mut Ui<'_>) {
    if app.perm_wait.need_open_dialog {
        app.perm_wait.need_open_dialog = false;
        ui.open_dialog("screen-perm-wait");
    }
    if app.perm_wait.need_close_dialog {
        app.perm_wait.need_close_dialog = false;
        ui.close_dialog("screen-perm-wait");
    }
    if !app.perm_wait.open {
        return;
    }

    let mut click_settings = false;
    let mut click_recheck = false;
    let mut click_relaunch = false;
    let mut click_cancel = false;
    let note = app.perm_wait.note.clone();
    let max_h = (ui.window_size().1 - 240.0).clamp(110.0, 180.0);

    ui.dialog("screen-perm-wait")
        .title(i18n::ts(&app.lang, i18n::k::PERM_TITLE))
        .children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h(max_h).children(|ui| {
                    ui.column().w_fill().gap(10).children(|ui| {
                        ui.text(i18n::ts(&app.lang, i18n::k::PERM_DESC_1)).text_sm();
                        ui.text(i18n::ts(&app.lang, i18n::k::PERM_DESC_2))
                            .text_sm()
                            .muted();
                        ui.text(i18n::ts(&app.lang, i18n::k::PERM_DESC_3))
                            .text_sm()
                            .muted();
                        if !note.is_empty() {
                            ui.row()
                                .w_fill()
                                .p(8)
                                .gap(8)
                                .bg_muted()
                                .rounded(6)
                                .children(|ui| {
                                    ui.badge("!").warning();
                                    ui.text(&note).text_sm();
                                });
                        }
                    });
                });
                ui.separator();
                ui.flow().w_fill().gap(8).justify_end().children(|ui| {
                    if ui
                        .button(i18n::ts(&app.lang, i18n::k::PERM_BTN_SETTINGS))
                        .primary()
                        .clicked()
                    {
                        click_settings = true;
                    }
                    if ui
                        .button(i18n::ts(&app.lang, i18n::k::PERM_BTN_RECHECK))
                        .outline()
                        .clicked()
                    {
                        click_recheck = true;
                    }
                    if ui
                        .button(i18n::ts(&app.lang, i18n::k::PERM_BTN_RELAUNCH))
                        .outline()
                        .clicked()
                    {
                        click_relaunch = true;
                    }
                    if ui
                        .button(i18n::ts(&app.lang, i18n::k::PERM_BTN_CANCEL))
                        .ghost()
                        .clicked()
                    {
                        click_cancel = true;
                    }
                });
            });
        });

    if ui.dialog_dismissed("screen-perm-wait") || click_cancel {
        app.cancel_perm_wait();
        ui.close_dialog("screen-perm-wait");
        app.status = i18n::ts(&app.lang, i18n::k::PERM_CANCELLED).to_string();
        return;
    }
    if click_settings
        && let Err(e) = rumi_capture::open_screen_capture_settings() {
            app.perm_wait.note = format!("{}{e}", i18n::ts(&app.lang, i18n::k::ERR_MARK));
        }
    if click_recheck {
        if rumi_capture::screen_capture_permission() == rumi_capture::ScreenPermission::Granted {
            let pending = app.perm_wait.pending.take();
            app.cancel_perm_wait();
            ui.close_dialog("screen-perm-wait");
            if let Some(p) = pending {
                app.dispatch_pending_capture(p);
            }
        } else {
            app.perm_wait.note = i18n::ts(&app.lang, i18n::k::PERM_STILL_DENIED).to_string();
            app.start_perm_polling();
        }
    }
    if click_relaunch {
        let saved_pending = app.perm_wait.pending;
        app.cancel_perm_wait();
        match ocr_flow::relaunch_current_app() {
            Ok(()) => app.should_quit = true,
            Err(e) => {
                app.perm_wait.open = true;
                app.perm_wait.need_close_dialog = false;
                app.perm_wait.pending = saved_pending;
                app.perm_wait.note = format!("{}{e}", i18n::ts(&app.lang, i18n::k::ERR_MARK));
            }
        }
    }
}

fn draw_shortcuts_dialog(app: &mut RumiApp, ui: &mut Ui<'_>) {
    if app.need_open_shortcuts_dialog {
        app.need_open_shortcuts_dialog = false;
        ui.open_dialog("shortcuts-help");
    }
    if !app.shortcuts_help_open {
        return;
    }
    let lang = app.lang.clone();
    let t = |k: &'static str| i18n::ts(&lang, k);
    let hk = app.hotkey_hint.clone();
    let close_lbl = platform::close_window_key_hint();
    let max_h = (ui.window_size().1 - 180.0).clamp(200.0, 340.0);
    let mut close_clicked = false;
    let render_row = |ui: &mut Ui<'_>, keys: &str, desc: &str| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(desc).text_sm().truncate();
            ui.spacer();
            ui.badge(keys);
        });
    };

    ui.dialog("shortcuts-help")
        .title(t(i18n::k::HELP_TITLE))
        .children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h(max_h).children(|ui| {
                    ui.row().w_fill().gap(16).children(|ui| {
                        // 左栏：全局 + 批量/翻译 + 设置
                        ui.column().w_fill().gap(6).children(|ui| {
                            ui.text(t(i18n::k::HELP_SEC_GLOBAL))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(ui, &hk, t(i18n::k::HELP_HK_CAPTURE));
                            render_row(
                                ui,
                                &platform::shortcut_label("1~5"),
                                t(i18n::k::HELP_HK_TABS),
                            );
                            render_row(
                                ui,
                                &platform::shortcut_label(","),
                                t(i18n::k::HELP_HK_SETTINGS),
                            );
                            render_row(
                                ui,
                                &platform::shortcut_label("/"),
                                t(i18n::k::HELP_HK_SHORTCUTS),
                            );
                            render_row(ui, close_lbl, t(i18n::k::HELP_HK_CLOSE));
                            if cfg!(target_os = "macos") {
                                render_row(ui, "⌘M", t(i18n::k::HELP_HK_MINIMIZE));
                            }
                            render_row(
                                ui,
                                &platform::shortcut_label("Q"),
                                t(i18n::k::HELP_HK_QUIT),
                            );

                            ui.separator();
                            ui.text(t(i18n::k::HELP_SEC_BATCH_TR))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(
                                ui,
                                platform::enter_shortcut_label(),
                                t(i18n::k::HELP_HK_RUN_ACTION),
                            );
                            render_row(
                                ui,
                                &platform::shift_shortcut_label("C"),
                                t(i18n::k::HELP_HK_COPY_TR),
                            );

                            ui.separator();
                            ui.text(t(i18n::k::HELP_SEC_SETTINGS))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(
                                ui,
                                &platform::shortcut_label("S"),
                                t(i18n::k::HELP_HK_SAVE),
                            );
                        });

                        // 右栏：识别页
                        ui.column().w_fill().gap(6).children(|ui| {
                            ui.text(t(i18n::k::HELP_SEC_MAIN))
                                .text_sm()
                                .font_semibold()
                                .muted();
                            render_row(
                                ui,
                                &platform::shift_shortcut_label("S"),
                                t(i18n::k::HELP_HK_REGION),
                            );
                            render_row(
                                ui,
                                &platform::shift_shortcut_label("F"),
                                t(i18n::k::HELP_HK_FULL),
                            );
                            render_row(
                                ui,
                                &platform::shortcut_label("V"),
                                t(i18n::k::HELP_HK_PASTE),
                            );
                            render_row(
                                ui,
                                &platform::shortcut_label("O"),
                                t(i18n::k::HELP_HK_OPEN),
                            );
                            render_row(
                                ui,
                                &platform::shortcut_label("R"),
                                t(i18n::k::HELP_HK_RERUN),
                            );
                            render_row(
                                ui,
                                &platform::shift_shortcut_label("I"),
                                t(i18n::k::HELP_HK_IGNORE),
                            );
                            render_row(
                                ui,
                                &platform::shift_shortcut_label("C"),
                                t(i18n::k::HELP_HK_COPY_ALL),
                            );
                            render_row(
                                ui,
                                &platform::shift_shortcut_label("T"),
                                t(i18n::k::HELP_HK_SEND_TR),
                            );
                            render_row(ui, "Esc", t(i18n::k::HELP_HK_ESC));
                        });
                    });
                });

                ui.separator();
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(t(i18n::k::HELP_CLOSE)).primary().small().clicked() {
                        close_clicked = true;
                    }
                });
            });
        });

    if ui.dialog_dismissed("shortcuts-help") || close_clicked {
        app.shortcuts_help_open = false;
        ui.close_dialog("shortcuts-help");
    }
}
