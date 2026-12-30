//! backend —— `rumi-ui` 与 `rumi-server` 共用的统一后端门面 [`RumiBackend`]。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use image::RgbaImage;
use rumi_ocr::dual_pdf::DualLayerStats;
use rumi_ocr::pdf_route::PdfPage;
use rumi_ocr::{OcrEngine, OcrLine};

use crate::pipeline::{
    self, OcrOutcome, OcrRequestOpts, PageResult, PageSource, ProcKind, TempFileGuard, UmiLine,
};
use crate::plugins::{
    PluginInfoView, PluginRuntime, default_plugins_dir, default_python, validate_plugin_name,
};
use crate::settings::{self, EngineChoice, Settings};

pub struct RumiBackend {
    config_path: PathBuf,
    plugins: PluginRuntime,
    pub started: Instant,
    structured_warm: AtomicBool,
    settings_cache: std::sync::Mutex<Option<(Option<(std::time::SystemTime, u64)>, Settings)>>,
}

impl RumiBackend {
    pub fn new(config_path: PathBuf, plugins_dir: Option<PathBuf>, python: Option<PathBuf>) -> Self {
        let plugins_dir = plugins_dir.unwrap_or_else(default_plugins_dir);
        let python = python.unwrap_or_else(default_python);
        Self {
            config_path,
            plugins: PluginRuntime::new(plugins_dir, python),
            started: Instant::now(),
            structured_warm: AtomicBool::new(false),
            settings_cache: std::sync::Mutex::new(None),
        }
    }

    /// 进程级默认后端（供 `rumi-ui` 全局使用）。
    pub fn global() -> &'static RumiBackend {
        static INSTANCE: OnceLock<RumiBackend> = OnceLock::new();
        INSTANCE.get_or_init(|| RumiBackend::new(settings::config_path(), None, None))
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn plugins(&self) -> &PluginRuntime {
        &self.plugins
    }

    fn config_stamp(&self) -> Option<(std::time::SystemTime, u64)> {
        let meta = std::fs::metadata(&self.config_path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    pub fn load_settings(&self) -> Settings {
        let stamp = self.config_stamp();
        if let Ok(guard) = self.settings_cache.lock()
            && let Some((cached_stamp, cached)) = guard.as_ref()
            && *cached_stamp == stamp
        {
            return cached.clone();
        }
        let fresh = settings::load_from(&self.config_path).0;
        if let Ok(mut guard) = self.settings_cache.lock() {
            *guard = Some((stamp, fresh.clone()));
        }
        fresh
    }

    pub fn save_settings(&self, s: &Settings) -> Result<(), String> {
        settings::save_to(&self.config_path, s)?;
        let stamp = self.config_stamp();
        if let Ok(mut guard) = self.settings_cache.lock() {
            *guard = Some((stamp, s.clone()));
        }
        Ok(())
    }

    pub fn update_settings(
        &self,
        f: impl FnOnce(&mut Settings) -> Result<(), String>,
    ) -> Result<Settings, String> {
        let mut s = self.load_settings();
        f(&mut s)?;
        self.save_settings(&s)?;
        Ok(s)
    }

    pub fn engine_now(&self) -> EngineChoice {
        self.load_settings().engine_choice()
    }

    pub fn structured_warm(&self) -> bool {
        self.structured_warm.load(Ordering::Relaxed)
    }

    pub fn mark_structured_warm(&self) {
        self.structured_warm.store(true, Ordering::Relaxed);
    }

    pub fn clear_structured_warm(&self) {
        self.structured_warm.store(false, Ordering::Relaxed);
    }

    // ── 插件管理 ─────────────────────────────────────────────────────────────

    pub fn list_plugins(&self) -> Vec<String> {
        self.plugins.list_plugins()
    }

    pub fn active_worker_pid(&self) -> Option<u32> {
        self.plugins.active_worker_pid()
    }

    pub fn drop_plugin_worker(&self) {
        self.plugins.drop_worker();
    }

    pub fn plugin_info(&self, name: &str) -> Result<PluginInfoView, String> {
        validate_plugin_name(name)?;
        let dir = self.plugins.find_plugin_dir(name).ok_or_else(|| {
            format!(
                "找不到插件：{name}（扫描目录 {}）",
                self.plugins.plugins_dir().display()
            )
        })?;
        let st = self.load_settings();
        let info = self.plugins.fetch_info(&dir, &st.lang)?;
        self.plugins.cache_schema(info.clone());
        Ok(info)
    }

    pub fn save_plugin_options(
        &self,
        name: &str,
        global: BTreeMap<String, String>,
        local: BTreeMap<String, String>,
        activate: bool,
    ) -> Result<Settings, String> {
        validate_plugin_name(name)?;
        let mut st = self.load_settings();
        {
            let po = st.plugins.entry(name.to_string()).or_default();
            po.global = global;
            po.local = local;
        }
        self.save_settings(&st)?;

        if activate {
            let info = self.plugin_info(name)?;
            self.plugins
                .ensure_engine_running(name, &st, &info.global_options, &info.local_options)?;
            st.engine = format!("plugin:{name}");
            self.save_settings(&st)?;
        }
        Ok(st)
    }

    pub fn switch_engine_native(&self) -> Result<Settings, String> {
        let st = self.update_settings(|s| {
            s.engine = settings::ENGINE_NATIVE.into();
            Ok(())
        })?;
        self.plugins.drop_worker();
        Ok(st)
    }

    pub fn respawn_plugin_for_lang(&self, new_lang: &str) -> Result<(), String> {
        let st = self.load_settings();
        self.plugins.respawn_for_lang(new_lang, &st)
    }

    // ── 核心识别管线 ─────────────────────────────────────────────────────────

    /// 针对内存 RGBA 图执行引擎分发 + 忽略区域置白（不做排版后处理）。
    pub fn recognize_raw_rgba_with_settings(
        &self,
        img: &RgbaImage,
        st: &Settings,
        formula_override: Option<bool>,
        extra_ignore_regions: &[[f32; 4]],
    ) -> Result<(Vec<OcrLine>, ProcKind), String> {
        let regions = if !extra_ignore_regions.is_empty() {
            extra_ignore_regions
        } else {
            &st.ignore_regions
        };
        let target: std::borrow::Cow<'_, RgbaImage> = if regions.is_empty() {
            std::borrow::Cow::Borrowed(img)
        } else {
            let mut masked = img.clone();
            let (w, h) = masked.dimensions();
            pipeline::apply_ignore_regions_rgba(masked.as_mut(), w, h, regions);
            std::borrow::Cow::Owned(masked)
        };

        let use_formula = formula_override.unwrap_or(st.formula_mode);
        match st.engine_choice() {
            EngineChoice::Native if use_formula => {
                let raw = OcrEngine::global()
                    .recognize_structured(&target)
                    .map_err(|e| e.to_string())?;
                self.structured_warm.store(true, Ordering::Relaxed);
                Ok((raw, ProcKind::Structured))
            }
            EngineChoice::Native => {
                let raw = OcrEngine::global()
                    .recognize(&target)
                    .map_err(|e| e.to_string())?;
                Ok((raw, ProcKind::Normal))
            }
            EngineChoice::Plugin(name) => {
                let png = pipeline::frame_to_png(&target)?;
                let lines = self.plugins.run_bytes_recognize(&name, st, &png)?;
                let raw = lines
                    .into_iter()
                    .map(|l| OcrLine {
                        text: l.text,
                        score: l.score.unwrap_or(1.0),
                        r#box: l.box_.unwrap_or([[0.0; 2]; 4]),
                    })
                    .collect();
                Ok((raw, ProcKind::Normal))
            }
        }
    }

    pub fn recognize_rgba_with_settings(
        &self,
        img: &RgbaImage,
        st: &Settings,
        opts: &OcrRequestOpts,
    ) -> Result<OcrOutcome, String> {
        let qr = if opts.with_qr {
            pipeline::scan_qr_image(img)
        } else {
            Vec::new()
        };
        let (raw, proc_kind) =
            self.recognize_raw_rgba_with_settings(img, st, opts.formula, &opts.ignore_regions)?;
        let (lines, ignored, bad_regex) =
            pipeline::apply_postprocess(&raw, proc_kind, opts.layout, &opts.ignore);
        Ok(OcrOutcome {
            lines,
            ignored,
            bad_regex,
            qr,
            pages: Vec::new(),
            proc_kind,
        })
    }

    /// 识别图片字节流（若当前引擎为 plugin 且未传公式/忽略区域覆盖，可直走 `run_bytes`）。
    pub fn recognize_image_bytes(
        &self,
        bytes: &[u8],
        opts: &OcrRequestOpts,
    ) -> Result<OcrOutcome, String> {
        let st = self.load_settings();
        if let EngineChoice::Plugin(name) = st.engine_choice()
            && !opts.with_qr
            && opts.ignore_regions.is_empty()
            && st.ignore_regions.is_empty()
        {
            let lines = self.plugins.run_bytes_recognize(&name, &st, bytes)?;
            let raw: Vec<OcrLine> = lines
                .into_iter()
                .map(|l| OcrLine {
                    text: l.text,
                    score: l.score.unwrap_or(1.0),
                    r#box: l.box_.unwrap_or([[0.0; 2]; 4]),
                })
                .collect();
            let (lines, ignored, bad_regex) =
                pipeline::apply_postprocess(&raw, ProcKind::Normal, opts.layout, &opts.ignore);
            return Ok(OcrOutcome {
                lines,
                ignored,
                bad_regex,
                qr: Vec::new(),
                pages: Vec::new(),
                proc_kind: ProcKind::Normal,
            });
        }
        let img = rumi_ocr::load_frame_from_bytes(bytes).map_err(|e| e.to_string())?;
        self.recognize_rgba_with_settings(&img, &st, opts)
    }

    /// 识别本地文件路径（`.pdf` 自动走智能路由）。
    pub fn recognize_path(&self, path: &str, opts: &OcrRequestOpts) -> Result<OcrOutcome, String> {
        let st = self.load_settings();
        let p = Path::new(path);
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            return self.recognize_pdf_path(p, &st, opts);
        }
        if let EngineChoice::Plugin(name) = st.engine_choice()
            && !opts.with_qr
            && opts.ignore_regions.is_empty()
            && st.ignore_regions.is_empty()
        {
            let lines = self.plugins.run_path_recognize(&name, &st, path)?;
            let raw: Vec<OcrLine> = lines
                .into_iter()
                .map(|l| OcrLine {
                    text: l.text,
                    score: l.score.unwrap_or(1.0),
                    r#box: l.box_.unwrap_or([[0.0; 2]; 4]),
                })
                .collect();
            let (lines, ignored, bad_regex) =
                pipeline::apply_postprocess(&raw, ProcKind::Normal, opts.layout, &opts.ignore);
            return Ok(OcrOutcome {
                lines,
                ignored,
                bad_regex,
                qr: Vec::new(),
                pages: Vec::new(),
                proc_kind: ProcKind::Normal,
            });
        }
        let img = rumi_ocr::load_frame(p).map_err(|e| e.to_string())?;
        self.recognize_rgba_with_settings(&img, &st, opts)
    }

    /// 识别 PDF 字节流（经 RAII 临时文件，离开作用域自动删除）。
    pub fn recognize_pdf_bytes(
        &self,
        bytes: &[u8],
        opts: &OcrRequestOpts,
    ) -> Result<OcrOutcome, String> {
        let tmp = TempFileGuard::new("rumi-pdf-in", "pdf");
        std::fs::write(tmp.path(), bytes).map_err(|e| format!("写临时 PDF 失败：{e}"))?;
        let st = self.load_settings();
        self.recognize_pdf_path(tmp.path(), &st, opts)
    }

    /// 识别 PDF 文件（docforge 智能路由：文字层页直提，扫描页内嵌 OCR，保留页序与来源）。
    pub fn recognize_pdf_path(
        &self,
        path: &Path,
        _st: &Settings,
        opts: &OcrRequestOpts,
    ) -> Result<OcrOutcome, String> {
        let route_opts = rumi_ocr::pdf_route::RouteOptions::new(OcrEngine::global());
        let pages = rumi_ocr::pdf_route::route_pdf(path, &route_opts).map_err(|e| e.to_string())?;
        let proc_kind = ProcKind::Normal;
        let mut flat_raw = Vec::new();
        let mut page_results = Vec::with_capacity(pages.len());
        let mut total_ignored = 0usize;
        let mut bad_regex_all: Vec<String> = Vec::new();

        for (idx, page) in pages.into_iter().enumerate() {
            let PdfPage::Text(raw_page) = page;
            // docforge 合并返回文字层（score 恒 1.0）与扫描页 OCR（真实置信度 < 1.0）
            let source = if !raw_page.is_empty()
                && raw_page.iter().any(|l| (l.score - 1.0).abs() >= 1e-6)
            {
                PageSource::Ocr
            } else {
                PageSource::Text
            };
            let (page_lines, ignored, bad) =
                pipeline::apply_postprocess(&raw_page, proc_kind, opts.layout, &opts.ignore);
            total_ignored += ignored;
            for b in bad {
                if !bad_regex_all.contains(&b) {
                    bad_regex_all.push(b);
                }
            }
            let count = page_lines.len();
            page_results.push(PageResult {
                page: idx + 1,
                source,
                lines: page_lines,
                count,
            });
            flat_raw.extend(raw_page);
        }

        // 单页 PDF 直接复用逐页后处理结果，省去二次 postprocess。
        let (lines, final_ignored, final_bad) = if page_results.len() == 1 {
            (page_results[0].lines.clone(), total_ignored, bad_regex_all)
        } else {
            let (flat_lines, flat_ignored, flat_bad) =
                pipeline::apply_postprocess(&flat_raw, proc_kind, opts.layout, &opts.ignore);
            let ignored = if page_results.is_empty() {
                total_ignored
            } else {
                flat_ignored
            };
            let bad = if flat_bad.is_empty() {
                bad_regex_all
            } else {
                flat_bad
            };
            (flat_lines, ignored, bad)
        };

        Ok(OcrOutcome {
            lines,
            ignored: final_ignored,
            bad_regex: final_bad,
            qr: Vec::new(),
            pages: page_results,
            proc_kind,
        })
    }

    // ── 双层 PDF & 二维码 ────────────────────────────────────────────────────

    pub fn export_dual_pdf_from_pages(
        &self,
        pages: &[(Vec<u8>, Vec<UmiLine>)],
        ignore_rules: &[String],
    ) -> Result<(Vec<u8>, DualLayerStats), String> {
        let converted_lines: Vec<Vec<OcrLine>> = pages
            .iter()
            .map(|(_, lines)| lines.iter().cloned().map(Into::into).collect())
            .collect();
        let refs: Vec<(&[u8], &[OcrLine])> = pages
            .iter()
            .zip(&converted_lines)
            .map(|((png, _), lines)| (png.as_slice(), lines.as_slice()))
            .collect();
        pipeline::export_dual_pdf_bytes_refs(&refs, ignore_rules)
    }

    pub fn export_dual_pdf_from_pdf_bytes(
        &self,
        pdf_bytes: &[u8],
        ignore_rules: &[String],
        ignore_regions: &[[f32; 4]],
    ) -> Result<(Vec<u8>, DualLayerStats), String> {
        let st = self.load_settings();
        let regions = if !ignore_regions.is_empty() {
            ignore_regions
        } else {
            &st.ignore_regions
        };
        let is_native = matches!(st.engine_choice(), EngineChoice::Native);
        let mut pages = Vec::new();
        let mut inner_err: Option<String> = None;

        let render_res = rumi_ocr::for_each_pdf_batch_bytes(
            pdf_bytes.to_vec(),
            4,
            |_start, total, chunk| {
                if pages.capacity() == 0 {
                    pages.reserve(total);
                }
                if is_native {
                    let masked: Vec<Option<RgbaImage>> = chunk
                        .iter()
                        .map(|frame| {
                            if regions.is_empty() {
                                None
                            } else {
                                let mut m = frame.clone();
                                let (w, h) = m.dimensions();
                                pipeline::apply_ignore_regions_rgba(m.as_mut(), w, h, regions);
                                Some(m)
                            }
                        })
                        .collect();
                    let refs: Vec<&RgbaImage> = chunk
                        .iter()
                        .zip(&masked)
                        .map(|(orig, m)| m.as_ref().unwrap_or(orig))
                        .collect();
                    let batch_raw = OcrEngine::global()
                        .recognize_many_refs(&refs)
                        .map_err(|e| {
                            inner_err = Some(e.to_string());
                            e
                        })?;
                    for (frame, raw) in chunk.iter().zip(batch_raw) {
                        let png = pipeline::frame_to_png(frame).map_err(|e| {
                            inner_err = Some(e.clone());
                            rumi_ocr::OcrError::Pdf(e)
                        })?;
                        pages.push((png, raw));
                    }
                } else {
                    for frame in &chunk {
                        let (raw, _) = self
                            .recognize_raw_rgba_with_settings(
                                frame,
                                &st,
                                Some(false),
                                ignore_regions,
                            )
                            .map_err(|e| {
                                inner_err = Some(e.clone());
                                rumi_ocr::OcrError::Pdf(e)
                            })?;
                        let png = pipeline::frame_to_png(frame).map_err(|e| {
                            inner_err = Some(e.clone());
                            rumi_ocr::OcrError::Pdf(e)
                        })?;
                        pages.push((png, raw));
                    }
                }
                Ok(())
            },
        );
        if let Err(e) = render_res {
            return Err(inner_err.unwrap_or_else(|| e.to_string()));
        }
        pipeline::export_dual_pdf_bytes(&pages, ignore_rules)
    }

    pub fn scan_qr_bytes(&self, bytes: &[u8]) -> Result<Vec<String>, String> {
        pipeline::scan_qr_bytes(bytes)
    }

    pub fn make_qr_png(&self, text: &str, scale: u8) -> Result<Vec<u8>, String> {
        pipeline::make_qr_png(text, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_settings_roundtrip_and_qr() {
        let dir = std::env::temp_dir().join(format!("rumi-core-be-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.toml");
        let be = RumiBackend::new(cfg_path.clone(), Some(dir.clone()), None);
        assert_eq!(be.engine_now(), EngineChoice::Native);
        let updated = be
            .update_settings(|s| {
                s.layout = "merge_para".into();
                s.formula_mode = true;
                Ok(())
            })
            .unwrap();
        assert_eq!(updated.layout, "merge_para");
        assert!(be.load_settings().formula_mode);
        let qr = be.make_qr_png("hello-backend", 6).unwrap();
        assert!(be.scan_qr_bytes(&qr).unwrap().iter().any(|t| t == "hello-backend"));
        be.mark_structured_warm();
        assert!(be.structured_warm());
        be.clear_structured_warm();
        assert!(!be.structured_warm());
        std::fs::remove_dir_all(&dir).ok();
    }
}
