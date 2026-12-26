//! pipeline —— 桌面端与服务端共用的图像处理、后处理、双层 PDF 与二维码管线。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use image::RgbaImage;
use rumi_ocr::dual_pdf::DualLayerStats;
use rumi_ocr::postprocess::{self, Layout, PostRules};
use rumi_ocr::OcrLine;
use serde::{Deserialize, Serialize};

/// 临时文件 RAII 守卫：离开作用域时自动删除。
pub struct TempFileGuard(PathBuf);

impl TempFileGuard {
    pub fn new(prefix: &str, ext: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("{prefix}-{}-{n}.{ext}", std::process::id()));
        Self(p)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// 识别后处理类别（公式管线不做跨行合并）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcKind {
    Normal,
    Structured,
}

/// PDF 页面来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageSource {
    Text,
    Ocr,
}

/// Umi 兼容返回行：`{"text": ..., "box": [[x,y]x4], "score": ...}`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UmiLine {
    pub text: String,
    #[serde(rename = "box")]
    pub box_: [[f32; 2]; 4],
    pub score: f32,
}

impl From<OcrLine> for UmiLine {
    fn from(l: OcrLine) -> Self {
        Self {
            text: l.text,
            box_: l.r#box,
            score: l.score,
        }
    }
}

impl From<UmiLine> for OcrLine {
    fn from(l: UmiLine) -> Self {
        Self {
            text: l.text,
            r#box: l.box_,
            score: l.score,
        }
    }
}

/// PDF 分页识别结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PageResult {
    pub page: usize,
    pub source: PageSource,
    pub lines: Vec<UmiLine>,
    pub count: usize,
}

/// 统一识别选项。
#[derive(Debug, Clone, Default)]
pub struct OcrRequestOpts {
    pub layout: Layout,
    pub ignore: Vec<String>,
    pub formula: Option<bool>,
    pub ignore_regions: Vec<[f32; 4]>,
    pub with_qr: bool,
}

/// 识别 + 后处理统一输出。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OcrOutcome {
    pub lines: Vec<UmiLine>,
    pub ignored: usize,
    pub bad_regex: Vec<String>,
    pub qr: Vec<String>,
    pub pages: Vec<PageResult>,
    pub proc_kind: ProcKind,
}

/// 宽松解析排版策略（未知串回退 `ByLine`，供 UI 使用）。
pub fn parse_layout(s: &str) -> Layout {
    parse_layout_strict(s).unwrap_or(Layout::ByLine)
}

/// 严格解析排版策略（未知串返回 `None`，供 HTTP 层报错使用）。
pub fn parse_layout_strict(s: &str) -> Option<Layout> {
    match s {
        "by_line" => Some(Layout::ByLine),
        "merge_para" => Some(Layout::MergePara),
        "natural_para" => Some(Layout::NaturalPara),
        "multi_col" => Some(Layout::MultiCol),
        _ => None,
    }
}

pub fn layout_key(l: Layout) -> &'static str {
    match l {
        Layout::ByLine => "by_line",
        Layout::MergePara => "merge_para",
        Layout::NaturalPara => "natural_para",
        Layout::MultiCol => "multi_col",
    }
}

/// 应用忽略区域：归一化坐标 `[x0,y0,x1,y1]` ∈ 0..1 × 帧宽高取整，矩形内像素置白。
pub fn apply_ignore_regions_rgba(rgba: &mut [u8], width: u32, height: u32, regions: &[[f32; 4]]) {
    if regions.is_empty() {
        return;
    }
    let stride = width as usize * 4;
    if rgba.len() < height as usize * stride {
        return;
    }
    let to_px = |v: f32, span: u32| -> i64 {
        ((v.clamp(0.0, 1.0) * span as f32).round() as i64).clamp(0, span as i64)
    };
    for r in regions {
        let (mut x0, mut x1) = (to_px(r[0], width), to_px(r[2], width));
        let (mut y0, mut y1) = (to_px(r[1], height), to_px(r[3], height));
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
        }
        if y0 > y1 {
            std::mem::swap(&mut y0, &mut y1);
        }
        for y in y0..y1 {
            let row = y as usize * stride;
            rgba[row + x0 as usize * 4..row + x1 as usize * 4].fill(255);
        }
    }
}

/// RGBA 图像 → PNG 字节（Fast + Sub 兼顾编码速度与截图/扫描件体积）。
pub fn frame_to_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::{ExtendedColorType, ImageEncoder};
    let mut png: Vec<u8> = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Sub)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG 编码: {e}"))?;
    Ok(png)
}

/// 解码 Base64（容忍 `data:...;base64,` 前缀）。
pub fn decode_base64_payload(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    let payload = s
        .split_once(',')
        .filter(|(head, _)| head.ends_with(";base64"))
        .map(|(_, tail)| tail)
        .unwrap_or(s);
    base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|e| format!("base64 解码失败：{e}"))
}

/// 检测字节流是否为 PDF（`%PDF-` 魔数）。
pub fn is_pdf_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

/// 成员行四点框的轴对齐并集（迭代器版，避免每组分配 `Vec<&OcrLine>`）。
fn union_box_iter<'a>(members: impl Iterator<Item = &'a OcrLine>) -> [[f32; 2]; 4] {
    let mut min = [f32::MAX; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for m in members {
        for p in m.r#box {
            min[0] = min[0].min(p[0]);
            min[1] = min[1].min(p[1]);
            max[0] = max[0].max(p[0]);
            max[1] = max[1].max(p[1]);
        }
    }
    if min[0] > max[0] {
        return [[0.0; 2]; 4];
    }
    [
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ]
}

/// 成员行四点框的轴对齐并集。
pub fn union_box(members: &[&OcrLine]) -> [[f32; 2]; 4] {
    union_box_iter(members.iter().copied())
}

/// 统一后处理：忽略规则过滤 → 排版解析（公式管线强制 `ByLine`）。
/// 返回 `(输出行, 剔除行数, 编译失败正则)`。
pub fn apply_postprocess(
    lines: &[OcrLine],
    proc_kind: ProcKind,
    layout: Layout,
    ignore_rules: &[String],
) -> (Vec<UmiLine>, usize, Vec<String>) {
    let effective_layout = match proc_kind {
        ProcKind::Normal => layout,
        ProcKind::Structured => Layout::ByLine,
    };
    let rules = PostRules {
        ignore_regex: ignore_rules.to_vec(),
    };
    let processed = postprocess::postprocess(lines, effective_layout, &rules);
    let out = processed
        .groups
        .into_iter()
        .zip(processed.texts)
        .map(|(g, text)| {
            let box_ = union_box_iter(g.iter().map(|&i| &lines[i]));
            let score = g.iter().map(|&i| lines[i].score).fold(f32::INFINITY, f32::min);
            UmiLine { text, box_, score }
        })
        .collect();
    (out, processed.ignored, processed.bad_regex)
}

/// 过滤每页识别行中的忽略正则命中项（用于双层 PDF 导出）。
pub fn filter_ignored_lines(pages: Vec<Vec<OcrLine>>, rules: &[String]) -> Vec<Vec<OcrLine>> {
    let compiled: Vec<regex::Regex> = rules
        .iter()
        .filter_map(|r| regex::Regex::new(r.as_str()).ok())
        .collect();
    if compiled.is_empty() {
        return pages;
    }
    pages
        .into_iter()
        .map(|page| {
            page.into_iter()
                .filter(|l| !compiled.iter().any(|re| re.is_match(&l.text)))
                .collect()
        })
        .collect()
}

/// 导出双层可搜索 PDF 到指定路径（借用切片版，免 PNG 克隆）。
pub fn export_dual_pdf_to_path_refs(
    out_path: &Path,
    pages: &[(&[u8], &[OcrLine])],
    ignore_rules: &[String],
) -> Result<DualLayerStats, String> {
    if ignore_rules.is_empty() {
        return rumi_ocr::dual_pdf::export_dual_layer_pdf_refs(
            out_path,
            pages,
            rumi_ocr::dual_pdf::DEFAULT_DPI,
        )
        .map_err(|e| e.to_string());
    }
    let compiled: Vec<regex::Regex> = ignore_rules
        .iter()
        .filter_map(|r| regex::Regex::new(r.as_str()).ok())
        .collect();
    if compiled.is_empty() {
        return rumi_ocr::dual_pdf::export_dual_layer_pdf_refs(
            out_path,
            pages,
            rumi_ocr::dual_pdf::DEFAULT_DPI,
        )
        .map_err(|e| e.to_string());
    }
    let filtered: Vec<Vec<OcrLine>> = pages
        .iter()
        .map(|(_, lines)| {
            lines
                .iter()
                .filter(|l| !compiled.iter().any(|re| re.is_match(&l.text)))
                .cloned()
                .collect()
        })
        .collect();
    let refs: Vec<(&[u8], &[OcrLine])> = pages
        .iter()
        .zip(&filtered)
        .map(|((png, _), lines)| (*png, lines.as_slice()))
        .collect();
    rumi_ocr::dual_pdf::export_dual_layer_pdf_refs(
        out_path,
        &refs,
        rumi_ocr::dual_pdf::DEFAULT_DPI,
    )
    .map_err(|e| e.to_string())
}

/// 导出双层可搜索 PDF 到指定路径（自动按 `ignore_rules` 过滤隐形文字层）。
pub fn export_dual_pdf_to_path(
    out_path: &Path,
    pages: &[(Vec<u8>, Vec<OcrLine>)],
    ignore_rules: &[String],
) -> Result<DualLayerStats, String> {
    let refs: Vec<(&[u8], &[OcrLine])> = pages
        .iter()
        .map(|(png, lines)| (png.as_slice(), lines.as_slice()))
        .collect();
    export_dual_pdf_to_path_refs(out_path, &refs, ignore_rules)
}

/// 导出双层可搜索 PDF 到内存字节（借用切片版，免 PNG 克隆与临时文件读写）。
pub fn export_dual_pdf_bytes_refs(
    pages: &[(&[u8], &[OcrLine])],
    ignore_rules: &[String],
) -> Result<(Vec<u8>, DualLayerStats), String> {
    if ignore_rules.is_empty() {
        return rumi_ocr::dual_pdf::export_dual_layer_pdf_bytes_refs(
            pages,
            rumi_ocr::dual_pdf::DEFAULT_DPI,
        )
        .map_err(|e| e.to_string());
    }
    let compiled: Vec<regex::Regex> = ignore_rules
        .iter()
        .filter_map(|r| regex::Regex::new(r.as_str()).ok())
        .collect();
    if compiled.is_empty() {
        return rumi_ocr::dual_pdf::export_dual_layer_pdf_bytes_refs(
            pages,
            rumi_ocr::dual_pdf::DEFAULT_DPI,
        )
        .map_err(|e| e.to_string());
    }
    let filtered: Vec<Vec<OcrLine>> = pages
        .iter()
        .map(|(_, lines)| {
            lines
                .iter()
                .filter(|l| !compiled.iter().any(|re| re.is_match(&l.text)))
                .cloned()
                .collect()
        })
        .collect();
    let refs: Vec<(&[u8], &[OcrLine])> = pages
        .iter()
        .zip(&filtered)
        .map(|((png, _), lines)| (*png, lines.as_slice()))
        .collect();
    rumi_ocr::dual_pdf::export_dual_layer_pdf_bytes_refs(
        &refs,
        rumi_ocr::dual_pdf::DEFAULT_DPI,
    )
    .map_err(|e| e.to_string())
}

/// 导出双层可搜索 PDF 到内存字节（直接内存序列化，免临时文件读写）。
pub fn export_dual_pdf_bytes(
    pages: &[(Vec<u8>, Vec<OcrLine>)],
    ignore_rules: &[String],
) -> Result<(Vec<u8>, DualLayerStats), String> {
    let refs: Vec<(&[u8], &[OcrLine])> = pages
        .iter()
        .map(|(png, lines)| (png.as_slice(), lines.as_slice()))
        .collect();
    export_dual_pdf_bytes_refs(&refs, ignore_rules)
}

pub fn scan_qr_image(img: &RgbaImage) -> Vec<String> {
    rumi_ocr::scan_qr(img)
}

pub fn scan_qr_bytes(bytes: &[u8]) -> Result<Vec<String>, String> {
    let img = rumi_ocr::load_frame_from_bytes(bytes).map_err(|e| e.to_string())?;
    Ok(scan_qr_image(&img))
}

pub fn make_qr_png(text: &str, scale: u8) -> Result<Vec<u8>, String> {
    rumi_ocr::qr::make_qr_png(text, scale).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oline(text: &str, y: f32) -> OcrLine {
        OcrLine {
            text: text.into(),
            score: 0.9,
            r#box: [[10.0, y], [110.0, y], [110.0, y + 30.0], [10.0, y + 30.0]],
        }
    }

    #[test]
    fn base64_and_pdf_magic() {
        let raw = b"%PDF-1.7\n...";
        assert!(is_pdf_bytes(raw));
        assert!(!is_pdf_bytes(b"\x89PNG"));
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
        assert_eq!(decode_base64_payload(&b64).unwrap(), raw);
        assert_eq!(
            decode_base64_payload(&format!("data:application/pdf;base64,{b64}")).unwrap(),
            raw
        );
        assert!(decode_base64_payload("!!!bad!!!").is_err());
    }

    #[test]
    fn postprocess_structured_skips_merge_and_reports_bad_regex() {
        let lines = [oline("x+y=1", 0.0), oline("SECRET", 20.0), oline("a=b", 40.0)];
        let (out, ignored, bad) = apply_postprocess(
            &lines,
            ProcKind::Structured,
            Layout::MergePara,
            &["([unclosed".into(), "SECRET".into()],
        );
        assert_eq!(ignored, 1);
        assert_eq!(bad, vec!["([unclosed"]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "x+y=1");
        assert_eq!(out[1].text, "a=b");
    }

    #[test]
    fn ignore_regions_whites_out_normalized_rect() {
        let mut rgba = vec![7u8; 10 * 10 * 4];
        apply_ignore_regions_rgba(&mut rgba, 10, 10, &[[0.2, 0.2, 0.5, 0.5]]);
        let at = |x: usize, y: usize| &rgba[(y * 10 + x) * 4..(y * 10 + x) * 4 + 4];
        assert_eq!(at(2, 2), &[255, 255, 255, 255]);
        assert_eq!(at(1, 2), &[7, 7, 7, 7]);
    }

    #[test]
    fn qr_roundtrip_and_dual_pdf_bytes_ascii() {
        let png = make_qr_png("Rumi Core QR 42", 6).unwrap();
        let decoded = scan_qr_bytes(&png).unwrap();
        assert!(decoded.iter().any(|t| t == "Rumi Core QR 42"));

        let line = oline("Hello PDF", 10.0);
        let (pdf, _stats) = export_dual_pdf_bytes(&[(png, vec![line])], &[]).unwrap();
        assert!(is_pdf_bytes(&pdf));
    }
}
