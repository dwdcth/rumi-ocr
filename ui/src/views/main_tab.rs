//! views::main_tab —— 识别主页、预览图直绘/指针交互与历史记录面板。

use std::path::PathBuf;

use cpui::{Color, FileDialog, Frame as PaintFrame, IconName, Key, Rect, Shortcut, Sizing, Ui};

use crate::app::{RumiApp, ToastKind, TAG_PREVIEW};
use crate::ocr_flow::{EngineState, Kind, OcrOpts, UiLine};
use crate::{i18n, ocr_flow, picker, platform, settings, theme, translate_ui};

const MAIN_IMAGE_EXTS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"];

/// 点击预览图坐标命中最小面积识别框（1-based 行号，与 `locate` 一致）。
pub(crate) fn hit_line_box(lines: &[UiLine], px: f32, py: f32) -> Option<(usize, [f32; 4])> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| {
            let b = line.box_px?;
            if px >= b[0] && px <= b[2] && py >= b[1] && py <= b[3] {
                let area = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
                Some((area, idx + 1, b))
            } else {
                None
            }
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, no, b)| (no, b))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(max_chars).collect();
    if it.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub(crate) fn render(app: &mut RumiApp, ui: &mut Ui<'_>) {
    // 识别页拖放单图直接 OCR（文件对话框结果已在 App::ui 顶层统一轮询）
    let dropped: Vec<PathBuf> = ui.dropped_files().to_vec();
    if let Some(path) = dropped.into_iter().find(|p| p.is_file())
        && !app.busy
            && let Some(bus) = app.bus.clone() {
                app.busy = true;
                ocr_flow::spawn_file_ocr(bus, path);
            }

    let lang = app.lang.clone();
    let t = |k: &'static str| i18n::ts(&lang, k);
    let engine_label = app.engine_st.label();
    let busy_flag = app.busy;
    let has_frame = app.shot_frame.is_some();
    let preview_w = (ui.window_size().0 * 0.36).clamp(300.0, 440.0);
    let mut trigger_open_image = false;
    let mut trigger_rerun = false;
    let mut trigger_clear = false;
    let mut trigger_export_txt = false;
    let mut trigger_copy_all = false;
    let mut trigger_send_tr = false;
    let mut row_copy: Option<(usize, String)> = None;
    let mut row_locate: Option<(usize, [f32; 4], bool)> = None;

    let win_btn: Option<bool> = app.caps.and_then(|c| {
        if c.active_window {
            Some(false)
        } else if c.window_list {
            Some(true)
        } else {
            None
        }
    });

    let layout_opts: Vec<(String, &'static str)> = vec![
        (
            ocr_flow::layout_key(rumi_ocr::postprocess::Layout::ByLine).to_string(),
            t(i18n::k::LAYOUT_BY_LINE),
        ),
        (
            ocr_flow::layout_key(rumi_ocr::postprocess::Layout::MergePara).to_string(),
            t(i18n::k::LAYOUT_MERGE),
        ),
        (
            ocr_flow::layout_key(rumi_ocr::postprocess::Layout::NaturalPara).to_string(),
            t(i18n::k::LAYOUT_NATURAL),
        ),
        (
            ocr_flow::layout_key(rumi_ocr::postprocess::Layout::MultiCol).to_string(),
            t(i18n::k::LAYOUT_MULTI_COL),
        ),
    ];

    ui.column().w_fill().gap(12).children(|ui| {
        // 页头 + 引擎状态
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.title(t(i18n::k::PAGE_RECOGNIZE));
            let badge_text = format!(
                "{} · {engine_label}",
                i18n::fill(t(i18n::k::MAIN_ENGINE), app.engine_text.as_str())
            );
            let b = ui.badge(badge_text);
            match app.engine_st {
                EngineState::Ready => {
                    let _ = b.success();
                }
                EngineState::Init | EngineState::Busy => {
                    let _ = b.warning();
                }
                EngineState::Error(_) => {
                    let _ = b.danger();
                }
            }
            if ui
                .button(t(i18n::k::BTN_SWITCH_ENGINE))
                .small()
                .outline()
                .clicked()
            {
                app.tab = crate::app::TAB_PLUGINS;
                if let Some(bus) = &app.bus {
                    app.plugins
                        .request_load_if_needed(bus, &mut app.page_status);
                }
            }
        });

        // 捕获/粘贴/打开/重识/忽略/排版/公式工具栏
        ui.flow().w_fill().gap(8).children(|ui| {
            let lbl_full = if busy_flag {
                t(i18n::k::BTN_RECOGNIZING)
            } else {
                t(i18n::k::BTN_FULLSCREEN)
            };
            if ui
                .button(lbl_full)
                .icon(IconName::Monitor)
                .disabled(busy_flag)
                .tooltip(platform::shift_shortcut_label("F"))
                .clicked()
            {
                app.start_capture(Kind::Full);
            }

            let lbl_region = if busy_flag {
                t(i18n::k::BTN_RECOGNIZING)
            } else {
                t(i18n::k::BTN_REGION)
            };
            if ui
                .button(lbl_region)
                .icon(IconName::Crop)
                .primary()
                .loading(busy_flag)
                .disabled(busy_flag)
                .tooltip(platform::shift_shortcut_label("S"))
                .clicked()
            {
                app.start_capture(Kind::Region);
            }

            if let Some(use_list) = win_btn {
                let lbl_win = if busy_flag {
                    t(i18n::k::BTN_RECOGNIZING)
                } else {
                    t(i18n::k::BTN_WINDOW)
                };
                if ui.button(lbl_win).disabled(busy_flag).clicked() {
                    if use_list {
                        app.start_window_list_capture();
                    } else {
                        app.start_capture(Kind::ActiveWindow);
                    }
                }
            }

            if ui
                .button(t(i18n::k::BTN_PASTE))
                .icon(IconName::Clipboard)
                .disabled(busy_flag)
                .tooltip(platform::shortcut_label("V"))
                .clicked()
            {
                app.start_paste_ocr();
            }

            if ui
                .button(t(i18n::k::BTN_OPEN_IMAGE))
                .icon(IconName::Image)
                .outline()
                .disabled(busy_flag)
                .tooltip(platform::shortcut_label("O"))
                .clicked()
            {
                trigger_open_image = true;
            }

            if has_frame
                && ui
                    .button(t(i18n::k::BTN_RERUN_OCR))
                    .icon(IconName::Refresh)
                    .small()
                    .outline()
                    .disabled(busy_flag)
                    .tooltip(platform::shortcut_label("R"))
                    .clicked()
            {
                trigger_rerun = true;
            }

            let ig_label = if app.edit_regions {
                t(i18n::k::BTN_IGNORE_REGIONS_ON)
            } else {
                t(i18n::k::BTN_IGNORE_REGIONS)
            };
            let ig_btn = ui.button(ig_label).small().tooltip(format!(
                "{} ({})",
                t(i18n::k::BTN_IGNORE_REGIONS_TIP),
                platform::shift_shortcut_label("I")
            ));
            let ig_clicked = if app.edit_regions {
                ig_btn.danger().clicked()
            } else {
                ig_btn.outline().clicked()
            };
            if ig_clicked {
                app.edit_regions = !app.edit_regions;
                app.drag_start = None;
                app.bump_preview();
            }

            if app.edit_regions
                && !app.ignore_regions.is_empty()
                && ui
                    .button(t(i18n::k::BTN_IGNORE_CLEAR))
                    .icon(IconName::Trash)
                    .small()
                    .danger()
                    .clicked()
            {
                app.ignore_regions.clear();
                let _ = settings::update(|s| {
                    s.ignore_regions.clear();
                    Ok(())
                });
                app.status = t(i18n::k::IGNORE_CLEARED).to_string();
                app.push_toast(t(i18n::k::IGNORE_CLEARED), ToastKind::Info);
                app.bump_preview();
            }

            ui.spacer();
            ui.text(t(i18n::k::LAYOUT_LABEL)).text_sm().muted();
            if ui
                .select(&mut app.layout_sel, &layout_opts)
                .small()
                .w(140)
                .disabled(app.formula_sel)
                .changed()
            {
                let v = app.layout_sel.clone();
                if let Err(e) = settings::update(|s| {
                    s.layout = v;
                    Ok(())
                }) {
                    app.status = i18n::fill(t(i18n::k::SET_LAYOUT_SAVE_FAIL), e);
                }
                if let Some((raw, kind)) = &app.raw {
                    let ls = ocr_flow::derive_display(raw, *kind, &OcrOpts::from_settings());
                    app.texts = ls.iter().map(|l| l.text.clone()).collect();
                    app.lines = ls;
                }
                app.locate = None;
                app.bump_preview();
            }

            if ui
                .checkbox(&mut app.formula_sel, t(i18n::k::FORMULA_TOGGLE))
                .tooltip(t(i18n::k::FORMULA_HINT))
                .changed()
            {
                let on = app.formula_sel;
                let _ = settings::update(|s| {
                    s.formula_mode = on;
                    Ok(())
                });
            }
        });

        // 状态行（忙碌时带小型 spinner）
        if busy_flag {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.spinner();
                theme::draw_page_status_line(ui, &app.status);
            });
        } else {
            theme::draw_page_status_line(ui, &app.status);
        }

        // 主工作区：左预览 + 右结果；无图时显示空态
        if let Some(frame_meta) = app.shot_frame.as_ref().map(|f| (f.width, f.height)) {
            ui.row().w_fill().gap(14).children(|ui| {
                // 左栏：RGBA 预览画布 + 忽略/定位覆盖层
                ui.card().w(preview_w).p(10).gap(8).children(|ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.badge(format!("{}×{}", frame_meta.0, frame_meta.1));
                        ui.spacer();
                        let box_tip = if app.show_all_boxes {
                            t(i18n::k::PREVIEW_HIDE_BOXES)
                        } else {
                            t(i18n::k::PREVIEW_SHOW_BOXES)
                        };
                        let box_btn = ui
                            .button(box_tip)
                            .icon(if app.show_all_boxes {
                                IconName::Eye
                            } else {
                                IconName::EyeOff
                            })
                            .icon_only()
                            .small()
                            .tooltip(box_tip);
                        let box_clicked = if app.show_all_boxes {
                            box_btn.outline().clicked()
                        } else {
                            box_btn.ghost().clicked()
                        };
                        if box_clicked {
                            app.show_all_boxes = !app.show_all_boxes;
                            app.bump_preview();
                        }
                        if ui
                            .button(t(i18n::k::BTN_CLEAR))
                            .icon(IconName::Eraser)
                            .icon_only()
                            .small()
                            .ghost()
                            .disabled(busy_flag)
                            .tooltip(t(i18n::k::BTN_CLEAR))
                            .clicked()
                        {
                            trigger_clear = true;
                        }
                    });

                    let resp = ui
                        .custom_area(TAG_PREVIEW, Sizing::FILL, 380)
                        .revision(app.preview_rev)
                        .track_pointer()
                        .opaque()
                        .response();
                    handle_preview_pointer(app, ui, &resp);

                    let hint = if app.edit_regions {
                        t(i18n::k::IGNORE_EDIT_HINT)
                    } else if app.copied_tag == "crop" {
                        t(i18n::k::SEL_COPIED)
                    } else if app.last_img_rect.w < 1.0 {
                        t(i18n::k::SEL_UNAVAILABLE)
                    } else {
                        t(i18n::k::PREVIEW_CLICK_TIP)
                    };
                    ui.text(hint).text_sm().muted();
                });

                // 右栏：识别结果列表（逐行可编辑、搜索筛选、双向定位高亮、复制、导出）
                ui.card().w_fill().p(12).gap(8).children(|ui| {
                    let count_key = if app.layout_sel
                        == ocr_flow::layout_key(rumi_ocr::postprocess::Layout::MultiCol)
                    {
                        i18n::k::MAIN_RESULTS_COLS
                    } else {
                        i18n::k::MAIN_RESULTS_COUNT
                    };
                    let count_badge = i18n::fill(t(count_key), app.texts.len());
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.heading(t(i18n::k::MAIN_RESULTS_HEAD));
                        ui.badge(count_badge);
                        ui.spacer();
                        if app.copied_tag == "all" {
                            ui.badge(t(i18n::k::BTN_COPIED)).success();
                        }
                        if ui
                            .button(t(i18n::k::BTN_EXPORT_TXT))
                            .icon(IconName::Download)
                            .icon_only()
                            .small()
                            .outline()
                            .disabled(busy_flag || app.texts.is_empty())
                            .tooltip(t(i18n::k::BTN_EXPORT_TXT))
                            .clicked()
                        {
                            trigger_export_txt = true;
                        }
                        if ui
                            .button(t(translate_ui::tr::OCR_BUTTON))
                            .icon(IconName::Globe)
                            .small()
                            .outline()
                            .disabled(busy_flag || app.texts.is_empty())
                            .tooltip(platform::shift_shortcut_label("T"))
                            .clicked()
                        {
                            trigger_send_tr = true;
                        }
                        if ui
                            .button(t(i18n::k::BTN_COPY_ALL))
                            .icon(IconName::Copy)
                            .small()
                            .outline()
                            .disabled(busy_flag || app.texts.is_empty())
                            .tooltip(platform::shift_shortcut_label("C"))
                            .clicked()
                        {
                            trigger_copy_all = true;
                        }
                    });
                    ui.separator();

                    if app.texts.is_empty() {
                        ui.text(t(i18n::k::MAIN_NO_TEXT)).muted();
                    } else {
                        let show_search = app.texts.len() >= 4;
                        let needle = if show_search {
                            app.result_filter.trim().to_lowercase()
                        } else {
                            String::new()
                        };
                        // 仅计算一次过滤下标，避免同一帧双倍 to_lowercase() 分配。
                        let visible_indices: Vec<usize> = (0..app.texts.len())
                            .filter(|&idx| {
                                needle.is_empty()
                                    || app
                                        .texts
                                        .get(idx)
                                        .is_some_and(|s| s.to_lowercase().contains(&needle))
                            })
                            .collect();
                        let matched_n = visible_indices.len();
                        let total_n = app.texts.len();

                        if show_search {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text_input(&mut app.result_filter)
                                    .icon(IconName::Search)
                                    .placeholder(t(i18n::k::RESULTS_SEARCH_PH))
                                    .clearable()
                                    .small()
                                    .w_fill();
                                if !needle.is_empty() {
                                    ui.badge(i18n::filln(
                                        t(i18n::k::RESULTS_MATCH_COUNT),
                                        &[&matched_n, &total_n],
                                    ));
                                }
                            });
                        }

                        if visible_indices.is_empty() {
                            ui.text(t(i18n::k::RESULTS_NO_MATCH)).text_sm().muted();
                        } else {
                            let use_scroll = visible_indices.len() > 6;
                            let scroll_h =
                                (visible_indices.len() as f32 * 52.0).clamp(240.0, 420.0);
                            let hl_bg = ui.theme().accent.alpha(0.08);
                            let render_rows = |ui: &mut Ui<'_>,
                                               texts: &mut [String],
                                               lines: &[UiLine],
                                               locate: Option<(usize, [f32; 4])>,
                                               copied_tag: &str,
                                               row_locate: &mut Option<(usize, [f32; 4], bool)>,
                                               row_copy: &mut Option<(usize, String)>| {
                                for &idx in &visible_indices {
                                    let no = idx + 1;
                                    let score = lines
                                        .get(idx)
                                        .map(|l| l.score.clone())
                                        .unwrap_or_default();
                                    let box_px = lines.get(idx).and_then(|l| l.box_px);
                                    let is_located = matches!(locate, Some((n, _)) if n == no);
                                    let row_tag = format!("row-{no}");
                                    ui.key(("ocr-row", no), |ui| {
                                        let row_style = if is_located {
                                            ui.row()
                                                .w_fill()
                                                .gap(6)
                                                .p(4)
                                                .bg(hl_bg)
                                                .rounded_sm()
                                                .items_center()
                                        } else {
                                            ui.row().w_fill().gap(6).items_center()
                                        };
                                        row_style.children(|ui| {
                                            let no_btn = ui.button(format!("{no}")).small();
                                            let no_clicked = if is_located {
                                                no_btn
                                                    .primary()
                                                    .tooltip(t(i18n::k::LOCATE_TIP))
                                                    .clicked()
                                            } else if box_px.is_some() {
                                                no_btn
                                                    .outline()
                                                    .tooltip(t(i18n::k::LOCATE_TIP))
                                                    .clicked()
                                            } else {
                                                no_btn.ghost().disabled(true).clicked()
                                            };
                                            if no_clicked
                                                && let Some(b) = box_px {
                                                    *row_locate = Some((no, b, is_located));
                                                }
                                            if let Some(text_ref) = texts.get_mut(idx) {
                                                let rows =
                                                    text_ref.lines().count().clamp(1, 10) as u32;
                                                ui.textarea(text_ref).multiline(rows).w_fill();
                                            }
                                            if !score.is_empty() {
                                                ui.text(score).text_sm().muted().mono();
                                            }
                                            if ui
                                                .button(t(i18n::k::COPY_ROW_TIP))
                                                .icon(IconName::Copy)
                                                .icon_only()
                                                .small()
                                                .outline()
                                                .tooltip(t(i18n::k::COPY_ROW_TIP))
                                                .clicked()
                                            {
                                                *row_copy = Some((idx, row_tag.clone()));
                                            }
                                            if copied_tag == row_tag {
                                                ui.badge(t(i18n::k::BTN_COPIED)).success();
                                            }
                                        });
                                    });
                                }
                            };

                            if use_scroll {
                                ui.scroll().w_fill().h(scroll_h).children(|ui| {
                                    ui.column().w_fill().gap(6).children(|ui| {
                                        render_rows(
                                            ui,
                                            &mut app.texts,
                                            &app.lines,
                                            app.locate,
                                            &app.copied_tag,
                                            &mut row_locate,
                                            &mut row_copy,
                                        );
                                    });
                                });
                            } else {
                                ui.column().w_fill().gap(6).children(|ui| {
                                    render_rows(
                                        ui,
                                        &mut app.texts,
                                        &app.lines,
                                        app.locate,
                                        &app.copied_tag,
                                        &mut row_locate,
                                        &mut row_copy,
                                    );
                                });
                            }
                        }

                        ui.separator();
                        let hint_icon_color = ui.theme().muted_foreground;
                        ui.row()
                            .w_fill()
                            .px(10)
                            .py(6)
                            .gap(6)
                            .items_center()
                            .bg_muted()
                            .rounded_sm()
                            .children(|ui| {
                                ui.icon(IconName::Info)
                                    .size(14)
                                    .text_color(hint_icon_color);
                                ui.text(t(i18n::k::MAIN_EDITABLE_HINT)).text_sm().muted();
                            });
                    }
                });
            });
        } else {
            ui.card().w_fill().p(36).gap(8).children(|ui| {
                ui.empty(t(i18n::k::MAIN_EMPTY_TITLE))
                    .icon(IconName::Camera)
                    .description(t(i18n::k::MAIN_EMPTY_SUB))
                    .children(|ui| {
                        ui.row().gap(8).items_center().children(|ui| {
                            if ui
                                .button(t(i18n::k::BTN_REGION))
                                .icon(IconName::Crop)
                                .primary()
                                .disabled(busy_flag)
                                .clicked()
                            {
                                app.start_capture(Kind::Region);
                            }
                            if ui
                                .button(t(i18n::k::BTN_PASTE))
                                .icon(IconName::Clipboard)
                                .outline()
                                .disabled(busy_flag)
                                .clicked()
                            {
                                app.start_paste_ocr();
                            }
                            if ui
                                .button(t(i18n::k::BTN_OPEN_IMAGE))
                                .icon(IconName::Image)
                                .outline()
                                .disabled(busy_flag)
                                .clicked()
                            {
                                trigger_open_image = true;
                            }
                        });
                    });
            });
        }

        // 历史记录卡片
        if app.shot_frame.is_some() || !app.history.is_empty() {
            draw_history_panel(app, ui);
        }
    });

    // 延迟动作处理
    if let Some((no, b, was_located)) = row_locate {
        app.locate = if was_located { None } else { Some((no, b)) };
        app.bump_preview();
    }
    if let Some((idx, row_tag)) = row_copy
        && let Some(txt) = app.texts.get(idx).cloned() {
            match platform::copy_text(&txt) {
                Ok(()) => {
                    app.copied_tag = row_tag;
                    let msg = i18n::ts(&app.lang, i18n::k::TOAST_COPIED).to_string();
                    app.push_toast(msg, ToastKind::Success);
                }
                Err(e) => {
                    app.status = i18n::fill(i18n::ts(&app.lang, i18n::k::COPY_FAIL), e);
                    app.push_toast(app.status.clone(), ToastKind::Danger);
                }
            }
        }
    if trigger_open_image {
        ui.show_file_dialog(
            "main-open-image",
            FileDialog::open_file().filter("Images", &MAIN_IMAGE_EXTS),
        );
    }
    if trigger_export_txt {
        ui.show_file_dialog(
            "main-export-txt",
            FileDialog::save_file()
                .file_name("rumi_ocr_result.txt")
                .filter("Text", &["txt"]),
        );
    }
    if trigger_rerun {
        app.rerun_current_frame();
    }
    if trigger_clear {
        app.clear_current_result();
    }
    if trigger_copy_all {
        let sep = app.results_join_sep();
        app.copy_all_results(sep);
    }
    if trigger_send_tr {
        let sep = app.results_join_sep();
        app.send_results_to_translate(sep);
    }

    // 窗口列表选择对话框（xcap 平台）
    if let Some(bus) = app.bus.clone() {
        picker::draw_window_picker_dialog(
            ui,
            &mut app.win_picker,
            &bus,
            &mut app.busy,
            &mut app.status,
        );
    }

    // 识别页快捷键（置于输入框渲染之后，让聚焦的 textarea/text_input 优先 claim Cmd/Ctrl+V）
    let no_modal = !app.win_picker.open && !app.perm_wait.open && !app.shortcuts_help_open;
    if no_modal && ui.key_pressed(Key::Escape) {
        if app.drag_start.is_some() {
            app.drag_start = None;
            app.esc_consumed = true;
            app.bump_preview();
        } else if app.edit_regions {
            app.edit_regions = false;
            app.esc_consumed = true;
            app.bump_preview();
        } else if app.locate.is_some() {
            app.locate = None;
            app.esc_consumed = true;
            app.bump_preview();
        }
    }
    if !app.busy && no_modal {
        if ui.shortcut_pressed(Shortcut::command('v')) {
            app.start_paste_ocr();
        } else if ui.shortcut_pressed(Shortcut::command('o')) {
            ui.show_file_dialog(
                "main-open-image",
                FileDialog::open_file().filter("Images", &MAIN_IMAGE_EXTS),
            );
        } else if app.shot_frame.is_some() && ui.shortcut_pressed(Shortcut::command('r')) {
            app.rerun_current_frame();
        } else if ui.shortcut_pressed(Shortcut::command('s').shift()) {
            app.start_capture(Kind::Region);
        } else if ui.shortcut_pressed(Shortcut::command('f').shift()) {
            app.start_capture(Kind::Full);
        } else if ui.shortcut_pressed(Shortcut::command('i').shift()) {
            app.edit_regions = !app.edit_regions;
            app.drag_start = None;
            app.bump_preview();
        } else if !app.texts.is_empty() && ui.shortcut_pressed(Shortcut::command('c').shift()) {
            let sep = app.results_join_sep();
            app.copy_all_results(sep);
        } else if !app.texts.is_empty() && ui.shortcut_pressed(Shortcut::command('t').shift()) {
            let sep = app.results_join_sep();
            app.send_results_to_translate(sep);
        }
    }
}

fn handle_preview_pointer(app: &mut RumiApp, ui: &Ui<'_>, resp: &cpui::Response) {
    let (fw, fh) = match app.shot_frame.as_ref() {
        Some(f) => (f.width, f.height),
        None => return,
    };
    let area_rect = resp.rect();
    let img_rect = picker::fit_rect(area_rect, fw, fh);
    if img_rect.w < 1.0 || img_rect.h < 1.0 {
        return;
    }
    app.last_img_rect = img_rect;

    let local_ptr = ui.pointer().map(|(px, py)| {
        (
            (px - img_rect.x).clamp(0.0, img_rect.w),
            (py - img_rect.y).clamp(0.0, img_rect.h),
        )
    });

    if resp.pressed()
        && let Some(p) = local_ptr {
            if app.drag_start.is_none() {
                if app.edit_regions {
                    let abs_x = img_rect.x + p.0;
                    let abs_y = img_rect.y + p.1;
                    if let Some(del_idx) = hit_ignore_delete(app, img_rect, abs_x, abs_y) {
                        app.ignore_regions.remove(del_idx);
                        let v = app.ignore_regions.clone();
                        let _ = settings::update(|s| {
                            s.ignore_regions = v;
                            Ok(())
                        });
                        app.bump_preview();
                        return;
                    }
                }
                app.drag_start = Some(p);
                app.drag_cur = p;
                app.bump_preview();
            } else if (app.drag_cur.0 - p.0).abs() > 0.5 || (app.drag_cur.1 - p.1).abs() > 0.5 {
                app.drag_cur = p;
                app.bump_preview();
            }
        }

    if resp.released()
        && let Some(start) = app.drag_start.take() {
            let end = local_ptr.unwrap_or(app.drag_cur);
            app.drag_cur = end;
            let (dw, dh) = (img_rect.w as f64, img_rect.h as f64);
            let (x0, y0, x1, y1) = (start.0 as f64, start.1 as f64, end.0 as f64, end.1 as f64);
            if app.edit_regions {
                if (x1 - x0).abs() >= 4.0 && (y1 - y0).abs() >= 4.0 {
                    let nx0 = ((x0.min(x1) / dw) as f32).clamp(0.0, 1.0);
                    let ny0 = ((y0.min(y1) / dh) as f32).clamp(0.0, 1.0);
                    let nx1 = ((x1.max(x0) / dw) as f32).clamp(0.0, 1.0);
                    let ny1 = ((y1.max(y0) / dh) as f32).clamp(0.0, 1.0);
                    match settings::push_ignore_region(
                        app.ignore_regions.clone(),
                        [nx0, ny0, nx1, ny1],
                    ) {
                        Ok(new) => {
                            let saved = settings::update(|s| {
                                s.ignore_regions = new.clone();
                                Ok(())
                            });
                            app.ignore_regions = new;
                            app.status = if saved.is_ok() {
                                i18n::fill(
                                    i18n::ts(&app.lang, i18n::k::IGNORE_ADDED),
                                    app.ignore_regions.len(),
                                )
                            } else {
                                format!(
                                    "{}{}",
                                    i18n::ts(&app.lang, i18n::k::ERR_MARK),
                                    i18n::ts(&app.lang, i18n::k::IGNORE_SAVE_FAIL)
                                )
                            };
                        }
                        Err(e) => {
                            app.status = format!("{}{e}", i18n::ts(&app.lang, i18n::k::ERR_MARK));
                        }
                    }
                }
            } else {
                let sx = fw as f64 / dw;
                let sy = fh as f64 / dh;
                if (x1 - x0).abs() < 4.0 && (y1 - y0).abs() < 4.0 {
                    let ix = (x1 * sx) as f32;
                    let iy = (y1 * sy) as f32;
                    if let Some((no, b)) = hit_line_box(&app.lines, ix, iy) {
                        let same = matches!(app.locate, Some((n, _)) if n == no);
                        app.locate = if same { None } else { Some((no, b)) };
                    } else if app.locate.is_some() {
                        app.locate = None;
                    }
                } else {
                    let ix0 = ((x0.min(x1) * sx).floor() as i64).clamp(0, fw as i64) as u32;
                    let iy0 = ((y0.min(y1) * sy).floor() as i64).clamp(0, fh as i64) as u32;
                    let ix1 = ((x1.max(x0) * sx).ceil() as i64).clamp(0, fw as i64) as u32;
                    let iy1 = ((y1.max(y0) * sy).ceil() as i64).clamp(0, fh as i64) as u32;
                    if ix1.saturating_sub(ix0) >= 4 && iy1.saturating_sub(iy0) >= 4
                        && let (Some(bus), Some(frame)) = (app.bus.clone(), app.shot_frame.clone())
                        {
                            ocr_flow::spawn_crop_to_clipboard(bus, frame, ix0, iy0, ix1, iy1);
                        }
                }
            }
            app.bump_preview();
        }
}

fn hit_ignore_delete(app: &RumiApp, img_rect: Rect, abs_x: f32, abs_y: f32) -> Option<usize> {
    for (i, r) in app.ignore_regions.iter().enumerate().rev() {
        let x1 = img_rect.x + r[2] * img_rect.w;
        let y0 = img_rect.y + r[1] * img_rect.h;
        let btn = Rect::new((x1 - 18.0).max(img_rect.x), y0, 18.0, 18.0);
        if btn.contains(abs_x, abs_y) {
            return Some(i);
        }
    }
    None
}

fn draw_history_panel(app: &mut RumiApp, ui: &mut Ui<'_>) {
    let lang = app.lang.clone();
    let t = |k: &'static str| i18n::ts(&lang, k);
    let now = ocr_flow::now_secs();
    let mut restore_idx: Option<usize> = None;
    let mut copy_idx: Option<usize> = None;
    let mut remove_idx: Option<usize> = None;
    let mut clear_all = false;
    let hist_len = app.history.len();

    ui.card().w_fill().p(12).gap(8).children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui
                .button(t(i18n::k::HIST_TOGGLE_TIP))
                .icon(if app.hist_expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .icon_only()
                .small()
                .ghost()
                .tooltip(t(i18n::k::HIST_TOGGLE_TIP))
                .clicked()
            {
                app.hist_expanded = !app.hist_expanded;
            }
            ui.heading(t(i18n::k::HIST_TITLE));
            if hist_len > 0 {
                ui.badge(hist_len);
            }
            ui.spacer();
            if hist_len > 0 && ui.button(t(i18n::k::HIST_CLEAR)).small().outline().clicked() {
                clear_all = true;
            }
        });
        if !app.hist_expanded {
            return;
        }
        if app.history.is_empty() {
            ui.text(t(i18n::k::HIST_EMPTY)).text_sm().muted();
        } else {
            if hist_len >= 4 {
                ui.text_input(&mut app.hist_filter)
                    .icon(IconName::Search)
                    .placeholder(t(i18n::k::HIST_SEARCH_PH))
                    .clearable()
                    .small()
                    .w_fill();
            }
            let needle = app.hist_filter.trim().to_lowercase();
            let filtered: Vec<usize> = app
                .history
                .iter()
                .enumerate()
                .filter(|(_, it)| {
                    needle.is_empty()
                        || it.summary.to_lowercase().contains(&needle)
                        || it.texts.iter().any(|s| s.to_lowercase().contains(&needle))
                })
                .map(|(idx, _)| idx)
                .collect();

            if filtered.is_empty() {
                ui.text(t(i18n::k::RESULTS_NO_MATCH)).text_sm().muted();
            } else {
                let hist_h = (filtered.len() as f32 * 38.0 + 8.0).clamp(44.0, 210.0);
                ui.scroll().w_fill().h(hist_h).children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for idx in filtered {
                            let it = &app.history[idx];
                            let missing = app.hist_missing.contains(&it.at);
                            let age = ocr_flow::history_age(&lang, it.at, now);
                            let label = truncate_chars(&it.summary, 22);
                            let meta = format!("({})", i18n::fill(t(i18n::k::HIST_LINES), it.count));
                            ui.key(("hist", it.at, it.png_path.as_deref()), |ui| {
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    if let Some(thumb) = &it.thumb {
                                        ui.image(thumb).size(28, 28);
                                    }
                                    ui.text(age).text_sm().muted().mono();
                                    if ui
                                        .button(label)
                                        .ghost()
                                        .small()
                                        .disabled(missing)
                                        .tooltip(t(i18n::k::HIST_RESTORE_HINT))
                                        .clicked()
                                    {
                                        restore_idx = Some(idx);
                                    }
                                    ui.text(meta).text_sm().muted().mono().truncate();
                                    ui.spacer();
                                    if missing {
                                        ui.text(t(i18n::k::HIST_MISSING)).text_sm().muted();
                                    }
                                    if ui
                                        .button(t(i18n::k::HIST_COPY_TIP))
                                        .icon(IconName::Copy)
                                        .icon_only()
                                        .small()
                                        .outline()
                                        .disabled(it.texts.is_empty())
                                        .tooltip(t(i18n::k::HIST_COPY_TIP))
                                        .clicked()
                                    {
                                        copy_idx = Some(idx);
                                    }
                                    if ui
                                        .button(t(i18n::k::HIST_DEL_TIP))
                                        .icon(IconName::Trash)
                                        .icon_only()
                                        .small()
                                        .danger()
                                        .tooltip(t(i18n::k::HIST_DEL_TIP))
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                });
                            });
                        }
                    });
                });
            }
        }
    });

    if clear_all {
        let paths: Vec<PathBuf> = app
            .history
            .drain(..)
            .filter_map(|it| it.png_path)
            .collect();
        app.hist_missing.clear();
        app.hist_filter.clear();
        app.shot_frame_disk_path = None;
        app.reload_shot_frame_on_open = false;
        app.status = t(i18n::k::HIST_CLEARED).to_string();
        app.push_toast(t(i18n::k::TOAST_CLEARED), ToastKind::Info);
        ocr_flow::spawn_remove_history_files(paths);
        return;
    }
    if let Some(i) = copy_idx {
        if let Some(it) = app.history.get(i) {
            let joined = it.texts.join("\n");
            match platform::copy_text(&joined) {
                Ok(()) => {
                    let msg = i18n::ts(&app.lang, i18n::k::TOAST_COPIED).to_string();
                    app.push_toast(msg, ToastKind::Success);
                }
                Err(e) => {
                    app.status = i18n::fill(i18n::ts(&app.lang, i18n::k::COPY_FAIL), e);
                    app.push_toast(app.status.clone(), ToastKind::Danger);
                }
            }
        }
        return;
    }
    if let Some(i) = remove_idx {
        if i < app.history.len() {
            let it = app.history.remove(i);
            app.hist_missing.remove(&it.at);
            if app
                .shot_frame_disk_path
                .as_ref()
                .is_some_and(|(_, at, _)| *at == it.at)
            {
                app.shot_frame_disk_path = None;
                app.reload_shot_frame_on_open = false;
            }
            if let Some(p) = it.png_path {
                ocr_flow::spawn_remove_history_files(vec![p]);
            }
        }
        return;
    }
    if let Some(i) = restore_idx
        && let Some(it) = app.history.get(i).cloned() {
            let restored: Vec<UiLine> = it
                .texts
                .iter()
                .cloned()
                .zip(it.scores.iter().cloned())
                .map(|(text, score)| UiLine {
                    text,
                    score,
                    box_px: None,
                })
                .collect();
            app.lines = restored;
            app.texts = it.texts;
            app.locate = None;
            app.shot_frame = None;
            app.shot_frame_gen = app.shot_frame_gen.wrapping_add(1);
            app.preview_scaled = None;
            app.preview_fallback = it.thumb;
            app.reload_shot_frame_on_open = false;
            app.bump_preview();
            app.status = i18n::ts(&app.lang, i18n::k::HIST_RESTORED).to_string();
            match it.png_path {
                Some(path) => {
                    app.shot_frame_disk_path =
                        Some((app.shot_frame_gen, it.at, path.clone()));
                    if let Some(bus) = app.bus.clone() {
                        ocr_flow::spawn_load_history_full(bus, it.at, path, false);
                    }
                }
                None => {
                    app.shot_frame_disk_path = None;
                    app.hist_missing.insert(it.at);
                    app.status = i18n::ts(&app.lang, i18n::k::HIST_MISSING).to_string();
                }
            }
        }
}

pub(crate) fn paint_preview(app: &mut RumiApp, frame: &mut PaintFrame<'_>, rect: Rect) {
    frame.within(rect, |frame| {
        let Some(img) = &app.shot_frame else {
            if let Some(fb) = &app.preview_fallback {
                let (fw, fh) = fb.size();
                let img_rect = picker::fit_rect(rect, fw, fh);
                if img_rect.w >= 1.0 && img_rect.h >= 1.0 {
                    frame.rect(img_rect, Color::hex(0xffffff));
                    frame.pixels_scaled(img_rect, fw, fh, fb.rgba(), img_rect);
                }
            }
            return;
        };
        let img_rect = picker::fit_rect(rect, img.width, img.height);
        if img_rect.w < 1.0 || img_rect.h < 1.0 {
            return;
        }
        // 白色衬底（保证透明 PNG 与二维码可读可扫）
        frame.rect(img_rect, Color::hex(0xffffff));
        let dst_w = (img_rect.w * 2.0).round().max(1.0) as u32;
        let dst_h = (img_rect.h * 2.0).round().max(1.0) as u32;
        if img.width > dst_w || img.height > dst_h {
            let valid = app
                .preview_scaled
                .as_ref()
                .is_some_and(|(g, cw, ch, _)| {
                    *g == app.shot_frame_gen && *cw == dst_w && *ch == dst_h
                });
            if !valid
                && let Some(view) = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
                    img.width,
                    img.height,
                    &img.rgba,
                ) {
                    let resized = image::imageops::resize(
                        &view,
                        dst_w,
                        dst_h,
                        image::imageops::FilterType::Triangle,
                    );
                    app.preview_scaled =
                        Some((app.shot_frame_gen, dst_w, dst_h, resized.into_raw()));
                }
            if let Some((_, cw, ch, buf)) = &app.preview_scaled {
                frame.pixels_scaled(img_rect, *cw, *ch, buf, img_rect);
            } else {
                frame.pixels_scaled(img_rect, img.width, img.height, &img.rgba, img_rect);
            }
        } else {
            frame.pixels_scaled(img_rect, img.width, img.height, &img.rgba, img_rect);
        }

        // 忽略区域覆盖层
        for r in &app.ignore_regions {
            let bx = img_rect.x + r[0] * img_rect.w;
            let by = img_rect.y + r[1] * img_rect.h;
            let bw = ((r[2] - r[0]).max(0.0) * img_rect.w).max(2.0);
            let bh = ((r[3] - r[1]).max(0.0) * img_rect.h).max(2.0);
            let ir = Rect::new(bx, by, bw, bh);
            if app.edit_regions {
                frame.rect(ir, Color::hex(0xcc3d31).alpha(0.22));
                picker::draw_rect_border(frame, ir, 2.0, Color::hex(0xcc3d31));
                let del = Rect::new((ir.right() - 18.0).max(img_rect.x), ir.y, 18.0, 18.0);
                frame.rect(del, Color::hex(0xcc3d31));
                frame.rect(
                    Rect::new(del.x + 4.0, del.y + 8.0, 10.0, 2.0),
                    Color::hex(0xffffff),
                );
            } else {
                picker::draw_rect_border(frame, ir, 1.0, Color::hex(0xcc3d31).alpha(0.65));
            }
        }

        // 全部识别框淡色轮廓
        if app.show_all_boxes {
            let sx = img_rect.w / img.width.max(1) as f32;
            let sy = img_rect.h / img.height.max(1) as f32;
            let outline = Color::hex(0x3f5be0).alpha(0.32);
            for (idx, line) in app.lines.iter().enumerate() {
                if let Some(b) = line.box_px {
                    let is_sel = matches!(app.locate, Some((n, _)) if n == idx + 1);
                    if !is_sel {
                        let lr = Rect::new(
                            img_rect.x + b[0] * sx,
                            img_rect.y + b[1] * sy,
                            ((b[2] - b[0]).max(1.0) * sx).max(2.0),
                            ((b[3] - b[1]).max(1.0) * sy).max(2.0),
                        );
                        picker::draw_rect_border(frame, lr, 1.0, outline);
                    }
                }
            }
        }

        // 文字定位高亮框
        if let Some((_, b)) = app.locate {
            let sx = img_rect.w / img.width.max(1) as f32;
            let sy = img_rect.h / img.height.max(1) as f32;
            let lr = Rect::new(
                img_rect.x + b[0] * sx,
                img_rect.y + b[1] * sy,
                ((b[2] - b[0]).max(1.0) * sx).max(3.0),
                ((b[3] - b[1]).max(1.0) * sy).max(3.0),
            );
            frame.rect(lr, Color::hex(0x3f5be0).alpha(0.20));
            picker::draw_rect_border(frame, lr, 2.0, Color::hex(0x3f5be0));
        }

        // 拖拽中选区
        if let Some(start) = app.drag_start {
            let x = img_rect.x + start.0.min(app.drag_cur.0);
            let y = img_rect.y + start.1.min(app.drag_cur.1);
            let w = (app.drag_cur.0 - start.0).abs();
            let h = (app.drag_cur.1 - start.1).abs();
            let sel = Rect::new(x, y, w, h);
            if sel.w > 0.5 && sel.h > 0.5 {
                let color = if app.edit_regions {
                    Color::hex(0xcc3d31)
                } else {
                    Color::hex(0x3f5be0)
                };
                frame.rect(sel, color.alpha(0.20));
                picker::draw_rect_border(frame, sel, 2.0, color);
            }
        }
    });
}
