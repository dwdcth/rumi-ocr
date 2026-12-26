//! 识别后处理（P2 #11 排版解析 + #12 忽略规则）：纯函数，无引擎依赖。
//!
//! 对齐 Umi-OCR 的"排版解析"输出策略，并扩展多栏分块：
//! - [`Layout::ByLine`]：逐行输出（默认，等于不合并）；
//! - [`Layout::MergePara`]：全部行合并成一个段落；
//! - [`Layout::NaturalPara`]：按行间垂直间距聚类分段（间距 > 行高 × 0.8 视为分段），
//!   段内合并规则与 MergePara 相同；
//! - [`Layout::MultiCol`]：递归 X-Y Cut 按竖向空白沟槽切分双列/多列（自动兼容跨栏标题/页脚），
//!   每栏输出为一条结果，栏内按视觉行从上到下、同行从左到右排列并保留换行。
//!
//! 合并拼接规则：两段文本相连时，若前段末字符与后段首字符**都是 CJK**
//! （统一表意文字 / 假名 / 谚文 / 中文标点 / 全角形式）则直接相连，
//! 否则插入一个空格（拉丁词间需要分隔，如"你好 World"）。
//!
//! 忽略规则：[`PostRules::ignore_regex`] 中任一正则对整行文本命中
//! （`is_match` 搜索语义，可用 `^…$` 锚定全行）的行被剔除并计入
//! [`Processed::ignored`]；编译失败的正则跳过并记入 [`Processed::bad_regex`]。

use crate::OcrLine;
use regex::Regex;

/// 排版解析策略（Umi"文本后处理"输出策略 + 多栏分块）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// 逐行输出（默认）
    #[default]
    ByLine,
    /// 全部行合并成一个段落
    MergePara,
    /// 按行垂直间距聚类分段
    NaturalPara,
    /// 递归 X-Y Cut 双列/多列按栏分块（每栏一条，栏内保留换行）
    MultiCol,
}

/// 后处理规则（忽略规则）。
#[derive(Debug, Clone, Default)]
pub struct PostRules {
    /// 忽略正则列表：任一正则整行命中的行被剔除。
    /// 编译失败项被忽略，并在 [`Processed::bad_regex`] 上报原文。
    pub ignore_regex: Vec<String>,
}

/// 后处理结果。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Processed {
    /// 输出文本：ByLine 时与保留行一一对应；两种合并模式下每段一条。
    pub texts: Vec<String>,
    /// 被忽略规则剔除的行数
    pub ignored: usize,
    /// 编译失败、被跳过的正则原文（与 [`PostRules::ignore_regex`] 顺序无关）
    pub bad_regex: Vec<String>,
    /// 每条输出对应的**输入** `lines` 下标（保持输入顺序；过滤后下标会错位，
    /// 故用原始下标，供调用方回填 box/score 而不必复制分组逻辑）：
    /// ByLine 时一一对应，合并模式下是段内成员的原始下标。
    pub groups: Vec<Vec<usize>>,
}

/// 识别后处理：先按忽略规则过滤行，再按排版策略合并/分段。
pub fn postprocess(lines: &[OcrLine], layout: Layout, rules: &PostRules) -> Processed {
    let (regexes, bad_regex) = compile_rules(rules);
    let mut ignored = 0usize;
    // 过滤后仍保留 (原始下标, 行) 对：分组要映射回原始下标
    let kept: Vec<(usize, &OcrLine)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            let hit = regexes.iter().any(|re| re.is_match(&l.text));
            if hit {
                ignored += 1;
            }
            !hit
        })
        .collect();

    let (groups, texts): (Vec<Vec<usize>>, Vec<String>) = match layout {
        Layout::ByLine => {
            let gs: Vec<Vec<usize>> = kept.iter().map(|(i, _)| vec![*i]).collect();
            let ts = gs
                .iter()
                .map(|g| join_paragraph(g.iter().map(|&i| lines[i].text.as_str())))
                .collect();
            (gs, ts)
        }
        Layout::MergePara => {
            let gs: Vec<Vec<usize>> = if kept.is_empty() {
                Vec::new()
            } else {
                vec![kept.iter().map(|(i, _)| *i).collect()]
            };
            let ts = gs
                .iter()
                .map(|g| join_paragraph(g.iter().map(|&i| lines[i].text.as_str())))
                .collect();
            (gs, ts)
        }
        Layout::NaturalPara => {
            let mut gs: Vec<Vec<usize>> = Vec::new();
            for (k, (idx, line)) in kept.iter().enumerate() {
                let same_para = k > 0 && !paragraph_break(kept[k - 1].1, line);
                if same_para {
                    gs.last_mut().expect("k > 0 时首段已建").push(*idx);
                } else {
                    gs.push(vec![*idx]);
                }
            }
            let ts = gs
                .iter()
                .map(|g| join_paragraph(g.iter().map(|&i| lines[i].text.as_str())))
                .collect();
            (gs, ts)
        }
        Layout::MultiCol => split_columns_with_text(&kept),
    };

    Processed { texts, ignored, bad_regex, groups }
}

/// 编译忽略正则：缓存最近一组规则，避免多页 PDF 每页重复编译 Regex。
fn compile_rules(rules: &PostRules) -> (Vec<Regex>, Vec<String>) {
    use std::sync::{Mutex, OnceLock};

    type Cache = (Vec<String>, Vec<Regex>, Vec<String>);
    static CACHE: OnceLock<Mutex<Option<Cache>>> = OnceLock::new();

    if rules.ignore_regex.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((pats, ok, bad)) = guard.as_ref()
        && pats.as_slice() == rules.ignore_regex.as_slice()
    {
        return (ok.clone(), bad.clone());
    }
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    for pat in &rules.ignore_regex {
        match Regex::new(pat) {
            Ok(re) => ok.push(re),
            Err(_) => bad.push(pat.clone()),
        }
    }
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((rules.ignore_regex.clone(), ok.clone(), bad.clone()));
    }
    (ok, bad)
}

/// 相邻两行是否应分段：**真实行间隙**（上一行最低点 → 下一行最高点）
/// > 行高 × 0.8。行高取两行 y 向跨度的较大者（对轻微倾斜 / 不均匀框更稳）。
///
/// 陷阱（曾实现错）：不能用行**中心距**——正常行距下中心距 ≈ 1.2~1.5×行高，
/// 恒大于 0.8 阈值，会把同段每一行都断成单段（自然分段退化成按行输出）。
/// 行框重叠（间隙 ≤ 0）视为同段。
fn paragraph_break(prev: &OcrLine, next: &OcrLine) -> bool {
    let (top0, bot0) = line_y_extent(&prev.r#box);
    let (top1, bot1) = line_y_extent(&next.r#box);
    let h = (bot0 - top0).max(bot1 - top1);
    (top1 - bot0).max(0.0) > h * 0.8
}

/// 四点框的 y 范围（最高点 / 最低点）。
fn line_y_extent(b: &[[f32; 2]; 4]) -> (f32, f32) {
    let ys = [b[0][1], b[1][1], b[2][1], b[3][1]];
    let min = ys.iter().cloned().fold(f32::INFINITY, f32::min);
    let max = ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    (min, max)
}

#[derive(Clone, Copy)]
struct BoxItem<'a> {
    orig_idx: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    text: &'a str,
}

impl BoxItem<'_> {
    fn cx(self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }
    fn cy(self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }
    fn h(self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }
}

fn box_item<'a>(orig_idx: usize, line: &'a OcrLine) -> BoxItem<'a> {
    let xs = [
        line.r#box[0][0],
        line.r#box[1][0],
        line.r#box[2][0],
        line.r#box[3][0],
    ];
    let ys = [
        line.r#box[0][1],
        line.r#box[1][1],
        line.r#box[2][1],
        line.r#box[3][1],
    ];
    BoxItem {
        orig_idx,
        x0: xs.into_iter().fold(f32::INFINITY, f32::min),
        y0: ys.into_iter().fold(f32::INFINITY, f32::min),
        x1: xs.into_iter().fold(f32::NEG_INFINITY, f32::max),
        y1: ys.into_iter().fold(f32::NEG_INFINITY, f32::max),
        text: line.text.as_str(),
    }
}

fn median_height(items: &[BoxItem<'_>]) -> f32 {
    let mut hs: Vec<f32> = items.iter().map(|it| it.h()).filter(|&h| h > 0.0).collect();
    if hs.is_empty() {
        return 1.0;
    }
    hs.sort_by(f32::total_cmp);
    hs[hs.len() / 2]
}

fn merge_intervals(mut intervals: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    if intervals.is_empty() {
        return Vec::new();
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged = vec![intervals[0]];
    for (s, e) in intervals.into_iter().skip(1) {
        let last = merged.last_mut().expect("merged 非空");
        if s <= last.1 {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    merged
}

/// 按中心 Y 聚类计算不同视觉行数（用于避免单行宽间距键值对被误切为双栏）。
fn distinct_y_rows(items: &[BoxItem<'_>], med_h: f32) -> usize {
    if items.is_empty() {
        return 0;
    }
    let mut cys: Vec<f32> = items.iter().map(|it| it.cy()).collect();
    cys.sort_by(f32::total_cmp);
    let tol = med_h * 0.55;
    let mut rows = 1usize;
    let mut row_anchor = cys[0];
    for cy in cys.into_iter().skip(1) {
        if cy - row_anchor > tol {
            rows += 1;
            row_anchor = cy;
        }
    }
    rows
}

fn assign_singleton_side(
    s: BoxItem<'_>,
    left: &[BoxItem<'_>],
    right: &[BoxItem<'_>],
    med_h: f32,
) -> bool {
    let row_tol = med_h * 0.6;
    let nearest_same_row = |group: &[BoxItem<'_>]| -> Option<f32> {
        group
            .iter()
            .filter(|it| (it.cy() - s.cy()).abs() <= row_tol)
            .map(|it| {
                if s.x0 >= it.x1 {
                    s.x0 - it.x1
                } else if it.x0 >= s.x1 {
                    it.x0 - s.x1
                } else {
                    0.0
                }
            })
            .min_by(f32::total_cmp)
    };
    match (nearest_same_row(left), nearest_same_row(right)) {
        (Some(dl), Some(dr)) => dl <= dr,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => {
            let l_edge = left.iter().map(|it| it.x1).fold(f32::NEG_INFINITY, f32::max);
            let r_edge = right.iter().map(|it| it.x0).fold(f32::INFINITY, f32::min);
            (s.x0 - l_edge).abs() <= (r_edge - s.x1).abs()
        }
    }
}

fn find_best_x_cut<'a>(
    items: &[BoxItem<'a>],
    med_h: f32,
) -> Option<(Vec<BoxItem<'a>>, Vec<BoxItem<'a>>)> {
    if items.len() < 4 {
        return None;
    }
    let min_x0 = items.iter().map(|it| it.x0).fold(f32::INFINITY, f32::min);
    let max_x1 = items.iter().map(|it| it.x1).fold(f32::NEG_INFINITY, f32::max);
    let span_w = (max_x1 - min_x0).max(0.0);
    let gutter_thresh = (med_h * 1.1).max(span_w * 0.03);

    // 先聚合 X 投影区间，将孤立的单行角标/短词（仅占 1 项且不与其他行在 X 上重叠）
    // 暂时抽离，避免角标把主栏沟槽劈成"偏窄的两段"而归错栏；切完再按同行最近邻归回。
    let all_spans = merge_intervals(items.iter().map(|it| (it.x0, it.x1)).collect());
    let mut span_counts = vec![0usize; all_spans.len()];
    for it in items {
        let cx = it.cx();
        if let Some(si) = all_spans.iter().position(|&(a, b)| cx >= a && cx <= b) {
            span_counts[si] += 1;
        }
    }
    let (mut core, mut singletons) = (Vec::new(), Vec::new());
    for it in items.iter().copied() {
        let cx = it.cx();
        let is_singleton = all_spans
            .iter()
            .position(|&(a, b)| cx >= a && cx <= b)
            .is_some_and(|si| span_counts[si] == 1);
        if is_singleton {
            singletons.push(it);
        } else {
            core.push(it);
        }
    }
    let use_core = core.len() >= 4;
    let active: &[BoxItem<'a>] = if use_core { &core } else { items };
    let floating: &[BoxItem<'a>] = if use_core { &singletons } else { &[] };

    let spans = merge_intervals(active.iter().map(|it| (it.x0, it.x1)).collect());
    let mut best: Option<(f32, Vec<BoxItem<'a>>, Vec<BoxItem<'a>>)> = None;
    for w in spans.windows(2) {
        let gap_w = w[1].0 - w[0].1;
        if gap_w < gutter_thresh {
            continue;
        }
        let x_cut = (w[0].1 + w[1].0) * 0.5;
        let (left, right): (Vec<_>, Vec<_>) =
            active.iter().copied().partition(|it| it.cx() < x_cut);
        if left.len() < 2 || right.len() < 2 {
            continue;
        }
        if distinct_y_rows(&left, med_h) < 2 || distinct_y_rows(&right, med_h) < 2 {
            continue;
        }
        let ly0 = left.iter().map(|it| it.y0).fold(f32::INFINITY, f32::min);
        let ly1 = left.iter().map(|it| it.y1).fold(f32::NEG_INFINITY, f32::max);
        let ry0 = right.iter().map(|it| it.y0).fold(f32::INFINITY, f32::min);
        let ry1 = right.iter().map(|it| it.y1).fold(f32::NEG_INFINITY, f32::max);
        let y_overlap = (ly1.min(ry1) - ly0.max(ry0)).max(0.0);
        if y_overlap < med_h * 1.5 {
            continue;
        }
        if best.as_ref().is_none_or(|(bw, _, _)| gap_w > *bw) {
            best = Some((gap_w, left, right));
        }
    }
    let (_, mut left, mut right) = best?;
    for s in floating {
        if assign_singleton_side(*s, &left, &right, med_h) {
            left.push(*s);
        } else {
            right.push(*s);
        }
    }
    Some((left, right))
}

/// 当整块无竖向沟槽时，抽离宽于 `0.55 * span_w` 的跨栏标题/页脚，
/// 若剩余正文区域存在有效多栏切分，则按跨栏行把整页切成有序垂直条带。
fn split_by_spanning_bands<'a>(
    items: &[BoxItem<'a>],
    med_h: f32,
) -> Option<Vec<Vec<BoxItem<'a>>>> {
    let min_x0 = items.iter().map(|it| it.x0).fold(f32::INFINITY, f32::min);
    let max_x1 = items.iter().map(|it| it.x1).fold(f32::NEG_INFINITY, f32::max);
    let span_w = (max_x1 - min_x0).max(0.0);
    if span_w <= 0.0 {
        return None;
    }
    let wide_thresh = span_w * 0.55;
    let (mut spanning, mut body): (Vec<_>, Vec<_>) = items
        .iter()
        .copied()
        .partition(|it| (it.x1 - it.x0) > wide_thresh);
    if spanning.is_empty() || find_best_x_cut(&body, med_h).is_none() {
        return None;
    }
    // 将纵向相邻且同属跨栏区域的行合并成各自独立的带
    spanning.sort_by(|a, b| a.cy().total_cmp(&b.cy()));
    let mut bands: Vec<Vec<BoxItem<'a>>> = Vec::new();
    let mut y_cursor = f32::NEG_INFINITY;
    for sp in spanning {
        let mut before = Vec::new();
        let mut rest = Vec::new();
        for it in body {
            if it.cy() >= y_cursor && it.cy() < sp.y0 {
                before.push(it);
            } else {
                rest.push(it);
            }
        }
        body = rest;
        if !before.is_empty() {
            bands.push(before);
        }
        bands.push(vec![sp]);
        y_cursor = sp.y1;
    }
    if !body.is_empty() {
        bands.push(body);
    }
    if bands.len() <= 1 {
        return None;
    }
    Some(bands)
}

fn format_column_block(items: &[BoxItem<'_>], med_h: f32) -> (Vec<usize>, String) {
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| a.cy().total_cmp(&b.cy()).then_with(|| a.x0.total_cmp(&b.x0)));
    let tol = med_h * 0.55;
    let mut rows: Vec<(f32, Vec<BoxItem<'_>>)> = Vec::new();
    for it in sorted {
        let cy = it.cy();
        if let Some((row_cy, members)) = rows.last_mut()
            && (cy - *row_cy).abs() <= tol
        {
            let n = members.len() as f32;
            *row_cy = (*row_cy * n + cy) / (n + 1.0);
            members.push(it);
        } else {
            rows.push((cy, vec![it]));
        }
    }
    let mut group = Vec::with_capacity(items.len());
    let mut lines_out = Vec::with_capacity(rows.len());
    for (_, mut members) in rows {
        members.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut row_parts = Vec::with_capacity(members.len());
        for m in members {
            group.push(m.orig_idx);
            if !m.text.is_empty() {
                row_parts.push(m.text);
            }
        }
        if !row_parts.is_empty() {
            lines_out.push(row_parts.join(" "));
        }
    }
    (group, lines_out.join("\n"))
}

fn recursive_xy_cut(
    items: &[BoxItem<'_>],
    med_h: f32,
    depth: usize,
    out: &mut Vec<(Vec<usize>, String)>,
) {
    if items.is_empty() {
        return;
    }
    if items.len() < 4 || depth >= 6 {
        out.push(format_column_block(items, med_h));
        return;
    }
    if let Some((left, right)) = find_best_x_cut(items, med_h) {
        recursive_xy_cut(&left, med_h, depth + 1, out);
        recursive_xy_cut(&right, med_h, depth + 1, out);
        return;
    }
    if let Some(bands) = split_by_spanning_bands(items, med_h) {
        for band in bands {
            recursive_xy_cut(&band, med_h, depth + 1, out);
        }
        return;
    }
    out.push(format_column_block(items, med_h));
}

/// 递归 X-Y Cut 多栏分块：优先竖向沟槽切分（双列/三列/N 列），无竖向沟槽时
/// 仅在能暴露出多栏子区域的前提下横向切分（跨栏标题/页脚），栏内保留换行。
fn split_columns_with_text(kept: &[(usize, &OcrLine)]) -> (Vec<Vec<usize>>, Vec<String>) {
    if kept.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let items: Vec<BoxItem<'_>> = kept.iter().map(|&(i, l)| box_item(i, l)).collect();
    let any_valid_box = items.iter().any(|it| it.x1 > it.x0 && it.y1 > it.y0);
    if !any_valid_box {
        let group: Vec<usize> = items.iter().map(|it| it.orig_idx).collect();
        let text = items
            .iter()
            .map(|it| it.text)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        return (vec![group], vec![text]);
    }
    let med_h = median_height(&items);
    let mut blocks = Vec::new();
    recursive_xy_cut(&items, med_h, 0, &mut blocks);
    let (groups, texts) = blocks.into_iter().unzip();
    (groups, texts)
}

/// 段内拼接：边界两侧都是 CJK 时直接相连，否则补一个空格；空段跳过。
fn join_paragraph<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let mut s = String::new();
    for part in parts {
        if part.is_empty() {
            continue;
        }
        if !s.is_empty() {
            let prev_cjk = s.chars().next_back().is_some_and(is_cjk);
            let next_cjk = part.chars().next().is_some_and(is_cjk);
            if !(prev_cjk && next_cjk) {
                s.push(' ');
            }
        }
        s.push_str(part);
    }
    s
}

/// 是否 CJK 字符：统一表意文字（含扩展/兼容区）、日文假名、韩文谚文、
/// 中文标点与全角形式。
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x303F     // CJK 符号与标点（，。、《》）
        | 0x3040..=0x30FF   // 平假名 / 片假名
        | 0x3400..=0x4DBF   // 扩展 A
        | 0x4E00..=0x9FFF   // CJK 统一表意文字
        | 0xAC00..=0xD7AF   // 谚文音节
        | 0xF900..=0xFAFF   // 兼容表意文字
        | 0xFF00..=0xFFEF   // 全角形式（！（）ａｂｃ）
        | 0x20000..=0x2A6DF // 扩展 B
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 合成行：矩形框，左上角 (x, y)，高 h，宽固定 100。
    fn line(text: &str, y: f32) -> OcrLine {
        line_h(text, 0.0, y, 30.0)
    }

    fn line_h(text: &str, x: f32, y: f32, h: f32) -> OcrLine {
        OcrLine {
            text: text.into(),
            score: 1.0,
            r#box: [[x, y], [x + 100.0, y], [x + 100.0, y + h], [x, y + h]],
        }
    }

    fn no_rules() -> PostRules {
        PostRules::default()
    }

    #[test]
    fn by_line_outputs_one_text_per_line() {
        let lines = [line("你好", 0.0), line("World", 20.0), line("继续", 40.0)];
        let p = postprocess(&lines, Layout::ByLine, &no_rules());
        assert_eq!(p.texts, vec!["你好", "World", "继续"]);
        assert_eq!(p.groups, vec![vec![0], vec![1], vec![2]]);
        assert_eq!((p.ignored, p.bad_regex.len()), (0, 0));
    }

    #[test]
    fn merge_para_joins_cjk_lines_without_space() {
        let lines = [line("你好", 0.0), line("世界", 20.0)];
        let p = postprocess(&lines, Layout::MergePara, &no_rules());
        assert_eq!(p.texts, vec!["你好世界"]);
        assert_eq!(p.groups, vec![vec![0, 1]]);
    }

    #[test]
    fn merge_para_inserts_space_at_cjk_latin_boundary() {
        let p = postprocess(&[line("你好", 0.0), line("World", 20.0)], Layout::MergePara, &no_rules());
        assert_eq!(p.texts, vec!["你好 World"]);
        let p = postprocess(&[line("Hello", 0.0), line("世界", 20.0)], Layout::MergePara, &no_rules());
        assert_eq!(p.texts, vec!["Hello 世界"]);
        // 两个拉丁行也要空格
        let p = postprocess(&[line("Rumi", 0.0), line("OCR", 20.0)], Layout::MergePara, &no_rules());
        assert_eq!(p.texts, vec!["Rumi OCR"]);
    }

    #[test]
    fn natural_para_clusters_by_vertical_gap() {
        // 真实几何：行高 30、行距 40（间隙 10 ≤ 阈值 24 → 同段）；
        // 段间：上行底 110 → 下行顶 170（间隙 60 > 24 → 断段）。
        // 注意行距 40 > 行高 30：若误用"中心距"判定（旧 bug），40 > 24 会把
        // 同段也逐行断开——本用例即该回归的守卫。
        let lines = [
            line("你好", 0.0),    // 占 0..30
            line("世界", 40.0),   // 占 40..70，间隙 10
            line("继续", 80.0),   // 占 80..110，间隙 10
            line("abc", 170.0),   // 间隙 60 → 新段
            line("def", 210.0),   // 间隙 10
        ];
        let p = postprocess(&lines, Layout::NaturalPara, &no_rules());
        assert_eq!(p.groups, vec![vec![0, 1, 2], vec![3, 4]]);
        assert_eq!(p.texts, vec!["你好世界继续", "abc def"]);
    }

    #[test]
    fn natural_para_gap_exactly_at_threshold_stays_merged() {
        // 行高 40 → 阈值 32；间隙恰为 32（上行底 40 → 下行顶 72），不大于 → 仍是一段
        let lines = [line_h("上", 0.0, 0.0, 40.0), line_h("海", 0.0, 72.0, 40.0)];
        let p = postprocess(&lines, Layout::NaturalPara, &no_rules());
        assert_eq!(p.groups, vec![vec![0, 1]]);
        assert_eq!(p.texts, vec!["上海"]);
    }

    #[test]
    fn natural_para_overlapping_boxes_stay_merged() {
        // 行框轻微重叠（下行顶 25 < 上行底 30）：间隙 ≤ 0 视为同段
        let lines = [line_h("甲", 0.0, 0.0, 30.0), line_h("乙", 0.0, 25.0, 30.0)];
        let p = postprocess(&lines, Layout::NaturalPara, &no_rules());
        assert_eq!(p.groups, vec![vec![0, 1]]);
        assert_eq!(p.texts, vec!["甲乙"]);
    }

    #[test]
    fn natural_para_zero_boxes_stay_one_paragraph() {
        // 插件路径可能给全零占位框：间距 0、行高 0 → 0 > 0 不成立 → 全并一段
        let zero = OcrLine { text: "a".into(), score: 1.0, r#box: [[0.0; 2]; 4] };
        let two = [zero, OcrLine { text: "b".into(), score: 1.0, r#box: [[0.0; 2]; 4] }];
        let p = postprocess(&two, Layout::NaturalPara, &no_rules());
        assert_eq!(p.texts, vec!["a b"]);
    }

    #[test]
    fn ignore_regex_drops_matched_lines_and_counts() {
        let lines = [line("keep me", 0.0), line("SECRET line", 20.0), line("ok", 40.0)];
        let rules = PostRules { ignore_regex: vec!["SECRET".into()] };
        let p = postprocess(&lines, Layout::ByLine, &rules);
        assert_eq!(p.texts, vec!["keep me", "ok"]);
        assert_eq!(p.groups, vec![vec![0], vec![2]]);
        assert_eq!(p.ignored, 1);
        assert!(p.bad_regex.is_empty());
    }

    #[test]
    fn bad_regex_reported_and_good_ones_still_applied() {
        let lines = [line("one", 0.0), line("SECRET", 20.0)];
        let rules = PostRules { ignore_regex: vec!["([unclosed".into(), "SECRET".into()] };
        let p = postprocess(&lines, Layout::ByLine, &rules);
        assert_eq!(p.bad_regex, vec!["([unclosed"]);
        assert_eq!(p.texts, vec!["one"]);
        assert_eq!(p.ignored, 1);
    }

    #[test]
    fn ignore_runs_before_layout_merge() {
        // 过滤先行：被剔除的行不参与合并，groups 记录的是原始下标
        let lines = [line("删掉", 0.0), line("下一行", 20.0)];
        let rules = PostRules { ignore_regex: vec!["^删".into()] };
        let p = postprocess(&lines, Layout::MergePara, &rules);
        assert_eq!(p.texts, vec!["下一行"]);
        assert_eq!(p.groups, vec![vec![1]]);
        assert_eq!(p.ignored, 1);
    }

    #[test]
    fn empty_input_yields_empty_output() {
        let p = postprocess(&[], Layout::MergePara, &no_rules());
        assert_eq!(p, Processed::default());
    }

    fn box_line(text: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> OcrLine {
        OcrLine {
            text: text.into(),
            score: 1.0,
            r#box: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
        }
    }

    #[test]
    fn multi_col_splits_two_column_settings_layout() {
        // 模拟 macOS 系统设置双栏截图（输入故意按 y 混排），
        // 左栏含同行的 "有软件更新可用" + 角标 "1"，右栏独立。
        let lines = [
            box_line("录屏与系统录音", 440.0, 20.0, 620.0, 50.0),
            box_line("搜索", 50.0, 80.0, 110.0, 108.0),
            box_line("瞩目", 400.0, 90.0, 460.0, 118.0),
            box_line("shan tom", 70.0, 140.0, 170.0, 168.0),
            box_line("BetterDisplay", 400.0, 150.0, 540.0, 178.0),
            box_line("有软件更新可用", 30.0, 220.0, 180.0, 248.0),
            box_line("1", 265.0, 222.0, 285.0, 246.0),
            box_line("Google Chrome", 400.0, 220.0, 560.0, 248.0),
            box_line("Wi-Fi", 50.0, 290.0, 110.0, 318.0),
            box_line("Rumi OCR", 400.0, 290.0, 510.0, 318.0),
            box_line("桌面与程序坞", 50.0, 360.0, 180.0, 388.0),
            box_line("仅系统录音", 360.0, 365.0, 480.0, 393.0),
        ];
        let p = postprocess(&lines, Layout::MultiCol, &no_rules());
        assert_eq!(p.texts.len(), 2, "应切分为左右 2 栏：{:?}", p.texts);
        assert_eq!(
            p.texts[0],
            "搜索\nshan tom\n有软件更新可用 1\nWi-Fi\n桌面与程序坞"
        );
        assert_eq!(
            p.texts[1],
            "录屏与系统录音\n瞩目\nBetterDisplay\nGoogle Chrome\nRumi OCR\n仅系统录音"
        );
    }

    #[test]
    fn multi_col_splits_three_columns() {
        let lines = [
            box_line("A1", 20.0, 20.0, 120.0, 50.0),
            box_line("B1", 260.0, 20.0, 360.0, 50.0),
            box_line("C1", 500.0, 20.0, 600.0, 50.0),
            box_line("A2", 20.0, 80.0, 120.0, 110.0),
            box_line("B2", 260.0, 80.0, 360.0, 110.0),
            box_line("C2", 500.0, 80.0, 600.0, 110.0),
        ];
        let p = postprocess(&lines, Layout::MultiCol, &no_rules());
        assert_eq!(p.texts, vec!["A1\nA2", "B1\nB2", "C1\nC2"]);
    }

    #[test]
    fn multi_col_handles_spanning_header_and_footer() {
        let lines = [
            box_line("全宽大标题横跨双栏", 40.0, 10.0, 620.0, 46.0),
            box_line("左1", 40.0, 80.0, 220.0, 110.0),
            box_line("右1", 400.0, 80.0, 600.0, 110.0),
            box_line("左2", 40.0, 130.0, 220.0, 160.0),
            box_line("右2", 400.0, 130.0, 600.0, 160.0),
            box_line("全宽页脚说明文字", 40.0, 200.0, 620.0, 230.0),
        ];
        let p = postprocess(&lines, Layout::MultiCol, &no_rules());
        assert_eq!(
            p.texts,
            vec!["全宽大标题横跨双栏", "左1\n左2", "右1\n右2", "全宽页脚说明文字"]
        );
    }

    #[test]
    fn multi_col_keeps_single_column_as_one_block() {
        let lines = [
            box_line("第一行文字", 20.0, 10.0, 220.0, 40.0),
            box_line("第二行文字", 20.0, 80.0, 220.0, 110.0),
            box_line("第三行文字", 20.0, 190.0, 220.0, 220.0),
        ];
        let p = postprocess(&lines, Layout::MultiCol, &no_rules());
        assert_eq!(p.texts, vec!["第一行文字\n第二行文字\n第三行文字"]);
    }
}
