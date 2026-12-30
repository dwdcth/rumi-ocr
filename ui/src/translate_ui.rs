//! translate_ui —— 翻译页（CPUI 0.4.3 + UiBus）。
//!
//! 保留原 Dioxus 版全部纯函数、词条 key 与单测，全面改用 CPUI 即时模式组件、
//! `cpui::FileDialog`（零 rfd/GTK）与 [`crate::bus::UiBus`] 后台线程通信。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use cpui::{FileDialog, IconName, Ui};
use rumi_translate::download::{self, CatalogEntry, Mirrors};
use rumi_translate::engine::InstalledInfo;
use rumi_translate::{Engine, docmt, glossary, lang, registry};

use crate::bus::{AppMsg, UiBus};
use crate::i18n;
use crate::settings::{self, TranslateSettings};

/// 翻译页共享预填结构（OCR 结果跳转 / auto_ocr 联动）。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TranslatePrefill {
    pub text: String,
    pub run: bool,
}

/// 词条 key（保持与 i18n JSON 逐字一致）。
pub(crate) mod tr {
    pub const NAV: &str = "translate.nav";
    pub const TITLE: &str = "translate.title";
    pub const RUN: &str = "translate.run";
    pub const RUNNING: &str = "translate.running";
    pub const FROM: &str = "translate.from";
    pub const FROM_AUTO: &str = "translate.from_auto";
    pub const TO: &str = "translate.to";
    pub const SWAP: &str = "translate.swap";
    pub const COPY: &str = "translate.copy";
    pub const SOURCE_PH: &str = "translate.source_ph";
    pub const RESULT_PH: &str = "translate.result_ph";
    pub const ENGINE: &str = "translate.engine";
    pub const ENGINE_OFFLINE: &str = "translate.engine.offline";
    pub const ENGINE_GOOGLE: &str = "translate.engine.google";
    pub const ENGINE_MICROSOFT: &str = "translate.engine.microsoft";
    pub const ENGINE_DEEPL: &str = "translate.engine.deepl";
    pub const ENGINE_DEEPLX: &str = "translate.engine.deeplx";
    pub const ENGINE_OPENAI: &str = "translate.engine.openai";
    pub const NEED_CONFIG: &str = "translate.need_config";
    pub const GO_SETTINGS: &str = "translate.go_settings";
    pub const MODELS: &str = "translate.models";
    pub const MODELS_INSTALLED: &str = "translate.models.installed";
    pub const MODELS_DOWNLOAD: &str = "translate.models.download";
    pub const MODELS_IMPORT: &str = "translate.models.import";
    pub const MODELS_DOWNLOADING: &str = "translate.models.downloading";
    pub const MODELS_FAILED: &str = "translate.models.failed";
    pub const MODELS_DELETE: &str = "translate.models.delete";
    pub const MODELS_DELETING: &str = "translate.models.deleting";
    pub const MODELS_DELETE_FAILED: &str = "translate.models.delete_failed";
    pub const MODELS_NLLB_LABEL: &str = "translate.models.nllb_label";
    pub const MODELS_MORE: &str = "translate.models.more";
    pub const MODELS_FETCHING: &str = "translate.models.fetching";
    pub const MODELS_FETCH_FAILED: &str = "translate.models.fetch_failed";
    pub const MODELS_RETRY: &str = "translate.models.retry";
    pub const MODELS_VERSION: &str = "translate.models.version";
    pub const OCR_BUTTON: &str = "translate.ocr_button";
    pub const DOC_BUTTON: &str = "translate.doc_button";
    pub const DOC_RUNNING: &str = "translate.doc_running";
    pub const DOC_PROGRESS: &str = "translate.doc_progress";
    pub const DOC_PROGRESS_CH: &str = "translate.doc_progress_ch";
    pub const DOC_BATCH_DONE: &str = "translate.doc_batch_done";
    pub const DOC_BATCH_FAILED: &str = "translate.doc_batch_failed";
    pub const DOC_DONE: &str = "translate.doc_done";
    pub const DOC_NOTE: &str = "translate.doc_note";
    pub const DOC_FAILED: &str = "translate.doc_failed";
    pub const DOC_FILTER: &str = "translate.doc_filter";
    #[allow(dead_code)]
    pub const SET_SECTION: &str = "settings.translate";
    pub const SET_ENGINE: &str = "settings.translate.engine";
    pub const SET_COMPUTE: &str = "settings.translate.compute";
    pub const SET_COMPUTE_INT8: &str = "settings.translate.compute_int8";
    pub const SET_COMPUTE_FLOAT32: &str = "settings.translate.compute_float32";
    pub const SET_LAYOUT: &str = "settings.translate.layout";
    pub const SET_LAYOUT_INLINE: &str = "settings.translate.layout_inline";
    pub const SET_LAYOUT_PAGE: &str = "settings.translate.layout_page";
    pub const SET_LAYOUT_ONLY: &str = "settings.translate.layout_only";
    pub const SET_POLISH: &str = "settings.translate.polish";
    pub const SET_AUTO_OCR: &str = "settings.translate.auto_ocr";
    pub const SET_DEEPL_KEY: &str = "settings.translate.deepl_key";
    pub const SET_DEEPL_PRO: &str = "settings.translate.deepl_pro";
    pub const SET_DEEPLX_URL: &str = "settings.translate.deeplx_url";
    pub const SET_OPENAI_BASE: &str = "settings.translate.openai_base";
    pub const SET_OPENAI_KEY: &str = "settings.translate.openai_key";
    pub const SET_OPENAI_MODEL: &str = "settings.translate.openai_model";
    pub const SET_MIRROR: &str = "settings.translate.mirror";
    pub const SET_MIRROR_ARGOS: &str = "settings.translate.mirror_argos";
    pub const SET_MIRROR_HF: &str = "settings.translate.mirror_hf";
    pub const SET_MIRROR_GITHUB: &str = "settings.translate.mirror_github";
    pub const SET_MIRROR_PH: &str = "settings.translate.mirror_ph";
    pub const SET_GLOSSARY: &str = "settings.translate.glossary";
    pub const SET_GLOSSARY_PH: &str = "settings.translate.glossary_ph";
    #[allow(dead_code)]
    pub const THREAD_LOST: &str = "translate.thread_lost";
    #[allow(dead_code)]
    pub const MODELS_THREAD_LOST: &str = "translate.models.thread_lost";
}

/// 镜像设置 → 下载器 `Mirrors`（空串保留默认顺序；非空仅用该项）。
pub(crate) fn mirrors_from_settings(s: &TranslateSettings) -> Mirrors {
    let mut m = Mirrors::default();
    if !s.mirror_argos.is_empty() {
        m.argos_base = s.mirror_argos.trim_end_matches('/').into();
    }
    if !s.mirror_hf.is_empty() {
        m.hf_hosts = vec![s.mirror_hf.clone()];
    }
    if !s.mirror_github.is_empty() {
        m.github_prefixes = vec![s.mirror_github.trim_end_matches('/').into()];
    }
    m
}

// ── 纯函数层 ──────────────────────────────────────────────────────────────────

pub(crate) fn engine_enabled(st: &TranslateSettings, key: &str) -> bool {
    match key {
        "offline" | "google" | "microsoft" => true,
        "deepl" => !st.deepl_api_key.is_empty(),
        "deeplx" => !st.deeplx_url.is_empty(),
        "openai" => !st.openai_base_url.is_empty(),
        _ => false,
    }
}

pub(crate) fn engine_label(key: &str, st: &TranslateSettings, lang_code: &str) -> String {
    let base = match key {
        "google" => i18n::ts(lang_code, tr::ENGINE_GOOGLE),
        "microsoft" => i18n::ts(lang_code, tr::ENGINE_MICROSOFT),
        "deepl" => i18n::ts(lang_code, tr::ENGINE_DEEPL),
        "deeplx" => i18n::ts(lang_code, tr::ENGINE_DEEPLX),
        "openai" => i18n::ts(lang_code, tr::ENGINE_OPENAI),
        _ => i18n::ts(lang_code, tr::ENGINE_OFFLINE),
    };
    if engine_enabled(st, key) {
        base.to_string()
    } else {
        format!("{base}{}", i18n::ts(lang_code, tr::NEED_CONFIG))
    }
}

pub(crate) fn engine_from_settings(st: &TranslateSettings) -> Engine {
    match st.engine.as_str() {
        "google" => Engine::Google,
        "microsoft" => Engine::Microsoft,
        "deepl" => Engine::DeepL {
            api_key: st.deepl_api_key.clone(),
            pro: st.deepl_pro,
        },
        "deeplx" => Engine::DeepLX {
            url: st.deeplx_url.clone(),
        },
        "openai" => Engine::OpenAI {
            base_url: st.openai_base_url.clone(),
            api_key: st.openai_api_key.clone(),
            model: st.openai_model.clone(),
            glossary: glossary::Glossary::parse(&st.glossary)
                .terms
                .into_iter()
                .map(|t| (t.src, t.dst))
                .collect(),
        },
        _ => Engine::Offline,
    }
}

#[allow(dead_code)]
pub(crate) fn take_prefill(p: &mut TranslatePrefill) -> Option<(String, bool)> {
    if p.text.is_empty() {
        return None;
    }
    let out = Some((std::mem::take(&mut p.text), p.run));
    p.run = false;
    out
}

pub(crate) fn doc_strategy_from_layout(layout: &str) -> docmt::BiStrategy {
    match layout {
        "page" => docmt::BiStrategy::PageAlt,
        "only" => docmt::BiStrategy::Only,
        _ => docmt::BiStrategy::Inline,
    }
}

pub(crate) fn default_doc_out(input: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .unwrap_or_else(|| input.file_name().unwrap_or_default());
    input.with_file_name(format!("{}.bilingual.md", stem.to_string_lossy()))
}

pub(crate) fn doc_filter_extensions() -> &'static [&'static str] {
    &["pdf", "docx", "epub", "txt", "md", "html", "csv", "rtf", "srt"]
}

pub(crate) fn normalized_or(saved: &str, def: &str) -> String {
    let v = lang::normalize(saved);
    if lang::UI_LANGS.contains(&v.as_str()) || lang::UI_LANGS_MORE.contains(&v.as_str()) {
        v
    } else {
        def.to_string()
    }
}

pub(crate) fn doc_batch_summary(
    done_tmpl: &str,
    failed_tmpl: &str,
    ok: usize,
    total: usize,
    failed: &[String],
) -> String {
    let mut s = done_tmpl
        .replace("{p1}", &ok.to_string())
        .replace("{p2}", &total.to_string());
    if !failed.is_empty() {
        s += &failed_tmpl.replace("{p}", &failed.join(", "));
    }
    s
}

pub(crate) fn doc_ocr_engine() -> Arc<rumi_ocr::RumiOcrAdapter> {
    Arc::new(rumi_ocr::RumiOcrAdapter::new(rumi_ocr::OcrEngine::global()))
}

pub(crate) fn installed_key_for(installed: &[InstalledInfo], spec: &registry::ModelSpec) -> String {
    if installed.iter().any(|i| i.key == spec.key) {
        return spec.key.to_string();
    }
    installed
        .iter()
        .find(|i| i.from == spec.from && i.to == spec.to)
        .map(|i| i.key.clone())
        .unwrap_or_else(|| spec.key.to_string())
}

pub(crate) fn mb_of(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

#[derive(Debug)]
pub enum DocOutcome {
    Done(docmt::DocStats, PathBuf),
    BatchDone {
        ok: usize,
        total: usize,
        failed: Vec<String>,
    },
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ModelErrKind {
    Download,
    Import,
    Delete,
}

#[derive(Debug, Clone)]
enum CatalogState {
    NotFetched,
    Fetching,
    Loaded(Vec<CatalogEntry>),
    Failed(String),
}

struct CatalogRowView {
    entry: CatalogEntry,
    label: String,
    version: String,
    installed: bool,
    version_text: String,
    busy: bool,
    has_prog: bool,
    pct: u64,
    prog_text: String,
    err: String,
}

fn catalog_rows(entries: &[CatalogEntry], installed: &[InstalledInfo]) -> Vec<CatalogRowView> {
    entries
        .iter()
        .map(|e| CatalogRowView {
            entry: e.clone(),
            label: format!("{}→{}", lang::display(&e.from), lang::display(&e.to)),
            version: e.version.clone(),
            installed: installed.iter().any(|i| i.key == e.key),
            version_text: String::new(),
            busy: false,
            has_prog: false,
            pct: 0,
            prog_text: String::new(),
            err: String::new(),
        })
        .collect()
}

/// 翻译页常驻状态（跨 tab 切换保留输入、译文、已装语言包清单与下载进度）。
pub struct TranslateState {
    pub from_sel: String,
    pub to_sel: String,
    pub engine_sel: String,
    pub doc_layout: String,
    pub source: String,
    pub result: String,
    pub result_err: Option<String>,
    pub highlight_key: Option<String>,
    pub elapsed: String,
    pub copied_ok: bool,
    pub running: bool,

    pub doc_running: bool,
    pub doc_prog: Option<(usize, usize, Option<String>)>,
    pub doc_status: String,
    pub doc_err: Option<String>,
    pending_single_doc: Option<PathBuf>,
    open_save_dialog: Option<(String, Option<PathBuf>)>,

    pub installed: Vec<InstalledInfo>,
    installed_loaded: bool,
    pub busy_key: Option<String>,
    pub prog: Option<(String, u64, Option<u64>)>,
    model_err: Option<(String, String, ModelErrKind)>,
    pub deleting: Option<String>,

    catalog_open: bool,
    catalog: CatalogState,
    catalog_rev: u64,
    installed_rev: u64,
    catalog_cache: Option<(u64, u64, Vec<CatalogRowView>)>,
    opts_cache_key: Option<(String, bool, bool, bool)>,
    from_opts: Vec<(String, String)>,
    to_opts: Vec<(String, String)>,
    engine_opts: Vec<(String, String)>,
    layout_opts: Vec<(String, String)>,
    src_chars: usize,
    res_chars: usize,
    tr_settings: TranslateSettings,
}

impl TranslateState {
    pub fn from_settings(st: &TranslateSettings) -> Self {
        let from_sel = if st.last_from.trim().eq_ignore_ascii_case("auto") {
            "auto".to_string()
        } else {
            normalized_or(&st.last_from, "en")
        };
        let to_sel = normalized_or(&st.last_to, "zh");
        Self {
            from_sel,
            to_sel,
            engine_sel: st.engine.clone(),
            doc_layout: st.doc_layout.clone(),
            source: String::new(),
            result: String::new(),
            result_err: None,
            highlight_key: None,
            elapsed: String::new(),
            copied_ok: false,
            running: false,
            doc_running: false,
            doc_prog: None,
            doc_status: String::new(),
            doc_err: None,
            pending_single_doc: None,
            open_save_dialog: None,
            installed: Vec::new(),
            installed_loaded: false,
            busy_key: None,
            prog: None,
            model_err: None,
            deleting: None,
            catalog_open: false,
            catalog: CatalogState::NotFetched,
            catalog_rev: 0,
            installed_rev: 0,
            catalog_cache: None,
            opts_cache_key: None,
            from_opts: Vec::new(),
            to_opts: Vec::new(),
            engine_opts: Vec::new(),
            layout_opts: Vec::new(),
            src_chars: 0,
            res_chars: 0,
            tr_settings: st.clone(),
        }
    }

    pub fn recount_source(&mut self) {
        self.src_chars = self.source.chars().count();
    }

    pub fn recount_result(&mut self) {
        self.res_chars = self.result.chars().count();
    }

    fn ensure_option_caches(&mut self, lang_code: &str) {
        let key = (
            lang_code.to_string(),
            engine_enabled(&self.tr_settings, "deepl"),
            engine_enabled(&self.tr_settings, "deeplx"),
            engine_enabled(&self.tr_settings, "openai"),
        );
        if self.opts_cache_key.as_ref() == Some(&key) {
            return;
        }
        let t = |k: &'static str| i18n::ts(lang_code, k);
        let mut from_opts =
            Vec::with_capacity(1 + lang::UI_LANGS.len() + lang::UI_LANGS_MORE.len());
        from_opts.push(("auto".to_string(), t(tr::FROM_AUTO).to_string()));
        let mut to_opts = Vec::with_capacity(lang::UI_LANGS.len() + lang::UI_LANGS_MORE.len());
        for &code in lang::UI_LANGS.iter().chain(lang::UI_LANGS_MORE.iter()) {
            let item = (code.to_string(), lang::display(code));
            from_opts.push(item.clone());
            to_opts.push(item);
        }
        let engine_opts = ["offline", "google", "microsoft", "deepl", "deeplx", "openai"]
            .into_iter()
            .map(|k| (k.to_string(), engine_label(k, &self.tr_settings, lang_code)))
            .collect();
        let layout_opts = vec![
            ("inline".into(), t(tr::SET_LAYOUT_INLINE).to_string()),
            ("page".into(), t(tr::SET_LAYOUT_PAGE).to_string()),
            ("only".into(), t(tr::SET_LAYOUT_ONLY).to_string()),
        ];
        self.from_opts = from_opts;
        self.to_opts = to_opts;
        self.engine_opts = engine_opts;
        self.layout_opts = layout_opts;
        self.opts_cache_key = Some(key);
    }

    pub fn sync_from_settings(&mut self, st: &TranslateSettings) {
        self.engine_sel = st.engine.clone();
        self.doc_layout = st.doc_layout.clone();
        self.tr_settings = st.clone();
    }

    pub fn set_installed(&mut self, list: Vec<InstalledInfo>) {
        self.installed = list;
        self.installed_rev = self.installed_rev.wrapping_add(1);
        self.catalog_cache = None;
    }

    /// 清理关窗后无需常驻的翻译页 UI 派生缓存（保留输入、译文与已装列表）。
    pub fn clear_ui_caches(&mut self) {
        self.catalog_cache = None;
        self.opts_cache_key = None;
        self.from_opts.clear();
        self.to_opts.clear();
        self.engine_opts.clear();
        self.layout_opts.clear();
    }

    pub fn request_refresh_if_needed(&mut self, bus: &UiBus) {
        if !self.installed_loaded {
            self.installed_loaded = true;
            Self::spawn_refresh_installed(bus);
        }
    }

    pub fn spawn_refresh_installed(bus: &UiBus) {
        bus.spawn(|bus| {
            let list = rumi_translate::engine::shared().installed();
            bus.send(AppMsg::TranslateModelsRefreshed(list));
        });
    }

    pub fn prefill_and_maybe_run(&mut self, text: String, run: bool, bus: Option<&UiBus>) {
        self.source = text;
        self.recount_source();
        self.copied_ok = false;
        if run && let Some(bus) = bus {
            self.start_translate(bus);
        }
    }

    pub fn start_translate(&mut self, bus: &UiBus) {
        if self.running || self.from_sel == "auto" || self.source.trim().is_empty() {
            return;
        }
        let st = settings::get().translate;
        let from = self.from_sel.clone();
        let to = self.to_sel.clone();
        let text = self.source.clone();
        let engine = engine_from_settings(&st);
        let polish = st.polish;

        self.running = true;
        self.result_err = None;
        self.highlight_key = None;
        self.elapsed.clear();
        self.copied_ok = false;

        bus.spawn(move |bus| {
            let t0 = Instant::now();
            let res = rumi_translate::translate(&[text], &from, &to, &engine, polish)
                .map(|mut outs| outs.pop().unwrap_or_default());
            bus.send(AppMsg::TranslateDone {
                from,
                to,
                result: res,
                secs: t0.elapsed().as_secs_f64(),
            });
        });
    }

    pub fn on_translate_done(
        &mut self,
        from: String,
        to: String,
        result: Result<String, String>,
        secs: f64,
    ) {
        self.running = false;
        match result {
            Ok(out) => {
                self.result = out;
                self.recount_result();
                self.elapsed = format!("{secs:.1} s");
            }
            Err(e) => {
                if e.contains("语言包未安装") {
                    self.highlight_key = Some(format!(
                        "{}_{}",
                        lang::normalize(&from),
                        lang::normalize(&to)
                    ));
                }
                self.result_err = Some(e);
            }
        }
    }

    fn start_doc_single(&mut self, input: PathBuf, output: PathBuf, bus: &UiBus) {
        if self.running {
            return;
        }
        let st = settings::get().translate;
        let from = self.from_sel.clone();
        let to = self.to_sel.clone();
        let engine = engine_from_settings(&st);
        self.running = true;
        self.doc_running = true;
        self.doc_prog = None;
        self.doc_status.clear();
        self.doc_err = None;

        bus.spawn(move |bus| {
            let pbus = bus.clone();
            let opts = docmt::DocTranslateOptions {
                engine,
                from,
                to,
                strategy: doc_strategy_from_layout(&st.doc_layout),
                polish: st.polish,
                min_chars: 2,
                use_cache: true,
                glossary: glossary::Glossary::parse(&st.glossary),
                ocr_engine: Some(doc_ocr_engine()),
                on_progress: Some(Arc::new(move |done, total, chapter| {
                    pbus.send(AppMsg::TranslateDocProgress {
                        done,
                        total,
                        chapter: chapter.map(str::to_string),
                    });
                })),
            };
            let outcome = match docmt::translate_document(&input, &output, &opts) {
                Ok(stats) => DocOutcome::Done(stats, output),
                Err(e) => DocOutcome::Failed(e),
            };
            bus.send(AppMsg::TranslateDocDone(outcome));
        });
    }

    fn start_doc_batch(&mut self, inputs: Vec<PathBuf>, bus: &UiBus) {
        if self.running || inputs.is_empty() {
            return;
        }
        let st = settings::get().translate;
        let from = self.from_sel.clone();
        let to = self.to_sel.clone();
        let engine = engine_from_settings(&st);
        self.running = true;
        self.doc_running = true;
        self.doc_prog = None;
        self.doc_status.clear();
        self.doc_err = None;

        bus.spawn(move |bus| {
            let pbus = bus.clone();
            let opts = docmt::DocTranslateOptions {
                engine,
                from,
                to,
                strategy: doc_strategy_from_layout(&st.doc_layout),
                polish: st.polish,
                min_chars: 2,
                use_cache: true,
                glossary: glossary::Glossary::parse(&st.glossary),
                ocr_engine: Some(doc_ocr_engine()),
                on_progress: Some(Arc::new(move |done, total, chapter| {
                    pbus.send(AppMsg::TranslateDocProgress {
                        done,
                        total,
                        chapter: chapter.map(str::to_string),
                    });
                })),
            };
            let total = inputs.len();
            let mut ok = 0usize;
            let mut failed = Vec::new();
            for input in &inputs {
                let out = default_doc_out(input);
                match docmt::translate_document(input, &out, &opts) {
                    Ok(_) => ok += 1,
                    Err(_) => failed.push(
                        input
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| input.display().to_string()),
                    ),
                }
            }
            bus.send(AppMsg::TranslateDocDone(DocOutcome::BatchDone {
                ok,
                total,
                failed,
            }));
        });
    }

    pub fn on_doc_done(&mut self, outcome: DocOutcome) {
        self.doc_prog = None;
        self.running = false;
        self.doc_running = false;
        match outcome {
            DocOutcome::Done(stats, out) => {
                let name = out
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut msg = i18n::tt(tr::DOC_DONE)
                    .replace("{p1}", &stats.units.to_string())
                    .replace("{p2}", &format!("{:.1}", stats.elapsed_ms as f64 / 1000.0))
                    .replace("{p3}", &name);
                if let Some(note) = stats.note {
                    msg = format!("{msg}\n{}", i18n::tt(tr::DOC_NOTE).replace("{p}", &note));
                }
                self.doc_status = msg;
            }
            DocOutcome::BatchDone { ok, total, failed } => {
                self.doc_status = doc_batch_summary(
                    i18n::tt(tr::DOC_BATCH_DONE),
                    i18n::tt(tr::DOC_BATCH_FAILED),
                    ok,
                    total,
                    &failed,
                );
            }
            DocOutcome::Failed(e) => {
                self.doc_err = Some(i18n::tt(tr::DOC_FAILED).replace("{p}", &e));
            }
        }
    }

    fn start_download(&mut self, spec: &'static registry::ModelSpec, bus: &UiBus) {
        if self.busy_key.is_some() {
            return;
        }
        let key = spec.key.to_string();
        self.busy_key = Some(key.clone());
        self.prog = None;
        self.model_err = None;
        self.highlight_key = None;

        let st = settings::get().translate;
        let mirrors = mirrors_from_settings(&st);
        let dir = rumi_translate::models_dir();
        bus.spawn(move |bus| {
            let pbus = bus.clone();
            let pkey = key.clone();
            let res = download::install(spec, &dir, &mirrors, &move |p| {
                pbus.send(AppMsg::TranslateDownloadProgress {
                    key: pkey.clone(),
                    downloaded: p.downloaded,
                    total: p.total,
                });
            })
            .map(|_| ());
            bus.send(AppMsg::TranslateDownloadDone { key, result: res });
        });
    }

    fn start_catalog_download(&mut self, entry: CatalogEntry, bus: &UiBus) {
        if self.busy_key.is_some() {
            return;
        }
        let key = entry.key.clone();
        self.busy_key = Some(key.clone());
        self.prog = None;
        self.model_err = None;

        let st = settings::get().translate;
        let mirrors = mirrors_from_settings(&st);
        let dir = rumi_translate::models_dir();
        bus.spawn(move |bus| {
            let pbus = bus.clone();
            let pkey = key.clone();
            let res = download::install_catalog_entry(&entry, &dir, &mirrors, &move |p| {
                pbus.send(AppMsg::TranslateDownloadProgress {
                    key: pkey.clone(),
                    downloaded: p.downloaded,
                    total: p.total,
                });
            })
            .map(|_| ());
            bus.send(AppMsg::TranslateDownloadDone { key, result: res });
        });
    }

    fn start_delete(&mut self, key: String, bus: &UiBus) {
        if self.busy_key.is_some() {
            return;
        }
        self.busy_key = Some(key.clone());
        self.deleting = Some(key.clone());
        self.model_err = None;
        let dir = rumi_translate::models_dir();
        bus.spawn(move |bus| {
            let _ = rumi_translate::engine::shared().unload_key(&key);
            let res = download::remove(&key, &dir).map(|_| ());
            bus.send(AppMsg::TranslateDeleteDone { key, result: res });
        });
    }

    fn start_import_path(&mut self, pkg: PathBuf, bus: &UiBus) {
        if self.busy_key.is_some() {
            return;
        }
        self.busy_key = Some("import".to_string());
        self.model_err = None;
        let dir = rumi_translate::models_dir();
        bus.spawn(move |bus| {
            let res = download::import_argosmodel(&pkg, &dir)
                .map(|p| p.display().to_string());
            bus.send(AppMsg::TranslateImportDone(res));
        });
    }

    fn start_fetch_catalog(&mut self, bus: &UiBus) {
        if matches!(self.catalog, CatalogState::Fetching) {
            return;
        }
        self.catalog = CatalogState::Fetching;
        let st = settings::get().translate;
        let mirrors = mirrors_from_settings(&st);
        bus.spawn(move |bus| {
            let res = download::fetch_catalog(&mirrors);
            bus.send(AppMsg::TranslateCatalogFetched(res));
        });
    }

    pub fn on_download_done(&mut self, key: String, result: Result<(), String>, bus: &UiBus) {
        self.prog = None;
        self.busy_key = None;
        match result {
            Ok(()) => Self::spawn_refresh_installed(bus),
            Err(e) => self.model_err = Some((key, e, ModelErrKind::Download)),
        }
    }

    pub fn on_delete_done(&mut self, key: String, result: Result<(), String>, bus: &UiBus) {
        self.busy_key = None;
        self.deleting = None;
        match result {
            Ok(()) => Self::spawn_refresh_installed(bus),
            Err(e) => self.model_err = Some((key, e, ModelErrKind::Delete)),
        }
    }

    pub fn on_import_done(&mut self, result: Result<String, String>, bus: &UiBus) {
        self.busy_key = None;
        match result {
            Ok(_) => Self::spawn_refresh_installed(bus),
            Err(e) => self.model_err = Some(("import".to_string(), e, ModelErrKind::Import)),
        }
    }

    pub fn on_catalog_fetched(&mut self, result: Result<Vec<CatalogEntry>, String>) {
        self.catalog = match result {
            Ok(list) => CatalogState::Loaded(list),
            Err(e) => CatalogState::Failed(e),
        };
        self.catalog_rev = self.catalog_rev.wrapping_add(1);
        self.catalog_cache = None;
    }
}

/// 在 `App::ui` 顶部无条件轮询翻译页所有原生文件对话框结果，防止切页签后丢帧。
pub fn handle_file_dialogs(ui: &mut Ui<'_>, st: &mut TranslateState, bus: &UiBus) {
    // 消费上一帧触发的「保存单文档」请求
    if let Some((out_name, dir)) = st.open_save_dialog.take() {
        let mut dlg = FileDialog::save_file()
            .file_name(out_name)
            .filter("Markdown (*.md)", &["md"])
            .filter("Word (*.docx)", &["docx"])
            .filter("EPUB (*.epub)", &["epub"]);
        if let Some(d) = dir {
            dlg = dlg.directory(d);
        }
        ui.show_file_dialog("tr-doc-save", dlg);
    }

    // 消费文档选择对话框
    if let Some(paths) = ui.file_dialog_result("tr-doc-open") {
        let inputs: Vec<PathBuf> = paths.to_vec();
        if inputs.len() == 1 {
            let input = inputs[0].clone();
            let out_name = default_doc_out(&input)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "translation.bilingual.md".to_string());
            let dir = input.parent().map(Path::to_path_buf);
            st.pending_single_doc = Some(input);
            st.open_save_dialog = Some((out_name, dir));
        } else if inputs.len() > 1 {
            st.start_doc_batch(inputs, bus);
        }
    }

    if let Some(paths) = ui.file_dialog_result("tr-doc-save")
        && let Some(out) = paths.first()
        && let Some(input) = st.pending_single_doc.take()
    {
        st.start_doc_single(input, out.clone(), bus);
    }

    if let Some(paths) = ui.file_dialog_result("tr-model-import")
        && let Some(pkg) = paths.first()
    {
        st.start_import_path(pkg.clone(), bus);
    }
}

/// 渲染 CPUI 翻译页。返回 `true` 表示用户点击了「去设置」。
pub fn draw_translate_page(
    ui: &mut Ui<'_>,
    st: &mut TranslateState,
    lang_code: &str,
    bus: &UiBus,
) -> bool {
    let mut goto_settings = false;
    let t = |k: &'static str| i18n::ts(lang_code, k);

    // 消费拖拽进窗口的文档文件
    let dropped: Vec<PathBuf> = ui.dropped_files().to_vec();
    if !dropped.is_empty() && !st.running {
        let valid_docs: Vec<PathBuf> = dropped
            .into_iter()
            .filter(|p| {
                p.is_file()
                    && p.extension().is_some_and(|ext| {
                        doc_filter_extensions()
                            .iter()
                            .any(|x| ext.eq_ignore_ascii_case(x))
                    })
            })
            .collect();
        if valid_docs.is_empty() {
            st.doc_err = Some(t(i18n::k::TR_DROP_BAD_EXT).to_string());
        } else if valid_docs.len() == 1 {
            let input = valid_docs[0].clone();
            let out_name = default_doc_out(&input)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "translation.bilingual.md".to_string());
            let dir = input.parent().map(Path::to_path_buf);
            st.pending_single_doc = Some(input);
            st.open_save_dialog = Some((out_name, dir));
        } else {
            st.start_doc_batch(valid_docs, bus);
        }
    }

    let need_cfg = !engine_enabled(&st.tr_settings, &st.engine_sel);
    st.ensure_option_caches(lang_code);

    ui.column().w_fill().gap(12).children(|ui| {
        ui.title(t(tr::TITLE));

        // 翻译主卡片
        ui.card().w_fill().p(14).gap(10).children(|ui| {
            // 工具行：源 ⇄ 目标 + 引擎 + 布局 + 文档 + 翻译
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text(t(tr::FROM)).text_sm().muted();
                if ui.select(&mut st.from_sel, &st.from_opts).w(130).changed() {
                    let v = st.from_sel.clone();
                    let _ = settings::update(move |s| {
                        s.translate.last_from = v;
                        Ok(())
                    });
                }

                if ui
                    .button("")
                    .icon(IconName::ArrowLeftRight)
                    .icon_only()
                    .small()
                    .outline()
                    .tooltip(t(tr::SWAP))
                    .disabled(st.from_sel == "auto")
                    .clicked()
                {
                    let (f0, t0) = (st.from_sel.clone(), st.to_sel.clone());
                    st.from_sel = t0.clone();
                    st.to_sel = f0.clone();
                    std::mem::swap(&mut st.source, &mut st.result);
                    std::mem::swap(&mut st.src_chars, &mut st.res_chars);
                    let _ = settings::update(move |s| {
                        s.translate.last_from = t0;
                        s.translate.last_to = f0;
                        Ok(())
                    });
                }

                ui.text(t(tr::TO)).text_sm().muted();
                if ui.select(&mut st.to_sel, &st.to_opts).w(130).changed() {
                    let v = st.to_sel.clone();
                    let _ = settings::update(move |s| {
                        s.translate.last_to = v;
                        Ok(())
                    });
                }

                ui.spacer();
                ui.text(t(tr::ENGINE)).text_sm().muted();
                if ui.select(&mut st.engine_sel, &st.engine_opts).w(200).changed() {
                    let v = st.engine_sel.clone();
                    let _ = settings::update(move |s| {
                        s.translate.engine = v;
                        Ok(())
                    });
                }
                if need_cfg
                    && ui.button(t(tr::GO_SETTINGS)).small().outline().clicked()
                {
                    goto_settings = true;
                }
            });

            // 动作行：文档布局 + 翻译文档 + 文本翻译
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text(t(tr::SET_LAYOUT)).text_sm().muted();
                if ui
                    .select(&mut st.doc_layout, &st.layout_opts)
                    .w(270)
                    .disabled(st.running)
                    .changed()
                {
                    let v = st.doc_layout.clone();
                    let _ = settings::update(move |s| {
                        s.translate.doc_layout = v;
                        Ok(())
                    });
                }
                if ui
                    .button(if st.doc_running {
                        t(tr::DOC_RUNNING)
                    } else {
                        t(tr::DOC_BUTTON)
                    })
                    .icon(IconName::FileText)
                    .small()
                    .outline()
                    .disabled(st.running)
                    .clicked()
                {
                    ui.show_file_dialog(
                        "tr-doc-open",
                        FileDialog::open_files().filter(t(tr::DOC_FILTER), doc_filter_extensions()),
                    );
                }

                ui.spacer();
                let can_run = !st.running && st.from_sel != "auto" && !st.source.trim().is_empty();
                let run_shortcut = can_run && ui.shortcut_pressed(cpui::Shortcut::command(cpui::Key::Enter));
                if ui
                    .button(if st.running && !st.doc_running {
                        t(tr::RUNNING)
                    } else {
                        t(tr::RUN)
                    })
                    .primary()
                    .disabled(!can_run)
                    .tooltip(crate::enter_shortcut_label())
                    .clicked()
                    || run_shortcut
                {
                    st.start_translate(bus);
                }
            });

            // 文档翻译进度 / 状态 / 错误
            if st.doc_running {
                let frac = st
                    .doc_prog
                    .as_ref()
                    .map(|(done, total, _)| (*done as f64) / ((*total).max(1) as f64));
                ui.progress(frac).w_fill();
                let prog_text = match &st.doc_prog {
                    Some((done, total, Some(ch))) => i18n::ts(lang_code, tr::DOC_PROGRESS_CH)
                        .replace("{p}", ch)
                        .replace("{p1}", &done.to_string())
                        .replace("{p2}", &total.to_string()),
                    Some((done, total, None)) => i18n::ts(lang_code, tr::DOC_PROGRESS)
                        .replace("{p1}", &done.to_string())
                        .replace("{p2}", &total.to_string()),
                    None => t(tr::DOC_RUNNING).to_string(),
                };
                ui.text(prog_text).text_sm().muted();
            } else if let Some(err) = &st.doc_err {
                let danger = ui.theme().danger;
                ui.text(err.clone()).text_sm().text_color(danger);
            } else if !st.doc_status.is_empty() {
                ui.text(st.doc_status.clone()).text_sm().muted();
            }

            // 宽屏双栏对照，窄屏上下堆叠
            let side_by_side = ui.window_size().0 >= 920.0;
            let text_rows = if side_by_side { 11 } else { 7 };
            let src_chars = st.src_chars;
            let res_chars = st.res_chars;
            let mut copy_clicked = false;
            let mut paste_clicked = false;
            let mut clear_clicked = false;
            let mut source_changed = false;
            let copy_shortcut = !st.result.is_empty()
                && ui.shortcut_pressed(cpui::Shortcut::command('c').shift());

            let draw_source = |ui: &mut Ui<'_>,
                               source: &mut String,
                               paste_clicked: &mut bool,
                               clear_clicked: &mut bool,
                               source_changed: &mut bool| {
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(t(i18n::k::TR_SOURCE_LABEL))
                            .text_sm()
                            .font_semibold();
                        ui.text(i18n::fill(t(i18n::k::TR_CHAR_COUNT), src_chars))
                            .text_sm()
                            .muted();
                        ui.spacer();
                        if ui
                            .button(t(i18n::k::TR_PASTE))
                            .icon(IconName::Clipboard)
                            .small()
                            .outline()
                            .clicked()
                        {
                            *paste_clicked = true;
                        }
                        if ui
                            .button(t(i18n::k::TR_CLEAR))
                            .icon(IconName::Eraser)
                            .small()
                            .ghost()
                            .disabled(source.is_empty())
                            .clicked()
                        {
                            *clear_clicked = true;
                        }
                    });
                    if ui
                        .textarea(source)
                        .placeholder(t(tr::SOURCE_PH))
                        .multiline(text_rows)
                        .w_fill()
                        .changed()
                    {
                        *source_changed = true;
                    }
                });
            };

            let draw_result = |ui: &mut Ui<'_>,
                               result: &mut String,
                               copied_ok: bool,
                               elapsed: &str,
                               copy_clicked: &mut bool| {
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(t(i18n::k::TR_RESULT_LABEL))
                            .text_sm()
                            .font_semibold();
                        if res_chars > 0 {
                            ui.text(i18n::fill(t(i18n::k::TR_CHAR_COUNT), res_chars))
                                .text_sm()
                                .muted();
                        }
                        ui.spacer();
                        if copied_ok {
                            ui.badge(t(i18n::k::BTN_COPIED)).success();
                        }
                        if !elapsed.is_empty() {
                            ui.text(elapsed).text_sm().muted();
                        }
                        if ui
                            .button(t(tr::COPY))
                            .icon(IconName::Copy)
                            .small()
                            .outline()
                            .disabled(result.is_empty())
                            .tooltip(crate::shift_shortcut_label("C"))
                            .clicked()
                        {
                            *copy_clicked = true;
                        }
                    });
                    ui.textarea(result)
                        .read_only()
                        .placeholder(t(tr::RESULT_PH))
                        .multiline(text_rows)
                        .w_fill();
                });
            };

            if side_by_side {
                ui.row().w_fill().gap(12).children(|ui| {
                    draw_source(
                        ui,
                        &mut st.source,
                        &mut paste_clicked,
                        &mut clear_clicked,
                        &mut source_changed,
                    );
                    draw_result(
                        ui,
                        &mut st.result,
                        st.copied_ok,
                        &st.elapsed,
                        &mut copy_clicked,
                    );
                });
            } else {
                draw_source(
                    ui,
                    &mut st.source,
                    &mut paste_clicked,
                    &mut clear_clicked,
                    &mut source_changed,
                );
                draw_result(
                    ui,
                    &mut st.result,
                    st.copied_ok,
                    &st.elapsed,
                    &mut copy_clicked,
                );
            }

            if source_changed {
                st.recount_source();
            }
            if paste_clicked
                && let Some(txt) = ui.clipboard_text().or_else(|| {
                    crate::clipboard().ok().and_then(|mut c| c.get_text().ok())
                }) {
                    st.source = txt;
                    st.recount_source();
                    st.result_err = None;
                    st.copied_ok = false;
                }
            if clear_clicked {
                st.source.clear();
                st.result.clear();
                st.src_chars = 0;
                st.res_chars = 0;
                st.elapsed.clear();
                st.result_err = None;
                st.copied_ok = false;
                ui.toast(t(i18n::k::TOAST_CLEARED)).primary();
            }
            if copy_clicked || copy_shortcut {
                match crate::copy_text(&st.result) {
                    Ok(()) => {
                        st.copied_ok = true;
                        ui.toast(t(i18n::k::TOAST_COPIED)).success();
                    }
                    Err(e) => st.result_err = Some(e),
                }
            }

            if let Some(err) = &st.result_err {
                let danger = ui.theme().danger;
                ui.text(err.clone()).text_sm().text_color(danger);
            }
        });

        // 离线语言包卡片
        let any_busy = st.busy_key.is_some();
        let import_err = st.model_err.as_ref().and_then(|(_, e, k)| {
            matches!(k, ModelErrKind::Import)
                .then(|| i18n::ts(lang_code, tr::MODELS_FAILED).replace("{p}", e))
        });

        ui.card().w_fill().p(14).gap(10).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.heading(t(tr::MODELS));
                ui.spacer();
                if let Some(e) = import_err {
                    let danger = ui.theme().danger;
                    ui.text(e).text_sm().text_color(danger);
                }
                if ui
                    .button(t(tr::MODELS_MORE))
                    .small()
                    .outline()
                    .clicked()
                {
                    st.catalog_open = !st.catalog_open;
                    if st.catalog_open && matches!(st.catalog, CatalogState::NotFetched) {
                        st.start_fetch_catalog(bus);
                    }
                }
                if ui
                    .button(t(tr::MODELS_IMPORT))
                    .icon(IconName::UploadLine)
                    .small()
                    .outline()
                    .disabled(any_busy)
                    .clicked()
                {
                    ui.show_file_dialog(
                        "tr-model-import",
                        FileDialog::open_file().filter(t(i18n::k::TR_FILTER_ARGOS), &["argosmodel"]),
                    );
                }
            });

            // 内置语言包列表
            for spec in registry::MODELS {
                let is_installed = st
                    .installed
                    .iter()
                    .any(|i| i.from == spec.from && i.to == spec.to);
                let label = if matches!(spec.kind, registry::ModelKind::Nllb) {
                    t(tr::MODELS_NLLB_LABEL).to_string()
                } else {
                    format!("{}→{}", lang::display(spec.from), lang::display(spec.to))
                };
                let is_deleting = st.deleting.as_deref() == Some(spec.key);
                let is_busy = st.busy_key.as_deref() == Some(spec.key);
                let is_hl = st.highlight_key.as_deref() == Some(spec.key);
                let prog_info = st.prog.as_ref().filter(|(k, _, _)| k == spec.key).cloned();
                let row_err = st.model_err.as_ref().and_then(|(k, e, kind)| {
                    (k == spec.key).then(|| {
                        let tmpl = if matches!(kind, ModelErrKind::Delete) {
                            tr::MODELS_DELETE_FAILED
                        } else {
                            tr::MODELS_FAILED
                        };
                        i18n::ts(lang_code, tmpl).replace("{p}", e)
                    })
                });

                ui.key(("tr-model", spec.key), |ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        let danger = ui.theme().danger;
                        if is_hl {
                            ui.text(label).font_semibold().text_color(danger);
                        } else {
                            ui.text(label).font_semibold();
                        }
                        ui.text(format!("{} MB", spec.size_mb)).text_sm().muted();
                        ui.spacer();
                        if is_installed {
                            if is_deleting {
                                let danger = ui.theme().danger;
                                ui.text(t(tr::MODELS_DELETING)).text_sm().text_color(danger);
                            } else {
                                ui.badge(t(tr::MODELS_INSTALLED)).success();
                                if ui
                                    .button(t(tr::MODELS_DELETE))
                                    .icon(IconName::Trash)
                                    .small()
                                    .outline()
                                    .disabled(any_busy)
                                    .clicked()
                                {
                                    let real_key = installed_key_for(&st.installed, spec);
                                    st.start_delete(real_key, bus);
                                }
                            }
                        } else if is_busy && let Some((_, d, total)) = prog_info {
                            if let Some(tot) = total.filter(|&x| x > 0) {
                                let frac = (d.min(tot) as f64) / (tot as f64);
                                ui.progress(frac).w(140);
                                let txt = i18n::ts(lang_code, tr::MODELS_DOWNLOADING)
                                    .replace("{p1}", &mb_of(d).to_string())
                                    .replace("{p2}", &mb_of(tot).to_string());
                                ui.text(txt).text_sm().muted();
                            } else {
                                ui.progress(None::<f64>).w(110);
                                ui.text(format!("{} MB", mb_of(d))).text_sm().muted();
                            }
                        } else if ui
                            .button(t(tr::MODELS_DOWNLOAD))
                            .icon(IconName::Download)
                            .small()
                            .outline()
                            .disabled(any_busy)
                            .clicked()
                        {
                            st.start_download(spec, bus);
                        }
                    });
                    if let Some(err) = row_err {
                        let danger = ui.theme().danger;
                        ui.text(err).text_sm().text_color(danger);
                    }
                });
            }

            // 「更多语言包」官方目录子区
            if st.catalog_open {
                ui.separator();
                enum CatKind<'a> {
                    None,
                    Fetching,
                    Failed(&'a str),
                    Loaded,
                }
                let cat_kind = match &st.catalog {
                    CatalogState::NotFetched => CatKind::None,
                    CatalogState::Fetching => CatKind::Fetching,
                    CatalogState::Failed(e) => CatKind::Failed(e.as_str()),
                    CatalogState::Loaded(_) => CatKind::Loaded,
                };
                match cat_kind {
                    CatKind::None => {}
                    CatKind::Fetching => {
                        ui.text(t(tr::MODELS_FETCHING)).text_sm().muted();
                    }
                    CatKind::Failed(e) => {
                        let err_msg = e.to_string();
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            let danger = ui.theme().danger;
                            ui.text(
                                i18n::ts(lang_code, tr::MODELS_FETCH_FAILED).replace("{p}", &err_msg),
                            )
                            .text_sm()
                            .text_color(danger);
                            if ui.button(t(tr::MODELS_RETRY)).small().outline().clicked() {
                                st.start_fetch_catalog(bus);
                            }
                        });
                    }
                    CatKind::Loaded => {
                        let cache_valid = st.catalog_cache.as_ref().is_some_and(|(cr, ir, _)| {
                            *cr == st.catalog_rev && *ir == st.installed_rev
                        });
                        if !cache_valid
                            && let CatalogState::Loaded(entries) = &st.catalog {
                                let built = catalog_rows(entries, &st.installed);
                                st.catalog_cache =
                                    Some((st.catalog_rev, st.installed_rev, built));
                            }
                        let mut dl_entry: Option<CatalogEntry> = None;
                        if let Some((_, _, rows)) = st.catalog_cache.as_mut() {
                            for r in rows.iter_mut() {
                                r.version_text = i18n::ts(lang_code, tr::MODELS_VERSION)
                                    .replace("{p}", &r.version);
                                r.busy = st.busy_key.as_deref() == Some(r.entry.key.as_str());
                                r.has_prog = false;
                                r.pct = 0;
                                r.prog_text.clear();
                                if let Some((_, d, total)) =
                                    st.prog.as_ref().filter(|(k, _, _)| k == &r.entry.key)
                                {
                                    r.has_prog = true;
                                    if let Some(tot) = total.filter(|&x| x > 0) {
                                        r.pct = (*d).min(tot) * 100 / tot;
                                        r.prog_text = i18n::ts(lang_code, tr::MODELS_DOWNLOADING)
                                            .replace("{p1}", &mb_of(*d).to_string())
                                            .replace("{p2}", &mb_of(tot).to_string());
                                    } else {
                                        r.prog_text = format!("{} MB", mb_of(*d));
                                    }
                                }
                                r.err = st
                                    .model_err
                                    .as_ref()
                                    .and_then(|(k, e, kind)| {
                                        (!matches!(kind, ModelErrKind::Delete) && k == &r.entry.key)
                                            .then(|| {
                                                i18n::ts(lang_code, tr::MODELS_FAILED)
                                                    .replace("{p}", e)
                                            })
                                    })
                                    .unwrap_or_default();
                            }
                            ui.scroll().h(200).w_fill().children(|ui| {
                                ui.column().w_fill().gap(6).children(|ui| {
                                    for r in rows.iter() {
                                        ui.key(("tr-cat", r.entry.key.as_str()), |ui| {
                                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                                ui.text(&r.label).font_semibold();
                                                ui.text(&r.version_text).text_sm().muted();
                                                ui.spacer();
                                                if r.installed {
                                                    ui.badge(t(tr::MODELS_INSTALLED)).success();
                                                } else if r.busy && r.has_prog {
                                                    if r.pct > 0 {
                                                        ui.progress(r.pct as f64 / 100.0).w(120);
                                                    }
                                                    ui.text(&r.prog_text).text_sm().muted();
                                                } else if ui
                                                    .button(t(tr::MODELS_DOWNLOAD))
                                                    .small()
                                                    .outline()
                                                    .disabled(any_busy)
                                                    .clicked()
                                                {
                                                    dl_entry = Some(r.entry.clone());
                                                }
                                            });
                                            if !r.err.is_empty() {
                                                let danger = ui.theme().danger;
                                                ui.text(&r.err).text_sm().text_color(danger);
                                            }
                                        });
                                    }
                                });
                            });
                        }
                        if let Some(entry) = dl_entry {
                            st.start_catalog_download(entry, bus);
                        }
                    }
                }
            }
        });
    });

    goto_settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_enabled_follows_settings() {
        let st = TranslateSettings::default();
        assert!(engine_enabled(&st, "offline"));
        assert!(engine_enabled(&st, "google"));
        assert!(engine_enabled(&st, "microsoft"));
        assert!(!engine_enabled(&st, "deepl"));
        assert!(engine_enabled(&st, "deeplx"));
        assert!(!engine_enabled(&st, "openai"));
        assert!(!engine_enabled(&st, "garbage"));

        let mut s2 = TranslateSettings {
            deepl_api_key: "key".into(),
            openai_base_url: "http://127.0.0.1:8000/v1".into(),
            ..Default::default()
        };
        assert!(engine_enabled(&s2, "deepl"));
        assert!(engine_enabled(&s2, "openai"));
        s2.deeplx_url = String::new();
        assert!(!engine_enabled(&s2, "deeplx"));
    }

    #[test]
    fn engine_label_appends_need_config_suffix() {
        let st = TranslateSettings::default();
        let lang = "zh_CN";
        assert_eq!(
            engine_label("offline", &st, lang),
            i18n::ts(lang, tr::ENGINE_OFFLINE)
        );
        assert_eq!(engine_label("google", &st, lang), "Google");
        assert_eq!(
            engine_label("deepl", &st, lang),
            format!(
                "{}{}",
                i18n::ts(lang, tr::ENGINE_DEEPL),
                i18n::ts(lang, tr::NEED_CONFIG)
            ),
        );
        let mut s2 = st.clone();
        s2.deepl_api_key = "k".into();
        assert_eq!(
            engine_label("deepl", &s2, lang),
            i18n::ts(lang, tr::ENGINE_DEEPL)
        );
    }

    #[test]
    fn engine_from_settings_maps_all_variants() {
        let base = TranslateSettings::default();
        assert!(matches!(engine_from_settings(&base), Engine::Offline));
        let garbage = TranslateSettings {
            engine: "garbage".into(),
            ..Default::default()
        };
        assert!(matches!(engine_from_settings(&garbage), Engine::Offline));
        assert!(matches!(
            engine_from_settings(&TranslateSettings {
                engine: "google".into(),
                ..Default::default()
            }),
            Engine::Google
        ));
        assert!(matches!(
            engine_from_settings(&TranslateSettings {
                engine: "microsoft".into(),
                ..Default::default()
            }),
            Engine::Microsoft
        ));
        let mut d = TranslateSettings {
            engine: "deepl".into(),
            ..Default::default()
        };
        d.deepl_api_key = "KEY".into();
        d.deepl_pro = true;
        match engine_from_settings(&d) {
            Engine::DeepL { api_key, pro } => {
                assert_eq!(api_key, "KEY");
                assert!(pro);
            }
            other => panic!("DeepL 映射错误：{other:?}"),
        }
        let x = TranslateSettings {
            engine: "deeplx".into(),
            deeplx_url: "http://127.0.0.1:1188/translate".into(),
            ..Default::default()
        };
        match engine_from_settings(&x) {
            Engine::DeepLX { url } => assert_eq!(url, "http://127.0.0.1:1188/translate"),
            other => panic!("DeepLX 映射错误：{other:?}"),
        }
        let o = TranslateSettings {
            engine: "openai".into(),
            openai_base_url: "http://127.0.0.1:8000/v1".into(),
            openai_api_key: "sk".into(),
            openai_model: "qwen".into(),
            ..Default::default()
        };
        match engine_from_settings(&o) {
            Engine::OpenAI {
                base_url,
                api_key,
                model,
                glossary,
            } => {
                assert_eq!(base_url, "http://127.0.0.1:8000/v1");
                assert_eq!(api_key, "sk");
                assert_eq!(model, "qwen");
                assert!(glossary.is_empty());
            }
            other => panic!("OpenAI 映射错误：{other:?}"),
        }
    }

    #[test]
    fn take_prefill_consumes_once_then_empty() {
        let mut p = TranslatePrefill {
            text: "识别结果".into(),
            run: true,
        };
        assert_eq!(take_prefill(&mut p), Some(("识别结果".to_string(), true)));
        assert_eq!(p, TranslatePrefill::default());
        assert_eq!(take_prefill(&mut p), None);
        let mut p2 = TranslatePrefill {
            text: String::new(),
            run: true,
        };
        assert_eq!(take_prefill(&mut p2), None);
    }

    #[test]
    fn normalized_or_falls_back_on_unknown_lang() {
        assert_eq!(normalized_or("zh", "en"), "zh");
        assert_eq!(normalized_or("EN", "zh"), "en");
        assert_eq!(normalized_or("", "en"), "en");
        assert_eq!(normalized_or("garbage", "zh"), "zh");
        assert_eq!(normalized_or("zz", "en"), "en");
    }

    fn ce(key: &str, from: &str, to: &str, ver: &str) -> CatalogEntry {
        CatalogEntry {
            key: key.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            version: ver.to_string(),
            url: String::new(),
        }
    }

    fn inst(key: &str) -> InstalledInfo {
        InstalledInfo {
            key: key.to_string(),
            from: String::new(),
            to: String::new(),
            bytes: 0,
        }
    }

    #[test]
    fn catalog_rows_maps_direction_and_version() {
        let rows = catalog_rows(&[ce("en_ja", "en", "ja", "1.1")], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].label,
            format!("{}→{}", lang::display("en"), lang::display("ja"))
        );
        assert_eq!(rows[0].version, "1.1");
        assert!(!rows[0].installed);
    }

    #[test]
    fn catalog_rows_marks_installed_by_key_only() {
        let entries = [ce("en_ja", "en", "ja", "1.1"), ce("en_ko", "en", "ko", "1.0")];
        let installed = [inst("en_ja"), inst("zh_en")];
        let rows = catalog_rows(&entries, &installed);
        assert!(rows[0].installed);
        assert!(!rows[1].installed);
    }

    #[test]
    fn catalog_rows_keeps_unknown_codes_as_is() {
        let rows = catalog_rows(&[ce("en_eo", "en", "eo", "1.2")], &[]);
        assert_eq!(rows[0].label, format!("{}→{}", lang::display("en"), "eo"));
    }

    #[test]
    fn installed_key_for_prefers_registry_then_direction_match() {
        let spec = registry::by_key("zh_en").unwrap();
        let list = vec![
            InstalledInfo {
                key: "zh_en".into(),
                from: "zh".into(),
                to: "en".into(),
                bytes: 1,
            },
            InstalledInfo {
                key: "my_pkg".into(),
                from: "zh".into(),
                to: "en".into(),
                bytes: 2,
            },
        ];
        assert_eq!(installed_key_for(&list, spec), "zh_en");
        let list = vec![InstalledInfo {
            key: "my_pkg".into(),
            from: "zh".into(),
            to: "en".into(),
            bytes: 2,
        }];
        assert_eq!(installed_key_for(&list, spec), "my_pkg");
        assert_eq!(installed_key_for(&[], spec), "zh_en");
    }

    #[test]
    fn catalog_rows_preserves_order_and_defaults_dynamic_fields() {
        let entries = [
            ce("en_ja", "en", "ja", "1.1"),
            ce("en_fr", "en", "fr", "1.9"),
            ce("en_ru", "en", "ru", "1.0"),
        ];
        let rows = catalog_rows(&entries, &[]);
        let keys: Vec<&str> = rows.iter().map(|r| r.entry.key.as_str()).collect();
        assert_eq!(keys, ["en_ja", "en_fr", "en_ru"]);
        assert!(rows.iter().all(|r| !r.busy && !r.has_prog && r.err.is_empty()));
    }

    #[test]
    fn model_delete_and_catalog_keys_exist_in_both_langs() {
        for l in ["zh_CN", "en_US"] {
            for key in [
                tr::MODELS_DELETE,
                tr::MODELS_DELETING,
                tr::MODELS_DELETE_FAILED,
                tr::MODELS_NLLB_LABEL,
                tr::MODELS_MORE,
                tr::MODELS_FETCHING,
                tr::MODELS_FETCH_FAILED,
                tr::MODELS_RETRY,
                tr::MODELS_VERSION,
            ] {
                assert_ne!(i18n::ts(l, key), key, "{l} 缺词：{key}");
            }
        }
    }

    #[test]
    fn default_doc_out_appends_bilingual_md() {
        assert_eq!(
            default_doc_out(Path::new("/tmp/report.pdf")),
            Path::new("/tmp").join("report.bilingual.md")
        );
        assert_eq!(
            default_doc_out(Path::new("README")),
            Path::new("README.bilingual.md")
        );
        assert_eq!(
            default_doc_out(Path::new("a.b.c")),
            Path::new("a.b.bilingual.md")
        );
        assert_eq!(
            default_doc_out(Path::new("/")),
            Path::new("/.bilingual.md")
        );
    }

    #[test]
    fn doc_filter_extensions_match_spec() {
        assert_eq!(
            doc_filter_extensions(),
            ["pdf", "docx", "epub", "txt", "md", "html", "csv", "rtf", "srt"].as_slice()
        );
    }

    #[test]
    fn doc_translate_keys_exist_in_both_langs() {
        for l in ["zh_CN", "en_US"] {
            for key in [
                tr::DOC_BUTTON,
                tr::DOC_RUNNING,
                tr::DOC_PROGRESS,
                tr::DOC_PROGRESS_CH,
                tr::DOC_BATCH_DONE,
                tr::DOC_BATCH_FAILED,
                tr::DOC_DONE,
                tr::DOC_FAILED,
                tr::DOC_FILTER,
                tr::FROM_AUTO,
            ] {
                assert_ne!(i18n::ts(l, key), key, "{l} 缺词：{key}");
            }
        }
    }

    #[test]
    fn doc_batch_summary_composes_done_and_failed_list() {
        let done = i18n::ts("zh_CN", tr::DOC_BATCH_DONE);
        let failed = i18n::ts("zh_CN", tr::DOC_BATCH_FAILED);
        assert_eq!(doc_batch_summary(done, failed, 3, 3, &[]), "3/3 个文档完成");
        let f = vec!["a.pdf".to_string(), "b epub.epub".to_string()];
        assert_eq!(
            doc_batch_summary(done, failed, 1, 3, &f),
            "1/3 个文档完成，失败：[a.pdf, b epub.epub]"
        );
        let f1 = vec!["x.txt".to_string()];
        assert_eq!(
            doc_batch_summary(done, failed, 0, 2, &f1),
            "0/2 个文档完成，失败：[x.txt]"
        );
        let done_en = i18n::ts("en_US", tr::DOC_BATCH_DONE);
        let failed_en = i18n::ts("en_US", tr::DOC_BATCH_FAILED);
        assert_eq!(
            doc_batch_summary(done_en, failed_en, 2, 2, &[]),
            "2/2 documents done"
        );
        assert_eq!(
            doc_batch_summary(done_en, failed_en, 1, 2, &f1),
            "1/2 documents done, failed: [x.txt]"
        );
    }

    #[test]
    fn doc_ocr_engine_assembly_lazy_and_independent() {
        let a = doc_ocr_engine();
        assert_eq!(Arc::strong_count(&a), 1);
        let b = doc_ocr_engine();
        assert_eq!(Arc::strong_count(&a), 1);
        drop(a);
        drop(b);
    }

    #[test]
    fn layout_maps_to_strategy_with_safe_fallback() {
        assert_eq!(doc_strategy_from_layout("inline"), docmt::BiStrategy::Inline);
        assert_eq!(doc_strategy_from_layout("page"), docmt::BiStrategy::PageAlt);
        assert_eq!(doc_strategy_from_layout("only"), docmt::BiStrategy::Only);
        assert_eq!(doc_strategy_from_layout(""), docmt::BiStrategy::Inline);
        assert_eq!(doc_strategy_from_layout("garbage"), docmt::BiStrategy::Inline);
    }
}
