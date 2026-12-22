//! dispatch —— 委托 [`rumi_core::RumiBackend`] 的薄包装（保持既有 `Recognizer` API 兼容）。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use rumi_core::pipeline::{self, OcrOutcome as CoreOutcome, OcrRequestOpts};
use rumi_core::RumiBackend;
use rumi_ocr::postprocess::Layout;

use crate::config::{AppConfig, EngineChoice};

pub use rumi_core::pipeline::UmiLine;

#[derive(Debug, Clone, Default)]
pub struct OcrOptions {
    pub layout: Layout,
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct OcrOutcome {
    pub lines: Vec<UmiLine>,
    pub ignored: usize,
    pub bad_regex: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum OcrInput {
    Base64(String),
    Path(String),
}

pub struct Recognizer {
    backend: Arc<RumiBackend>,
    pub started: Instant,
}

impl Recognizer {
    pub fn new(config_path: PathBuf, plugins_dir: Option<PathBuf>, python: PathBuf) -> Self {
        let backend = Arc::new(RumiBackend::new(config_path, plugins_dir, Some(python)));
        let started = backend.started;
        Self { backend, started }
    }

    pub fn backend(&self) -> &Arc<RumiBackend> {
        &self.backend
    }

    pub fn config(&self) -> AppConfig {
        AppConfig::load(self.backend.config_path())
    }

    pub fn engine_now(&self) -> EngineChoice {
        self.backend.engine_now()
    }

    pub fn recognize(&self, input: OcrInput) -> Result<Vec<UmiLine>, String> {
        self.recognize_opts(input, &OcrOptions::default()).map(|o| o.lines)
    }

    pub fn recognize_opts(&self, input: OcrInput, opts: &OcrOptions) -> Result<OcrOutcome, String> {
        let req = OcrRequestOpts {
            layout: opts.layout,
            ignore: opts.ignore.clone(),
            ..Default::default()
        };
        let out = self.recognize_full(input, None, &req)?;
        Ok(OcrOutcome {
            lines: out.lines,
            ignored: out.ignored,
            bad_regex: out.bad_regex,
        })
    }

    /// 完整识别入口：支持 base64 图片/PDF 自动检测、公式模式、忽略区域与附带二维码扫描。
    pub fn recognize_full(
        &self,
        input: OcrInput,
        filename: Option<&str>,
        opts: &OcrRequestOpts,
    ) -> Result<CoreOutcome, String> {
        let outcome = match input {
            OcrInput::Base64(b64) => {
                let bytes = pipeline::decode_base64_payload(&b64)?;
                let is_pdf = filename
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".pdf"))
                    || pipeline::is_pdf_bytes(&bytes);
                if is_pdf {
                    self.backend.recognize_pdf_bytes(&bytes, opts)?
                } else {
                    self.backend.recognize_image_bytes(&bytes, opts)?
                }
            }
            OcrInput::Path(p) => self.backend.recognize_path(&p, opts)?,
        };
        for bad in &outcome.bad_regex {
            eprintln!("rumi-server：忽略规则编译失败，已跳过：{bad}");
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumi_core::pipeline::ProcKind;
    use rumi_ocr::OcrLine;

    fn oline(text: &str, y: f32) -> OcrLine {
        OcrLine {
            text: text.into(),
            score: 0.9,
            r#box: [[10.0, y], [110.0, y], [110.0, y + 30.0], [10.0, y + 30.0]],
        }
    }

    #[test]
    fn umi_line_serializes_text_box_score() {
        let l = UmiLine {
            text: "你好".into(),
            box_: [[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]],
            score: 0.98,
        };
        let v = serde_json::to_value(&l).unwrap();
        assert_eq!(v["text"], "你好");
        assert_eq!(v["box"][2], serde_json::json!([10.0, 5.0]));
        assert!((v["score"].as_f64().unwrap() - 0.98).abs() < 1e-6);
    }

    #[test]
    fn apply_post_filters_and_merges_with_union_box() {
        let lines = [oline("你好", 0.0), oline("SECRET", 20.0), oline("世界", 40.0)];
        let (out, ignored, bad) =
            pipeline::apply_postprocess(&lines, ProcKind::Normal, Layout::MergePara, &["SECRET".into()]);
        assert_eq!(ignored, 1);
        assert!(bad.is_empty());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "你好世界");
        assert_eq!(out[0].box_, [[10.0, 0.0], [110.0, 0.0], [110.0, 70.0], [10.0, 70.0]]);
        assert_eq!(out[0].score, 0.9);
    }

    #[test]
    fn apply_post_by_line_keeps_original_boxes() {
        let lines = [oline("第一行", 0.0), oline("第二行", 40.0)];
        let (out, ignored, _) =
            pipeline::apply_postprocess(&lines, ProcKind::Normal, Layout::ByLine, &[]);
        assert_eq!(ignored, 0);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].box_, [[10.0, 0.0], [110.0, 0.0], [110.0, 30.0], [10.0, 30.0]]);
        assert_eq!(out[1].text, "第二行");
    }

    #[test]
    fn base64_decode_tolerates_data_url() {
        let raw = b"png";
        let b64 = plugins_worker::base64_encode(raw);
        assert_eq!(pipeline::decode_base64_payload(&b64).unwrap(), raw);
        assert_eq!(
            pipeline::decode_base64_payload(&format!("data:image/png;base64,{b64}")).unwrap(),
            raw
        );
        assert!(pipeline::decode_base64_payload("!!!not base64!!!").is_err());
    }

    #[test]
    fn apply_post_reports_bad_regex_in_outcome() {
        let lines = [oline("你好", 0.0), oline("SECRET", 20.0)];
        let (_, ignored, bad) = pipeline::apply_postprocess(
            &lines,
            ProcKind::Normal,
            Layout::ByLine,
            &["([unclosed".into(), "SECRET".into()],
        );
        assert_eq!(bad, vec!["([unclosed"]);
        assert_eq!(ignored, 1);
    }

    #[test]
    fn recognizer_defaults_for_missing_config() {
        let rec = Recognizer::new(
            PathBuf::from("/nonexistent/rumi/config.toml"),
            None,
            PathBuf::from("python3"),
        );
        assert_eq!(rec.engine_now(), EngineChoice::Native);
        let err = rec
            .recognize(OcrInput::Path("/tmp/definitely-missing.png".into()))
            .unwrap_err();
        assert!(err.contains("No such file"), "实际错误：{err}");

        let dir = std::env::temp_dir().join(format!("rumi-disp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.toml");
        std::fs::write(&cfg, "engine = \"plugin:not_exist_plugin\"\n").unwrap();
        let rec = Recognizer::new(cfg, Some(dir.clone()), PathBuf::from("python3"));
        let err = rec
            .recognize(OcrInput::Path("/tmp/x.png".into()))
            .unwrap_err();
        assert!(err.contains("找不到插件"), "实际错误：{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recognizer_pdf_text_layer_skips_engine() {
        let dir = std::env::temp_dir().join(format!("rumi-disp-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.toml");
        std::fs::write(&cfg, "engine = \"native\"\n").unwrap();
        let rec = Recognizer::new(cfg, Some(dir.clone()), PathBuf::from("python3"));

        let pdf = dir.join("text-sample.pdf");
        rumi_ocr::pdf_route::sample::generate_text_pdf(&pdf).unwrap();
        let lines = rec
            .recognize(OcrInput::Path(pdf.to_string_lossy().into_owned()))
            .expect("文字层 PDF 应直接出行");
        assert!(lines.iter().any(|l| l.text.contains("深秋的校园")));
        assert!(lines.iter().all(|l| (l.score - 1.0).abs() < 1e-6));

        let err = rec
            .recognize(OcrInput::Path("/nonexistent/rumi/definitely-missing.pdf".into()))
            .unwrap_err();
        assert!(err.contains("文件不存在"), "实际错误：{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
