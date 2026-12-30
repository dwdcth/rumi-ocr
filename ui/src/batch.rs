//! batch —— 批量 OCR 页（纯函数核心 + CPUI 界面）。
//!
//! 迁移到 CPUI 0.4.3 后：
//! - 移除 `dioxus`、`rfd`、`base64`；
//! - 文件选择 / 文件夹选择 / TXT·MD·双层 PDF·QR 另存全部走 CPUI 原生异步 `Ui::show_file_dialog`；
//! - 支持直接将图片/PDF/文件夹拖入窗口追加到待处理列表（`ui.dropped_files()`）；
//! - 二维码预览直接用 `cpui::Bitmap::from_png` + `ui.image`；
//! - 保留全部纯函数（`render_batch`、`export_txt`、`export_md`、`filter_ignored_lines`、
//!   `export_dual_pdfs`、`collect_files_recursive` 等）与全部 7 个单测。

use std::path::{Path, PathBuf};

use cpui::{Bitmap, FileDialog, IconName, Ui};
use rumi_ocr::OcrLine;

use crate::bus::{AppMsg, UiBus};
use crate::i18n;
use crate::ocr_flow::{OcrOpts, UiLine};

/// 批量页可选扩展名（小写；与文件对话框过滤器同口径）
const BATCH_EXTS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "pdf"];

/// 递归收集文件数上限：超限截断并在状态行提示（防止选到巨型目录卡死）
pub const FOLDER_SCAN_CAP: usize = 500;

/// 单个文件的批量结果
#[derive(Clone, PartialEq)]
pub struct BatchFileOut {
    pub path: String,
    pub pages: Vec<Vec<UiLine>>,
    pub page_pngs: Vec<Vec<u8>>,
    pub lines_full: Vec<Vec<OcrLine>>,
    pub qr: Vec<String>,
    pub error: Option<String>,
}

impl BatchFileOut {
    pub fn ok(
        path: String,
        pages: Vec<Vec<UiLine>>,
        page_pngs: Vec<Vec<u8>>,
        lines_full: Vec<Vec<OcrLine>>,
        qr: Vec<String>,
    ) -> Self {
        Self {
            path,
            pages,
            page_pngs,
            lines_full,
            qr,
            error: None,
        }
    }
    pub fn err(path: String, why: String) -> Self {
        Self {
            path,
            pages: vec![],
            page_pngs: vec![],
            lines_full: vec![],
            qr: vec![],
            error: Some(why),
        }
    }
    #[cfg(test)]
    pub fn dual_pages(&self, lines: Vec<Vec<OcrLine>>) -> Vec<(Vec<u8>, Vec<OcrLine>)> {
        self.page_pngs.iter().cloned().zip(lines).collect()
    }
    pub fn all_text(&self) -> Vec<&str> {
        self.pages
            .iter()
            .flat_map(|p| p.iter().map(|l| l.text.as_str()))
            .collect()
    }
}

/// 批量核心：逐文件 装载(png/jpg/webp/pdf) → 识别(引擎分发) → 可选 QR。
pub fn render_batch<F: FnMut(usize, usize)>(
    files: &[String],
    with_qr: bool,
    mut progress: F,
) -> Vec<BatchFileOut> {
    let total = files.len();
    let mut out = Vec::with_capacity(total);
    for (i, path) in files.iter().enumerate() {
        let r = process_one(path, with_qr);
        out.push(r);
        progress(i + 1, total);
    }
    out
}

fn process_one(path: &str, with_qr: bool) -> BatchFileOut {
    let p = Path::new(path);
    let st = crate::settings::get();
    let opts = OcrOpts::from_settings();
    let is_native = matches!(st.engine_choice(), rumi_core::settings::EngineChoice::Native);
    let mut pages = Vec::new();
    let mut page_pngs = Vec::new();
    let mut lines_full = Vec::new();
    let mut qr = Vec::new();

    let mut handle_chunk = |chunk: &[image::RgbaImage], total_hint: usize| -> Result<(), String> {
        if pages.capacity() == 0 && total_hint > 0 {
            pages.reserve(total_hint);
            page_pngs.reserve(total_hint);
            lines_full.reserve(total_hint);
        }
        if with_qr {
            qr.extend(chunk.iter().flat_map(rumi_ocr::scan_qr));
        }
        if is_native && chunk.len() > 1 {
            let masked: Vec<Option<image::RgbaImage>> = chunk
                .iter()
                .map(|frame| {
                    if st.ignore_regions.is_empty() {
                        None
                    } else {
                        let mut m = frame.clone();
                        let (w, h) = m.dimensions();
                        rumi_core::pipeline::apply_ignore_regions_rgba(
                            m.as_mut(),
                            w,
                            h,
                            &st.ignore_regions,
                        );
                        Some(m)
                    }
                })
                .collect();
            let refs: Vec<&image::RgbaImage> = chunk
                .iter()
                .zip(&masked)
                .map(|(orig, m)| m.as_ref().unwrap_or(orig))
                .collect();
            let batch_raw = rumi_ocr::OcrEngine::global()
                .recognize_many_refs(&refs)
                .map_err(|e| e.to_string())?;
            for (frame, raw) in chunk.iter().zip(batch_raw) {
                let (png, raw) = export_page(frame, raw)?;
                pages.push(to_ui_lines(raw.clone(), &opts));
                lines_full.push(raw);
                page_pngs.push(png);
            }
        } else {
            for frame in chunk {
                let raw = rumi_core::RumiBackend::global()
                    .recognize_raw_rgba_with_settings(frame, &st, Some(false), &[])
                    .map(|(lines, _)| lines)?;
                let (png, raw) = export_page(frame, raw)?;
                pages.push(to_ui_lines(raw.clone(), &opts));
                lines_full.push(raw);
                page_pngs.push(png);
            }
        }
        Ok(())
    };

    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        let mut inner_err: Option<String> = None;
        let res = rumi_ocr::for_each_pdf_batch(p, 4, |_start, total, chunk| {
            handle_chunk(&chunk, total).map_err(|e| {
                inner_err = Some(e.clone());
                rumi_ocr::OcrError::Pdf(e)
            })
        });
        if let Err(e) = res {
            return BatchFileOut::err(
                path.to_string(),
                inner_err.unwrap_or_else(|| e.to_string()),
            );
        }
    } else {
        let frame = match rumi_ocr::load_frame(p) {
            Ok(f) => f,
            Err(e) => return BatchFileOut::err(path.to_string(), e.to_string()),
        };
        if let Err(e) = handle_chunk(std::slice::from_ref(&frame), 1) {
            return BatchFileOut::err(path.to_string(), e);
        }
    }
    BatchFileOut::ok(path.to_string(), pages, page_pngs, lines_full, qr)
}

fn to_ui_lines(raw: Vec<OcrLine>, opts: &OcrOpts) -> Vec<UiLine> {
    let rules = rumi_ocr::postprocess::PostRules {
        ignore_regex: opts.ignore.clone(),
    };
    let p = rumi_ocr::postprocess::postprocess(&raw, opts.layout, &rules);
    crate::ocr_flow::processed_to_ui(p, &raw)
}

fn export_page(
    img: &image::RgbaImage,
    lines: Vec<OcrLine>,
) -> Result<(Vec<u8>, Vec<OcrLine>), String> {
    Ok((crate::ocr_flow::frame_to_png(img)?, lines))
}

fn searchable_pdf_name(path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("rumi");
    format!("{stem}.searchable.pdf")
}

#[cfg(test)]
pub use rumi_core::pipeline::filter_ignored_lines;

fn export_dual_pdfs(outs: &[BatchFileOut], dir: &Path) -> String {
    let rules = crate::settings::get().ignore_rules;
    let (mut ok, mut written, mut skipped) = (0usize, 0usize, 0usize);
    let mut errs: Vec<String> = Vec::new();
    for o in outs {
        if o.error.is_some() {
            continue;
        }
        let refs: Vec<(&[u8], &[OcrLine])> = o
            .page_pngs
            .iter()
            .zip(&o.lines_full)
            .map(|(png, lines)| (png.as_slice(), lines.as_slice()))
            .collect();
        let out_path = dir.join(searchable_pdf_name(&o.path));
        match rumi_core::pipeline::export_dual_pdf_to_path_refs(&out_path, &refs, &rules) {
            Ok(s) => {
                ok += 1;
                written += s.written;
                skipped += s.skipped;
            }
            Err(e) => errs.push(format!("{}: {e}", short_name(&o.path))),
        }
    }
    let mut s = i18n::filln(
        i18n::tt(i18n::k::BATCH_DUAL_PDF_SUMMARY),
        &[&ok, &written, &skipped],
    );
    for e in &errs {
        s.push_str(&format!("；❌ {e}"));
    }
    s
}

pub fn export_txt(outs: &[BatchFileOut]) -> String {
    let mut s = String::new();
    for o in outs {
        s.push_str(&format!("==== {} ====\n", short_name(&o.path)));
        for t in o.all_text() {
            s.push_str(t);
            s.push('\n');
        }
        for q in &o.qr {
            s.push_str(&format!("[QR] {q}\n"));
        }
        if let Some(e) = &o.error {
            s.push_str(&format!("[错误] {e}\n"));
        }
        s.push('\n');
    }
    s
}

pub fn export_md(outs: &[BatchFileOut]) -> String {
    let mut s = String::from("# Rumi 批量识别结果\n\n");
    for o in outs {
        s.push_str(&format!("## {}\n\n", short_name(&o.path)));
        if let Some(e) = &o.error {
            s.push_str(&format!("> ❌ {e}\n\n"));
            continue;
        }
        for t in o.all_text() {
            s.push_str(&format!("{}  \n", t.trim_end()));
        }
        for q in &o.qr {
            s.push_str(&format!("\n`[QR] {q}`\n"));
        }
        s.push('\n');
    }
    s
}

fn short_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

pub fn collect_files_recursive(root: &Path) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let truncated = walk_dir(root, &mut out);
    (out, truncated)
}

fn walk_dir(dir: &Path, out: &mut Vec<String>) -> bool {
    if out.len() >= FOLDER_SCAN_CAP {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut entries: Vec<std::fs::DirEntry> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if walk_dir(&e.path(), out) {
                return true;
            }
        } else if ft.is_file() {
            let matched = e
                .path()
                .extension()
                .is_some_and(|ext| BATCH_EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x)));
            if matched {
                if out.len() >= FOLDER_SCAN_CAP {
                    return true;
                }
                out.push(e.path().display().to_string());
            }
        }
    }
    false
}

fn timestamp() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{t}")
}

fn is_supported_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| BATCH_EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x)))
}

/// 保持原顺序追加并去重路径（防止拖放/多选重复识别同一文件）。
pub(crate) fn extend_unique_paths(target: &mut Vec<String>, incoming: impl IntoIterator<Item = String>) -> usize {
    let mut seen: std::collections::HashSet<String> = target.iter().cloned().collect();
    let mut added = 0usize;
    for p in incoming {
        if seen.insert(p.clone()) {
            target.push(p);
            added += 1;
        }
    }
    added
}

fn parent_dir(path: &str) -> &str {
    Path::new(path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
}

// ── CPUI 状态与界面 ──────────────────────────────────────────────────────────

pub struct BatchState {
    pub files: Vec<String>,
    pub results: Option<Vec<BatchFileOut>>,
    pub status: String,
    pub progress: Option<(usize, usize)>,
    pub with_qr: bool,
    pub qr_open: bool,
    pub qr_text: String,
    pub qr_scale: String,
    pub qr_png_bytes: Option<Vec<u8>>,
    pub qr_bitmap: Option<Bitmap>,
    /// 关窗进入托盘驻留后是否已释放 `page_pngs`/`lines_full`（文本结果仍保留）。
    pub dual_pdf_evicted: bool,
}

impl Default for BatchState {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            results: None,
            status: String::new(),
            progress: None,
            with_qr: false,
            qr_open: false,
            qr_text: String::new(),
            qr_scale: "8".to_string(),
            qr_png_bytes: None,
            qr_bitmap: None,
            dual_pdf_evicted: false,
        }
    }
}

impl BatchState {
    /// 关窗进入托盘驻留时释放大体积派生缓存（二维码位图、各页 PNG 与原始框坐标）。
    ///
    /// 保留识别文本行、二维码文本与错误状态，重开窗口后仍可查看、复制、导出 TXT/MD；
    /// 并置位 `dual_pdf_evicted` 提示用户重新识别后再导出双层 PDF。
    pub fn release_heavy_caches_for_tray(&mut self) -> usize {
        self.qr_bitmap = None;
        let mut freed_pages = 0usize;
        if let Some(outs) = &mut self.results {
            for o in outs {
                if !o.page_pngs.is_empty() {
                    freed_pages += o.page_pngs.len();
                    o.page_pngs.clear();
                    o.page_pngs.shrink_to_fit();
                }
                if !o.lines_full.is_empty() {
                    o.lines_full.clear();
                    o.lines_full.shrink_to_fit();
                }
            }
        }
        if freed_pages > 0 {
            self.dual_pdf_evicted = true;
        }
        freed_pages
    }
}

/// 在 `App::ui` 顶部无条件轮询批量页所有原生文件对话框结果，防止切页签后丢帧。
pub fn handle_file_dialogs(ui: &mut Ui<'_>, state: &mut BatchState, bus: &UiBus) {
    if let Some(paths) = ui.file_dialog_result("batch-pick-files") {
        let mut next = Vec::new();
        extend_unique_paths(&mut next, paths.iter().map(|p| p.display().to_string()));
        state.files = next;
        state.status = i18n::tt(i18n::k::BATCH_STATUS_SELECTED).to_string();
    }
    if let Some(paths) = ui.file_dialog_result("batch-pick-folder")
        && let Some(dir) = paths.first().cloned()
    {
        bus.spawn(move |bus| {
            let (files, truncated) = collect_files_recursive(&dir);
            bus.send(AppMsg::BatchFolderCollected { files, truncated });
        });
    }
    if let Some(paths) = ui.file_dialog_result("batch-save-txt")
        && let (Some(path), Some(outs)) = (paths.first(), &state.results)
    {
        let text = export_txt(outs);
        match std::fs::write(path, text) {
            Ok(()) => {
                state.status = i18n::fill(i18n::tt(i18n::k::EXPORT_OK), path.display());
            }
            Err(e) => {
                state.status = i18n::fill(i18n::tt(i18n::k::EXPORT_FAIL), e);
            }
        }
    }
    if let Some(paths) = ui.file_dialog_result("batch-save-md")
        && let (Some(path), Some(outs)) = (paths.first(), &state.results)
    {
        let text = export_md(outs);
        match std::fs::write(path, text) {
            Ok(()) => {
                state.status = i18n::fill(i18n::tt(i18n::k::EXPORT_OK), path.display());
            }
            Err(e) => {
                state.status = i18n::fill(i18n::tt(i18n::k::EXPORT_FAIL), e);
            }
        }
    }
    if let Some(paths) = ui.file_dialog_result("batch-export-dual-pdf")
        && let (Some(dir), Some(outs)) = (paths.first().cloned(), &state.results)
    {
        let ok_outs: Vec<BatchFileOut> = outs
            .iter()
            .filter(|o| o.error.is_none() && !o.page_pngs.is_empty())
            .cloned()
            .collect();
        if !ok_outs.is_empty() {
            bus.spawn(move |bus| {
                let summary = export_dual_pdfs(&ok_outs, &dir);
                bus.send(AppMsg::BatchDualPdfDone(summary));
            });
        }
    }
    if let Some(paths) = ui.file_dialog_result("batch-save-qr")
        && let Some(path) = paths.first()
    {
        match &state.qr_png_bytes {
            Some(bytes) => match std::fs::write(path, bytes) {
                Ok(()) => {
                    state.status = i18n::fill(i18n::tt(i18n::k::QR_SAVE_OK), path.display());
                }
                Err(e) => {
                    state.status = i18n::fill(i18n::tt(i18n::k::QR_SAVE_FAIL), e);
                }
            },
            None => {
                state.status = i18n::tt(i18n::k::QR_SAVE_STALE).to_string();
            }
        }
    }
}

pub fn draw_batch_page(
    ui: &mut Ui<'_>,
    state: &mut BatchState,
    busy: &mut bool,
    bus: &UiBus,
    lang: &str,
) {
    let t = |k: &'static str| i18n::ts(lang, k);

    // 1. 消费拖拽进窗口的文件/文件夹（目录递归扫描移至后台线程防阻塞 UI）
    let dropped: Vec<PathBuf> = ui.dropped_files().to_vec();
    if !dropped.is_empty() {
        let mut incoming_files = Vec::new();
        for path in dropped {
            if path.is_dir() {
                bus.spawn(move |bus| {
                    let (files, truncated) = collect_files_recursive(&path);
                    bus.send(AppMsg::BatchFolderCollected { files, truncated });
                });
            } else if path.is_file() && is_supported_file(&path) {
                incoming_files.push(path.display().to_string());
            }
        }
        let added = extend_unique_paths(&mut state.files, incoming_files);
        if added > 0 {
            state.status = i18n::tt(i18n::k::BATCH_STATUS_SELECTED).to_string();
        }
    }

    let busy_v = *busy;
    let files_empty = state.files.is_empty();
    let results_some = state.results.is_some();
    let has_ok = state
        .results
        .as_ref()
        .is_some_and(|rs| rs.iter().any(|o| o.error.is_none()));
    let has_dual_pdf = state
        .results
        .as_ref()
        .is_some_and(|rs| rs.iter().any(|o| o.error.is_none() && !o.page_pngs.is_empty()));
    let btn_start = match (busy_v, state.progress) {
        (true, Some((done, total))) => {
            i18n::filln(t(i18n::k::BATCH_PROGRESS_RUNNING), &[&done, &total])
        }
        (true, None) => t(i18n::k::BTN_RECOGNIZING).to_string(),
        _ => t(i18n::k::BATCH_START).to_string(),
    };

    let mut remove_idx: Option<usize> = None;
    let mut clear_queue = false;
    let mut copy_all_outs = false;
    let mut copy_item_idx: Option<usize> = None;

    ui.column().w_fill().gap(12).children(|ui| {
        ui.title(t(i18n::k::PAGE_BATCH));

        // 工具行：左按钮组，右选项组
        ui.flow().w_fill().gap(8).children(|ui| {
            if ui
                .button(t(i18n::k::BATCH_PICK))
                .icon(IconName::Files)
                .disabled(busy_v)
                .clicked()
            {
                ui.show_file_dialog(
                    "batch-pick-files",
                    FileDialog::open_files().filter(t(i18n::k::BATCH_FILTER_MEDIA), &BATCH_EXTS),
                );
            }
            if ui
                .button(t(i18n::k::BATCH_PICK_FOLDER))
                .icon(IconName::FolderOpen)
                .disabled(busy_v)
                .clicked()
            {
                ui.show_file_dialog("batch-pick-folder", FileDialog::open_folder());
            }
            if !files_empty
                && ui
                    .button(t(i18n::k::BATCH_CLEAR_QUEUE))
                    .icon(IconName::Trash)
                    .outline()
                    .disabled(busy_v)
                    .clicked()
            {
                clear_queue = true;
            }
            let start_shortcut = !busy_v && !files_empty && ui.shortcut_pressed(cpui::Shortcut::command(cpui::Key::Enter));
            if ui
                .button(&btn_start)
                .primary()
                .loading(busy_v)
                .disabled(busy_v || files_empty)
                .tooltip(crate::enter_shortcut_label())
                .clicked()
                || start_shortcut
            {
                *busy = true;
                state.results = None;
                state.dual_pdf_evicted = false;
                state.progress = Some((0, state.files.len()));
                state.status = i18n::tt(i18n::k::BATCH_STATUS_RUNNING).to_string();
                let fs = state.files.clone();
                let qr = state.with_qr;
                bus.spawn(move |bus| {
                    let outs = render_batch(&fs, qr, |done, total| {
                        bus.send(AppMsg::BatchProgress { done, total });
                    });
                    bus.send(AppMsg::BatchDone(outs));
                });
            }
            if results_some {
                if ui
                    .button(t(i18n::k::BATCH_COPY_ALL))
                    .icon(IconName::Copy)
                    .outline()
                    .disabled(!has_ok)
                    .clicked()
                {
                    copy_all_outs = true;
                }
                if ui
                    .button(t(i18n::k::BATCH_EXPORT_TXT))
                    .icon(IconName::Download)
                    .clicked()
                {
                    ui.show_file_dialog(
                        "batch-save-txt",
                        FileDialog::save_file().file_name(format!("rumi_batch_{}.txt", timestamp())),
                    );
                }
                if ui
                    .button(t(i18n::k::BATCH_EXPORT_MD))
                    .icon(IconName::FileMarkdown)
                    .clicked()
                {
                    ui.show_file_dialog(
                        "batch-save-md",
                        FileDialog::save_file().file_name(format!("rumi_batch_{}.md", timestamp())),
                    );
                }
            }
            let mut dual_btn = ui
                .button(t(i18n::k::BATCH_DUAL_PDF))
                .outline()
                .disabled(busy_v || !has_dual_pdf);
            if state.dual_pdf_evicted && has_ok && !has_dual_pdf {
                dual_btn = dual_btn.tooltip(t(i18n::k::BATCH_DUAL_PDF_EVICTED_TIP));
            }
            if dual_btn.clicked() {
                ui.show_file_dialog("batch-export-dual-pdf", FileDialog::open_folder());
            }

            ui.spacer();
            ui.checkbox(&mut state.with_qr, t(i18n::k::BATCH_WITH_QR));
            let qr_label = format!(
                "{} {}",
                if state.qr_open { "▾" } else { "▸" },
                t(i18n::k::BATCH_QR_TITLE)
            );
            if ui.button(qr_label).small().outline().clicked() {
                state.qr_open = !state.qr_open;
            }
        });

        if busy_v && let Some((done, total)) = state.progress {
            let frac = (done as f64) / (total.max(1) as f64);
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                ui.progress(frac).w_fill();
                ui.text(format!("{done}/{total}")).text_sm().muted().mono();
            });
        }

        if !state.status.is_empty() {
            let color = if state.status.starts_with('❌') {
                ui.theme().danger
            } else if state.status.starts_with('✅') {
                ui.theme().success
            } else {
                ui.theme().muted_foreground
            };
            ui.text(&state.status).text_sm().text_color(color);
        }

        // 文件列表或空态
        if files_empty {
            ui.card().w_fill().p(32).gap(8).children(|ui| {
                ui.empty(t(i18n::k::BATCH_EMPTY_TITLE))
                    .icon(IconName::Files)
                    .description(t(i18n::k::BATCH_EMPTY_DROP_SUB))
                    .children(|ui| {
                        ui.row().gap(8).items_center().children(|ui| {
                            if ui
                                .button(t(i18n::k::BATCH_PICK))
                                .icon(IconName::Files)
                                .primary()
                                .disabled(busy_v)
                                .clicked()
                            {
                                ui.show_file_dialog(
                                    "batch-pick-files",
                                    FileDialog::open_files()
                                        .filter(t(i18n::k::BATCH_FILTER_MEDIA), &BATCH_EXTS),
                                );
                            }
                            if ui
                                .button(t(i18n::k::BATCH_PICK_FOLDER))
                                .icon(IconName::FolderOpen)
                                .outline()
                                .disabled(busy_v)
                                .clicked()
                            {
                                ui.show_file_dialog("batch-pick-folder", FileDialog::open_folder());
                            }
                        });
                    });
            });
        } else {
            let q_len = state.files.len();
            let q_h = (q_len as f32 * 28.0 + 6.0).clamp(40.0, 210.0);
            let muted_fg = ui.theme().muted_foreground;
            ui.card().w_fill().p(12).gap(8).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.heading(t(i18n::k::BATCH_QUEUE_HEADER));
                    ui.badge(q_len);
                });
                ui.scroll().w_fill().h(q_h).children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for (i, f) in state.files.iter().enumerate() {
                            let name = short_name(f);
                            let dir = parent_dir(f);
                            ui.key((i, f.as_str()), |ui| {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.icon(IconName::File).size(14).text_color(muted_fg);
                                    ui.text(name).text_sm().font_semibold();
                                    if !dir.is_empty() {
                                        ui.text(dir).text_sm().muted().truncate();
                                    }
                                    ui.spacer();
                                    if ui
                                        .button(t(i18n::k::BATCH_REMOVE))
                                        .icon(IconName::Close)
                                        .icon_only()
                                        .small()
                                        .ghost()
                                        .tooltip(t(i18n::k::BATCH_REMOVE))
                                        .clicked()
                                    {
                                        remove_idx = Some(i);
                                    }
                                });
                            });
                        }
                    });
                });
            });
        }

        // 识别结果列表
        if let Some(outs) = &state.results {
            for (idx, o) in outs.iter().enumerate() {
                ui.key(("batch-out", idx, o.path.as_str()), |ui| {
                    ui.card().w_fill().p(12).gap(6).children(|ui| {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(short_name(&o.path)).font_semibold().text_sm();
                            if o.error.is_some() {
                                ui.badge(t(i18n::k::BATCH_FAIL_BADGE)).danger();
                            } else {
                                let lines_n = o.all_text().len();
                                ui.badge(i18n::fill(t(i18n::k::BATCH_LINES_BADGE), lines_n))
                                    .success();
                            }
                            ui.spacer();
                            if o.error.is_none()
                                && ui
                                    .button(t(i18n::k::BATCH_COPY_ITEM))
                                    .icon(IconName::Copy)
                                    .icon_only()
                                    .small()
                                    .outline()
                                    .tooltip(t(i18n::k::BATCH_COPY_ITEM))
                                    .clicked()
                            {
                                copy_item_idx = Some(idx);
                            }
                        });
                        if let Some(e) = &o.error {
                            let danger = ui.theme().danger;
                            ui.text(format!("❌ {e}")).text_sm().text_color(danger);
                        } else {
                            for line in o.all_text() {
                                ui.text(line).text_sm();
                            }
                            for q in &o.qr {
                                ui.row().gap(6).items_center().children(|ui| {
                                    ui.badge("QR").primary();
                                    ui.text(q).text_sm();
                                });
                            }
                        }
                    });
                });
            }
        }

        // P2 #13：生成二维码折叠卡（重开主窗时若 bitmap 已被释放，按 PNG 字节懒解码）
        if state.qr_open {
            if state.qr_bitmap.is_none()
                && let Some(bytes) = &state.qr_png_bytes
                && let Ok(bmp) = Bitmap::from_png(bytes)
            {
                state.qr_bitmap = Some(bmp);
            }
            ui.card().w_fill().p(14).gap(10).children(|ui| {
                ui.heading(t(i18n::k::BATCH_QR_TITLE));
                ui.text(t(i18n::k::BATCH_QR_TEXT)).text_sm().muted();
                ui.textarea(&mut state.qr_text)
                    .placeholder(t(i18n::k::BATCH_QR_PLACEHOLDER))
                    .multiline(3)
                    .w_fill();
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(t(i18n::k::BATCH_QR_SCALE)).text_sm().muted();
                    let scale_submitted = ui.text_input(&mut state.qr_scale).w(80).submitted();
                    if ui
                        .button(t(i18n::k::BATCH_QR_GENERATE))
                        .primary()
                        .disabled(busy_v)
                        .clicked()
                        || (scale_submitted && !busy_v)
                    {
                        let text = state.qr_text.clone();
                        if text.is_empty() {
                            state.status = i18n::tt(i18n::k::QR_ERR_EMPTY).to_string();
                        } else {
                            match state.qr_scale.trim().parse::<u8>() {
                                Err(_) => {
                                    state.status =
                                        i18n::tt(i18n::k::QR_ERR_SCALE_PARSE).to_string();
                                }
                                Ok(0) | Ok(33..) => {
                                    state.status =
                                        i18n::tt(i18n::k::QR_ERR_SCALE_RANGE).to_string();
                                }
                                Ok(scale) => {
                                    bus.spawn(move |bus| {
                                        let res = rumi_core::pipeline::make_qr_png(&text, scale)
                                            .map_err(|e| e.to_string());
                                        bus.send(AppMsg::QrGenerated(res));
                                    });
                                }
                            }
                        }
                    }
                    if state.qr_png_bytes.is_some()
                        && ui
                            .button(t(i18n::k::BATCH_QR_SAVE))
                            .icon(IconName::Save)
                            .outline()
                            .clicked()
                    {
                        ui.show_file_dialog(
                            "batch-save-qr",
                            FileDialog::save_file()
                                .file_name(format!("rumi_qr_{}.png", timestamp()))
                                .filter("PNG", &["png"]),
                        );
                    }
                });
                if let Some(bmp) = &state.qr_bitmap {
                    ui.image(bmp).size(220, 220);
                }
            });
        }
    });

    if clear_queue {
        state.files.clear();
        state.results = None;
        state.progress = None;
        state.status.clear();
        ui.toast(t(i18n::k::TOAST_CLEARED)).primary();
    }
    if copy_all_outs
        && let Some(outs) = &state.results {
            match crate::copy_text(&export_txt(outs)) {
                Ok(()) => {
                    ui.toast(t(i18n::k::BATCH_COPIED_TOAST)).success();
                }
                Err(e) => {
                    state.status = i18n::fill(i18n::tt(i18n::k::COPY_FAIL), e);
                }
            }
        }
    if let Some(idx) = copy_item_idx
        && let Some(o) = state.results.as_ref().and_then(|rs| rs.get(idx)) {
            match crate::copy_text(&o.all_text().join("\n")) {
                Ok(()) => {
                    ui.toast(t(i18n::k::TOAST_COPIED)).success();
                }
                Err(e) => {
                    state.status = i18n::fill(i18n::tt(i18n::k::COPY_FAIL), e);
                }
            }
        }
    if let Some(i) = remove_idx
        && i < state.files.len() {
            state.files.remove(i);
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extend_unique_paths_deduplicates_preserving_order() {
        let mut list = vec!["/a.png".to_string(), "/b.pdf".to_string()];
        let added = extend_unique_paths(
            &mut list,
            vec!["/b.pdf".into(), "/c.jpg".into(), "/a.png".into(), "/c.jpg".into()],
        );
        assert_eq!(added, 1);
        assert_eq!(list, vec!["/a.png", "/b.pdf", "/c.jpg"]);
    }

    #[test]
    fn render_batch_reports_missing_file_and_continues() {
        let outs = render_batch(
            &["/nonexistent/a.png".into(), "/nonexistent/b.pdf".into()],
            false,
            |_, _| {},
        );
        assert_eq!(outs.len(), 2);
        assert!(outs[0].error.is_some() && outs[1].error.is_some());
        assert!(outs[0].pages.is_empty() && outs[0].qr.is_empty());
    }

    #[test]
    fn exports_contain_headers_lines_and_qr() {
        let line = |t: &str| UiLine {
            text: t.into(),
            score: "1.00".into(),
            box_px: None,
        };
        let outs = vec![
            BatchFileOut::ok(
                "/tmp/dir/alpha.png".into(),
                vec![vec![line("你好"), line("World")]],
                vec![],
                vec![],
                vec!["https://x.example".into()],
            ),
            BatchFileOut::err("/tmp/beta.pdf".into(), "打不开".into()),
        ];
        let txt = export_txt(&outs);
        assert!(txt.contains("==== alpha.png ===="));
        assert!(txt.contains("你好"));
        assert!(txt.contains("[QR] https://x.example"));
        assert!(txt.contains("[错误] 打不开"));

        let md = export_md(&outs);
        assert!(md.contains("## alpha.png"));
        assert!(md.contains("## beta.pdf"));
        assert!(md.contains("❌ 打不开"));
    }

    fn test_dir(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("rumi-batch-{tag}-{}-{n}", std::process::id()))
    }

    fn tiny_png(shade: u8) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([shade, shade, shade, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn export_page_pairs_png_with_lines_for_dual_pdf() {
        let (w, h) = (7u32, 4u32);
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([9, 9, 9, 255]));
        let line = |t: &str| OcrLine {
            text: t.into(),
            score: 0.8,
            r#box: [[0.0; 2]; 4],
        };
        let (png, lines) = export_page(&img, vec![line("你好"), line("ok")]).expect("PNG 编码");
        let decoded = image::load_from_memory(&png).expect("PNG 可解码");
        assert_eq!((decoded.width(), decoded.height()), (w, h));
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["你好", "ok"]);

        let (png2, _) = export_page(&img, vec![]).expect("第二页编码");
        let out = BatchFileOut::ok(
            "/tmp/x.png".into(),
            vec![vec![], vec![]],
            vec![png, png2],
            vec![vec![line("a")], vec![]],
            vec![],
        );
        let pages = out.dual_pages(out.lines_full.clone());
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].1.len(), 1);
        assert_eq!(pages[0].1[0].text, "a");
        assert!(pages[1].1.is_empty());
        let page2 = image::load_from_memory(&pages[1].0).unwrap();
        assert_eq!((page2.width(), page2.height()), (w, h));
    }

    #[test]
    fn searchable_pdf_name_strips_extension() {
        assert_eq!(
            searchable_pdf_name("/tmp/dir/扫描件.pdf"),
            "扫描件.searchable.pdf"
        );
        assert_eq!(searchable_pdf_name("a/b/c.PNG"), "c.searchable.pdf");
        assert_eq!(searchable_pdf_name("noext"), "noext.searchable.pdf");
    }

    #[test]
    fn export_dual_pdfs_skips_failures_and_summarizes() {
        let dir = test_dir("dual");
        std::fs::create_dir_all(&dir).unwrap();
        let line = || OcrLine {
            text: String::new(),
            score: 1.0,
            r#box: [[0.0; 2]; 4],
        };
        let outs = vec![
            BatchFileOut::ok(
                "/d/甲.png".into(),
                vec![vec![]],
                vec![tiny_png(200)],
                vec![vec![line()]],
                vec![],
            ),
            BatchFileOut::ok(
                "/d/乙.png".into(),
                vec![vec![]],
                vec![b"not a png".to_vec()],
                vec![vec![line()]],
                vec![],
            ),
            BatchFileOut::err("/d/丙.png".into(), "打不开".into()),
        ];
        let summary = export_dual_pdfs(&outs, &dir);
        assert!(summary.contains("导出 1 个（写入 0 行/跳过 0 行）"), "{summary}");
        assert!(summary.contains("❌ 乙.png"), "失败文件要标红出现在汇总：{summary}");
        assert!(!summary.contains("丙"), "识别失败的文件不参与导出：{summary}");
        assert!(dir.join("甲.searchable.pdf").is_file());
        assert!(!dir.join("乙.searchable.pdf").exists());
        assert!(!dir.join("丙.searchable.pdf").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn collect_files_recursive_walks_filters_and_caps() {
        use std::fs;
        let root = test_dir("folder-scan");
        let nested = root.join("子目录").join("更深");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(root.join(".hidden_dir")).unwrap();
        fs::write(root.join("a.png"), b"p").unwrap();
        fs::write(root.join("b.txt"), b"not-ocr").unwrap();
        fs::write(nested.join("c.JPG"), b"p").unwrap();
        fs::write(nested.join("d.jpeg"), b"p").unwrap();
        fs::write(nested.join("e.webp"), b"p").unwrap();
        fs::write(nested.join("f.pdf"), b"p").unwrap();
        fs::write(nested.join("g"), b"noext").unwrap();
        fs::write(root.join(".hidden_dir").join("h.png"), b"p").unwrap();
        fs::write(root.join(".dotfile.png"), b"p").unwrap();
        fs::write(root.join("hidden-link.png"), b"p").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("a.png"), root.join("link-to-file.png")).unwrap();
            std::os::unix::fs::symlink(&nested, root.join("link-to-dir")).unwrap();
        }

        let (files, truncated) = collect_files_recursive(&root);
        assert!(!truncated);
        let names: Vec<String> = files
            .iter()
            .map(|p| Path::new(p).file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), files.len());
        assert!(names.contains(&"a.png".to_string()));
        assert!(names.contains(&"c.JPG".to_string()));
        assert!(names.contains(&"d.jpeg".to_string()));
        assert!(names.contains(&"e.webp".to_string()));
        assert!(names.contains(&"f.pdf".to_string()));
        assert!(!names.contains(&"b.txt".to_string()));
        assert!(!names.contains(&"g".to_string()));
        assert!(!names.contains(&"h.png".to_string()));
        assert!(!names.contains(&".dotfile.png".to_string()));
        assert!(!names.contains(&"link-to-file.png".to_string()));
        assert_eq!(files.iter().filter(|p| p.contains("更深")).count(), 4);
        assert!(files.iter().all(|p| p.starts_with(root.to_string_lossy().as_ref())));

        let capped = test_dir("folder-cap");
        fs::create_dir_all(&capped).unwrap();
        fs::write(capped.join("keep1.pdf"), b"p").unwrap();
        fs::write(capped.join("keep2.pdf"), b"p").unwrap();
        for i in 0..FOLDER_SCAN_CAP {
            fs::write(capped.join(format!("{i:04}.png")), b"p").unwrap();
        }
        fs::write(capped.join("overflow.pdf"), b"p").unwrap();
        let (files2, truncated2) = collect_files_recursive(&capped);
        assert!(truncated2);
        assert_eq!(files2.len(), FOLDER_SCAN_CAP);

        let (empty, t3) = collect_files_recursive(&test_dir("folder-absent"));
        assert!(empty.is_empty() && !t3);

        fs::remove_dir_all(&root).ok();
        fs::remove_dir_all(&capped).ok();
    }

    #[test]
    fn filter_ignored_lines_drops_matched_keeps_boxes() {
        let line = |t: &str, y: f32| OcrLine {
            text: t.into(),
            score: 0.9,
            r#box: [[0.0, y], [100.0, y], [100.0, y + 20.0], [0.0, y + 20.0]],
        };
        let pages = vec![
            vec![
                line("正文第一行", 0.0),
                line("内部资料 严禁传播", 30.0),
                line("正文第二行", 60.0),
            ],
            vec![line("https://ads.example.com", 0.0), line("第二页正文", 40.0)],
        ];
        let rules = vec![
            "^内部资料".to_string(),
            "https?://".to_string(),
            "([unclosed".to_string(),
        ];
        let out = filter_ignored_lines(pages, &rules);
        assert_eq!(out.len(), 2);
        let texts0: Vec<&str> = out[0].iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts0, vec!["正文第一行", "正文第二行"]);
        let texts1: Vec<&str> = out[1].iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts1, vec!["第二页正文"]);
        assert_eq!(
            out[0][1].r#box,
            [[0.0, 60.0], [100.0, 60.0], [100.0, 80.0], [0.0, 80.0]]
        );
        let pages2 = vec![vec![line("x", 0.0)]];
        assert_eq!(filter_ignored_lines(pages2.clone(), &[]), pages2);
    }

    #[test]
    fn release_heavy_caches_for_tray_frees_pngs_and_keeps_text() {
        let mut state = BatchState::default();
        let line = UiLine {
            text: "保留文本".into(),
            score: "99%".into(),
            box_px: None,
        };
        let raw_line = OcrLine {
            text: "保留文本".into(),
            score: 0.99,
            r#box: [[0.0; 2]; 4],
        };
        state.results = Some(vec![BatchFileOut::ok(
            "/tmp/a.pdf".into(),
            vec![vec![line]],
            vec![tiny_png(120), tiny_png(140)],
            vec![vec![raw_line]],
            vec!["https://example.com".into()],
        )]);
        let freed = state.release_heavy_caches_for_tray();
        assert_eq!(freed, 2);
        assert!(state.dual_pdf_evicted);
        let out = &state.results.as_ref().unwrap()[0];
        assert!(out.page_pngs.is_empty());
        assert!(out.lines_full.is_empty());
        assert_eq!(out.all_text(), vec!["保留文本"]);
        assert_eq!(out.qr, vec!["https://example.com"]);
        assert_eq!(state.release_heavy_caches_for_tray(), 0);
    }
}
