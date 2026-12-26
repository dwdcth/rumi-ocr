//! axum 0.8 路由与生命周期（复用 `rumi-core`）。
//!
//! 路由：
//! - `GET /`：浏览器（`Accept: text/html`）返回内嵌离线 Web UI，API 客户端（及 `?format=json`）返回状态 JSON
//! - `GET /api`：状态 JSON（恒为 JSON，不鉴权）
//! - `GET /web`、`GET /assets/app.css`、`GET /assets/app.js`、`GET /favicon.svg`：内嵌 Web UI 资源
//! - `POST /api/ocr`：图片 / PDF（base64 或 path）、`layout`/`rule`、`ignore`、`formula`、`ignore_regions`、`with_qr`
//! - `POST /api/pdf/dual`：导出双层可搜索 PDF（`pages` 或 `pdf_base64`）
//! - `POST /api/qr/scan` / `POST /api/qr/make`：二维码扫码与生成
//! - `GET /api/settings` / `POST /api/settings`：读取/同步 `config.toml`（不回传明文 token）
//! - `GET /api/plugins` / `POST /api/plugins/native` / `GET /api/plugins/{name}` / `POST /api/plugins/{name}`
//! - `GET /api/logs`：查看或下载运行日志
//! - `POST /api/translate` / `POST /api/translate/doc` / `POST /api/translate/doc_upload`
//! - `GET /api/translate/models` / `POST /api/translate/models/install` / `POST /api/translate/models/remove`

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::config::default_config_path;
use crate::dispatch::{OcrInput, Recognizer, UmiLine};
use crate::web;
use rumi_core::pipeline::{self, OcrRequestOpts};
use rumi_core::settings::{MAX_IGNORE_REGIONS, Settings};
use rumi_ocr::postprocess::Layout;

/// 请求体大小上限（64 MiB，容纳多页 PDF / 4K 图像 base64 上传）。
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_LOG_TAIL: usize = 64 * 1024;
const MAX_LOG_TAIL: usize = 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub rec: Arc<Recognizer>,
}

pub fn build_router(rec: Arc<Recognizer>) -> Router {
    Router::new()
        .route("/", get(root))
        .route("/api", get(status))
        .route("/web", get(web::index_html))
        .route("/assets/app.css", get(web::asset_css))
        .route("/assets/app.js", get(web::asset_js))
        .route("/favicon.svg", get(web::favicon_svg))
        .route("/api/ocr", post(api_ocr))
        .route("/api/pdf/dual", post(api_pdf_dual))
        .route("/api/qr/scan", post(api_qr_scan))
        .route("/api/qr/make", post(api_qr_make))
        .route("/api/settings", get(api_settings_get).post(api_settings_set))
        .route("/api/plugins", get(api_plugins_list))
        .route("/api/plugins/native", post(api_plugins_native))
        .route(
            "/api/plugins/{name}",
            get(api_plugin_info).post(api_plugin_save),
        )
        .route("/api/logs", get(api_logs))
        .route("/api/translate", post(api_translate))
        .route("/api/translate/doc", post(api_translate_doc))
        .route("/api/translate/doc_upload", post(api_translate_doc_upload))
        .route("/api/translate/models", get(api_translate_models))
        .route(
            "/api/translate/models/install",
            post(api_translate_models_install),
        )
        .route(
            "/api/translate/models/remove",
            post(api_translate_models_remove),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(AppState { rec })
}

fn check_auth(
    st: &AppState,
    q: &HashMap<String, String>,
    headers: &HeaderMap,
) -> Option<Response> {
    let cfg = st.rec.config();
    let expect = cfg.token()?;
    let given = q.get("token").map(String::as_str).or_else(|| {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
    });
    if given != Some(expect) {
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "code": 102, "data": "token 校验失败" })),
            )
                .into_response(),
        );
    }
    None
}

fn status_json(st: &AppState) -> Json<Value> {
    let cfg = st.rec.config();
    let s = cfg.settings();
    Json(json!({
        "status": "ok",
        "app": "Rumi",
        "version": env!("CARGO_PKG_VERSION"),
        "engine": st.rec.engine_now().label(),
        "port": cfg.port(),
        "token_auth": cfg.token().is_some(),
        "uptime_s": st.rec.started.elapsed().as_secs(),
        "formula_mode": s.formula_mode,
        "layout": s.layout,
    }))
}

fn sanitized_settings_json(st: &AppState, s: &Settings) -> Value {
    json!({
        "engine": s.engine,
        "http_port": s.http_port,
        "lang": s.lang,
        "theme": s.theme,
        "layout": s.layout,
        "ignore_rules": s.ignore_rules,
        "ignore_regions": s.ignore_regions,
        "formula_mode": s.formula_mode,
        "token_auth": s.token_opt().is_some(),
        "active_worker_pid": st.rec.backend().active_worker_pid(),
        "translate": {
            "engine": s.translate.engine,
            "compute": s.translate.compute,
            "polish": s.translate.polish,
            "auto_ocr": s.translate.auto_ocr,
            "last_from": s.translate.last_from,
            "last_to": s.translate.last_to,
            "doc_layout": s.translate.doc_layout,
            "deepl_pro": s.translate.deepl_pro,
            "deeplx_url": s.translate.deeplx_url,
            "openai_base_url": s.translate.openai_base_url,
            "openai_model": s.translate.openai_model,
            "has_deepl_key": !s.translate.deepl_api_key.is_empty(),
            "has_openai_key": !s.translate.openai_api_key.is_empty(),
            "glossary": s.translate.glossary,
            "mirror_argos": s.translate.mirror_argos,
            "mirror_hf": s.translate.mirror_hf,
            "mirror_github": s.translate.mirror_github,
        },
    })
}

async fn root(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let force_json = q
        .get("format")
        .is_some_and(|v| v.eq_ignore_ascii_case("json"));
    let mut resp = if !force_json && web::accept_wants_html(&headers) {
        web::index_html().await
    } else {
        status_json(&st).into_response()
    };
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    resp
}

async fn status(State(st): State<AppState>) -> Json<Value> {
    status_json(&st)
}

#[derive(Deserialize, Default)]
struct OcrBody {
    base64: Option<String>,
    path: Option<String>,
    filename: Option<String>,
    layout: Option<String>,
    rule: Option<String>,
    #[serde(default)]
    ignore: Vec<String>,
    formula: Option<bool>,
    #[serde(default)]
    ignore_regions: Vec<[f32; 4]>,
    #[serde(default)]
    with_qr: bool,
}

async fn api_ocr(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }

    let parsed: OcrBody = match tokio::task::spawn_blocking(move || {
        serde_json::from_slice::<OcrBody>(&body)
    })
    .await
    {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => return umi_error(format!("请求体不是合法 JSON：{e}")),
        Err(e) => return umi_error(format!("请求体解析任务失败：{e}")),
    };
    let input = if let Some(b64) = parsed.base64.filter(|s| !s.trim().is_empty()) {
        OcrInput::Base64(b64)
    } else if let Some(p) = parsed.path.filter(|s| !s.trim().is_empty()) {
        OcrInput::Path(p)
    } else {
        return umi_error("缺少参数：需要 base64 或 path 之一");
    };

    if parsed.ignore_regions.len() > MAX_IGNORE_REGIONS {
        return umi_error(format!("ignore_regions 最多 {MAX_IGNORE_REGIONS} 个"));
    }

    let layout_s = parsed.layout.as_deref().filter(|s| !s.is_empty());
    let rule_s = parsed.rule.as_deref().filter(|s| !s.is_empty());
    let (chosen, origin) = match (layout_s, rule_s) {
        (Some(l), Some(r)) if l != r => {
            return umi_error(format!(
                "layout 与 rule 参数冲突：{l:?} ≠ {r:?}（rule 是 layout 的别名，二者只能传其一或保持一致）"
            ));
        }
        (Some(l), _) => (l, "layout"),
        (None, Some(r)) => (r, "rule"),
        (None, None) => ("", "layout"),
    };
    let layout = if chosen.is_empty() {
        Layout::ByLine
    } else {
        match pipeline::parse_layout_strict(chosen) {
            Some(l) => l,
            None => {
                return umi_error(format!(
                    "非法 {origin}：{chosen}（可选 by_line / merge_para / natural_para / multi_col）"
                ));
            }
        }
    };

    let opts = OcrRequestOpts {
        layout,
        ignore: parsed.ignore,
        formula: parsed.formula,
        ignore_regions: parsed.ignore_regions,
        with_qr: parsed.with_qr,
    };
    let filename = parsed.filename;
    let rec = st.rec.clone();
    match tokio::task::spawn_blocking(move || rec.recognize_full(input, filename.as_deref(), &opts))
        .await
    {
        Ok(Ok(outcome)) => {
            let count = outcome.lines.len();
            rumi_core::logger::info(
                "server",
                format!(
                    "ocr ok count={count} ignored={} qr={} pages={}",
                    outcome.ignored,
                    outcome.qr.len(),
                    outcome.pages.len()
                ),
            );
            let mut body = json!({
                "code": 100,
                "data": outcome.lines,
                "count": count,
                "ignored": outcome.ignored,
            });
            if !outcome.bad_regex.is_empty() {
                body["bad_regex"] = json!(outcome.bad_regex);
            }
            if !outcome.qr.is_empty() {
                body["qr"] = json!(outcome.qr);
            }
            if !outcome.pages.is_empty() {
                body["pages"] = json!(outcome.pages);
            }
            Json(body).into_response()
        }
        Ok(Err(msg)) => umi_error(msg),
        Err(e) => umi_error(format!("识别任务失败：{e}")),
    }
}

#[derive(Deserialize)]
struct DualPdfPageInput {
    base64: String,
    lines: Vec<UmiLine>,
}

#[derive(Deserialize, Default)]
struct DualPdfBody {
    pages: Option<Vec<DualPdfPageInput>>,
    pdf_base64: Option<String>,
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default)]
    ignore_regions: Vec<[f32; 4]>,
    filename: Option<String>,
}

fn safe_pdf_download_name(raw: Option<&str>) -> String {
    let stem = raw
        .and_then(|s| std::path::Path::new(s).file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("rumi");
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_matches('.');
    let clean = if clean.is_empty() { "rumi" } else { clean };
    format!("{clean}.searchable.pdf")
}

async fn api_pdf_dual(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }

    let parsed: DualPdfBody = match tokio::task::spawn_blocking(move || {
        serde_json::from_slice::<DualPdfBody>(&body)
    })
    .await
    {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => return bad_request(format!("请求体不是合法 JSON：{e}")),
        Err(e) => return bad_request(format!("请求体解析任务失败：{e}")),
    };
    if parsed.ignore_regions.len() > MAX_IGNORE_REGIONS {
        return bad_request(format!("ignore_regions 最多 {MAX_IGNORE_REGIONS} 个"));
    }
    let dl_name = safe_pdf_download_name(parsed.filename.as_deref());
    let backend = st.rec.backend().clone();

    let res = tokio::task::spawn_blocking(move || {
        if let Some(pdf_b64) = parsed.pdf_base64.filter(|s| !s.trim().is_empty()) {
            let pdf_bytes = pipeline::decode_base64_payload(&pdf_b64)?;
            backend.export_dual_pdf_from_pdf_bytes(
                &pdf_bytes,
                &parsed.ignore,
                &parsed.ignore_regions,
            )
        } else if let Some(pages_in) = parsed.pages.filter(|p| !p.is_empty()) {
            let mut pages = Vec::with_capacity(pages_in.len());
            for p in pages_in {
                let bytes = pipeline::decode_base64_payload(&p.base64)?;
                let png = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    bytes
                } else {
                    let img = rumi_ocr::load_frame_from_bytes(&bytes).map_err(|e| e.to_string())?;
                    pipeline::frame_to_png(&img)?
                };
                pages.push((png, p.lines));
            }
            backend.export_dual_pdf_from_pages(&pages, &parsed.ignore)
        } else {
            Err("缺少参数：需要 pages 或 pdf_base64 之一".into())
        }
    })
    .await;

    match res {
        Ok(Ok((pdf_bytes, stats))) => {
            rumi_core::logger::info(
                "server",
                format!(
                    "pdf/dual ok bytes={} written={} skipped={}",
                    pdf_bytes.len(),
                    stats.written,
                    stats.skipped
                ),
            );
            let mut resp = (StatusCode::OK, pdf_bytes).into_response();
            let h = resp.headers_mut();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/pdf"),
            );
            if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{dl_name}\"")) {
                h.insert(header::CONTENT_DISPOSITION, v);
            }
            if let Ok(v) = HeaderValue::from_str(&stats.written.to_string()) {
                h.insert("x-rumi-written", v);
            }
            if let Ok(v) = HeaderValue::from_str(&stats.skipped.to_string()) {
                h.insert("x-rumi-skipped", v);
            }
            resp
        }
        Ok(Err(msg)) => bad_request(msg),
        Err(e) => bad_request(format!("双层 PDF 任务失败：{e}")),
    }
}

#[derive(Deserialize)]
struct QrScanBody {
    base64: String,
}

async fn api_qr_scan(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }

    let parsed: QrScanBody = match tokio::task::spawn_blocking(move || {
        serde_json::from_slice::<QrScanBody>(&body)
    })
    .await
    {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => return umi_error(format!("请求体不是合法 JSON：{e}")),
        Err(e) => return umi_error(format!("请求体解析任务失败：{e}")),
    };
    let backend = st.rec.backend().clone();
    match tokio::task::spawn_blocking(move || {
        let bytes = pipeline::decode_base64_payload(&parsed.base64)?;
        backend.scan_qr_bytes(&bytes)
    })
    .await
    {
        Ok(Ok(texts)) => Json(json!({ "code": 100, "data": texts })).into_response(),
        Ok(Err(msg)) => umi_error(msg),
        Err(e) => umi_error(format!("扫码任务失败：{e}")),
    }
}

#[derive(Deserialize)]
struct QrMakeBody {
    text: String,
    scale: Option<u8>,
}

async fn api_qr_make(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }

    let parsed: QrMakeBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return bad_request(format!("请求体不是合法 JSON：{e}")),
    };
    let scale = parsed.scale.unwrap_or(8);
    if !(1..=32).contains(&scale) {
        return bad_request("scale 需在 1..=32 之间");
    }
    if parsed.text.is_empty() {
        return bad_request("text 不能为空");
    }
    let backend = st.rec.backend().clone();
    match tokio::task::spawn_blocking(move || backend.make_qr_png(&parsed.text, scale)).await {
        Ok(Ok(png)) => {
            let mut resp = (StatusCode::OK, png).into_response();
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
            resp
        }
        Ok(Err(msg)) => bad_request(msg),
        Err(e) => bad_request(format!("二维码生成任务失败：{e}")),
    }
}

async fn api_settings_get(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    let s = st.rec.backend().load_settings();
    Json(json!({ "code": 100, "settings": sanitized_settings_json(&st, &s) })).into_response()
}

#[derive(Deserialize, Default)]
struct TranslateSettingsPatch {
    engine: Option<String>,
    compute: Option<String>,
    polish: Option<bool>,
    auto_ocr: Option<bool>,
    last_from: Option<String>,
    last_to: Option<String>,
    doc_layout: Option<String>,
    deepl_api_key: Option<String>,
    deepl_pro: Option<bool>,
    deeplx_url: Option<String>,
    openai_base_url: Option<String>,
    openai_api_key: Option<String>,
    openai_model: Option<String>,
    glossary: Option<String>,
    mirror_argos: Option<String>,
    mirror_hf: Option<String>,
    mirror_github: Option<String>,
}

#[derive(Deserialize, Default)]
struct SettingsPatchBody {
    engine: Option<String>,
    layout: Option<String>,
    ignore_rules: Option<Vec<String>>,
    ignore_regions: Option<Vec<[f32; 4]>>,
    formula_mode: Option<bool>,
    lang: Option<String>,
    theme: Option<String>,
    translate: Option<TranslateSettingsPatch>,
}

async fn api_settings_set(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }

    let patch: SettingsPatchBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return umi_error(format!("请求体不是合法 JSON：{e}")),
    };
    if let Some(ref l) = patch.layout
        && pipeline::parse_layout_strict(l).is_none()
    {
        return umi_error(format!(
            "非法 layout：{l}（可选 by_line / merge_para / natural_para / multi_col）"
        ));
    }
    if let Some(ref regs) = patch.ignore_regions
        && regs.len() > MAX_IGNORE_REGIONS
    {
        return umi_error(format!("ignore_regions 最多 {MAX_IGNORE_REGIONS} 个"));
    }

    let drop_worker = patch
        .engine
        .as_deref()
        .is_some_and(|e| e.trim() == "native");
    let be_save = st.rec.backend().clone();
    let res = tokio::task::spawn_blocking(move || {
        be_save.update_settings(|s| {
            if let Some(e) = patch.engine {
                s.engine = e.trim().to_string();
            }
            if let Some(l) = patch.layout {
                s.layout = l;
            }
            if let Some(r) = patch.ignore_rules {
                s.ignore_rules = r
                    .into_iter()
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect();
            }
            if let Some(regs) = patch.ignore_regions {
                s.ignore_regions = regs;
            }
            if let Some(fm) = patch.formula_mode {
                s.formula_mode = fm;
            }
            if let Some(lang) = patch.lang {
                s.lang = lang;
            }
            if let Some(theme) = patch.theme
                && (theme == "light" || theme == "dark")
            {
                s.theme = theme;
            }
            if let Some(tr) = patch.translate {
                if let Some(v) = tr.engine { s.translate.engine = v; }
                if let Some(v) = tr.compute { s.translate.compute = v; }
                if let Some(v) = tr.polish { s.translate.polish = v; }
                if let Some(v) = tr.auto_ocr { s.translate.auto_ocr = v; }
                if let Some(v) = tr.last_from { s.translate.last_from = v; }
                if let Some(v) = tr.last_to { s.translate.last_to = v; }
                if let Some(v) = tr.doc_layout { s.translate.doc_layout = v; }
                if let Some(v) = tr.deepl_api_key { s.translate.deepl_api_key = v; }
                if let Some(v) = tr.deepl_pro { s.translate.deepl_pro = v; }
                if let Some(v) = tr.deeplx_url { s.translate.deeplx_url = v; }
                if let Some(v) = tr.openai_base_url { s.translate.openai_base_url = v; }
                if let Some(v) = tr.openai_api_key { s.translate.openai_api_key = v; }
                if let Some(v) = tr.openai_model { s.translate.openai_model = v; }
                if let Some(v) = tr.glossary { s.translate.glossary = v; }
                if let Some(v) = tr.mirror_argos { s.translate.mirror_argos = v; }
                if let Some(v) = tr.mirror_hf { s.translate.mirror_hf = v; }
                if let Some(v) = tr.mirror_github { s.translate.mirror_github = v; }
            }
            Ok(())
        })
    })
    .await
    .map_err(|e| format!("保存设置任务失败：{e}"))
    .and_then(|r| r);

    match res {
        Ok(updated) => {
            if drop_worker {
                let be = st.rec.backend().clone();
                let _ = tokio::task::spawn_blocking(move || be.drop_plugin_worker()).await;
            }
            let bad = rumi_core::settings::bad_ignore_rules(&updated.ignore_rules);
            rumi_core::logger::info("server", format!("settings updated engine={}", updated.engine));
            Json(json!({
                "code": 100,
                "settings": sanitized_settings_json(&st, &updated),
                "bad_regex": bad,
            }))
            .into_response()
        }
        Err(e) => umi_error(e),
    }
}

async fn api_plugins_list(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    let backend = st.rec.backend().clone();
    match tokio::task::spawn_blocking(move || {
        (
            backend.engine_now().label(),
            backend.active_worker_pid(),
            backend.list_plugins(),
        )
    })
    .await
    {
        Ok((engine, pid, plugins)) => Json(json!({
            "code": 100,
            "engine": engine,
            "active_worker_pid": pid,
            "plugins": plugins,
        }))
        .into_response(),
        Err(e) => umi_error(format!("读取插件列表失败：{e}")),
    }
}

async fn api_plugins_native(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    let backend = st.rec.backend().clone();
    match tokio::task::spawn_blocking(move || backend.switch_engine_native()).await {
        Ok(Ok(_)) => {
            rumi_core::logger::info("server", "plugins switched to native".into());
            Json(json!({ "code": 100, "engine": "native" })).into_response()
        }
        Ok(Err(e)) => umi_error(e),
        Err(e) => umi_error(format!("切回 native 失败：{e}")),
    }
}

async fn api_plugin_info(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    if let Err(msg) = rumi_core::plugins::validate_plugin_name(&name) {
        return bad_request(msg);
    }
    let backend = st.rec.backend().clone();
    let name_clone = name.clone();
    match tokio::task::spawn_blocking(move || {
        let info = backend.plugin_info(&name_clone)?;
        let saved = backend
            .load_settings()
            .plugins
            .get(&info.name)
            .cloned()
            .unwrap_or_default();
        Ok::<_, String>((info, saved))
    })
    .await
    {
        Ok(Ok((info, saved))) => {
            let global_fields = rumi_core::plugins::parse_schema(&info.global_options);
            let local_fields = rumi_core::plugins::parse_schema(&info.local_options);
            Json(json!({
                "code": 100,
                "name": info.name,
                "group": info.group,
                "global_fields": global_fields,
                "local_fields": local_fields,
                "global_values": saved.global,
                "local_values": saved.local,
            }))
            .into_response()
        }
        Ok(Err(msg)) => umi_error(msg),
        Err(e) => umi_error(format!("读取插件信息失败：{e}")),
    }
}

#[derive(Deserialize, Default)]
struct PluginSaveBody {
    #[serde(default)]
    global: BTreeMap<String, String>,
    #[serde(default)]
    local: BTreeMap<String, String>,
    #[serde(default)]
    activate: bool,
}

async fn api_plugin_save(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    if let Err(msg) = rumi_core::plugins::validate_plugin_name(&name) {
        return bad_request(msg);
    }
    let parsed: PluginSaveBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return umi_error(format!("请求体不是合法 JSON：{e}")),
    };
    let backend = st.rec.backend().clone();
    let name_clone = name.clone();
    match tokio::task::spawn_blocking(move || {
        backend.save_plugin_options(&name_clone, parsed.global, parsed.local, parsed.activate)
    })
    .await
    {
        Ok(Ok(updated)) => {
            rumi_core::logger::info(
                "server",
                format!("plugin saved name={name} activate={}", parsed.activate),
            );
            Json(json!({
                "code": 100,
                "engine": updated.engine,
                "active_worker_pid": st.rec.backend().active_worker_pid(),
            }))
            .into_response()
        }
        Ok(Err(msg)) => umi_error(msg),
        Err(e) => umi_error(format!("保存插件配置失败：{e}")),
    }
}

async fn api_logs(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    let download = q
        .get("download")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if download {
        let text = tokio::task::spawn_blocking(rumi_core::logger::read_all)
            .await
            .unwrap_or_default();
        let mut resp = (StatusCode::OK, text).into_response();
        let h = resp.headers_mut();
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        h.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"rumi.log\""),
        );
        return resp;
    }

    let max_bytes = q
        .get("tail")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(DEFAULT_LOG_TAIL)
        .clamp(1, MAX_LOG_TAIL);
    let (path_str, text) = tokio::task::spawn_blocking(move || {
        (
            rumi_core::logger::log_path().display().to_string(),
            rumi_core::logger::tail(max_bytes),
        )
    })
    .await
    .unwrap_or_default();
    Json(json!({
        "code": 100,
        "path": path_str,
        "text": text,
    }))
    .into_response()
}

fn umi_error(msg: impl Into<String>) -> Response {
    (
        StatusCode::OK,
        Json(json!({ "code": 102, "data": msg.into() })),
    )
        .into_response()
}

fn bad_request(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "code": 102, "data": msg.into() })),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// 翻译 API（合并自 origin/main + 浏览器文件上传与语言包删除扩展）
// ---------------------------------------------------------------------------

#[derive(serde::Deserialize, Default)]
struct TranslateBody {
    text: Option<String>,
    texts: Option<Vec<String>>,
    from: Option<String>,
    to: Option<String>,
    engine: Option<String>,
    polish: Option<bool>,
    deepl_api_key: Option<String>,
    deepl_pro: Option<bool>,
    deeplx_url: Option<String>,
    openai_base_url: Option<String>,
    openai_api_key: Option<String>,
    openai_model: Option<String>,
}

fn parse_engine_with_settings(
    name: &str,
    p: &TranslateBody,
    cfg: &rumi_core::settings::TranslateSettings,
) -> Option<rumi_translate::Engine> {
    use rumi_translate::Engine;
    match name {
        "offline" => Some(Engine::Offline),
        "google" => Some(Engine::Google),
        "microsoft" => Some(Engine::Microsoft),
        "deepl" => Some(Engine::DeepL {
            api_key: p
                .deepl_api_key
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg.deepl_api_key.clone()),
            pro: p.deepl_pro.unwrap_or(cfg.deepl_pro),
        }),
        "deeplx" => Some(Engine::DeepLX {
            url: p
                .deeplx_url
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg.deeplx_url.clone()),
        }),
        "openai" => Some(Engine::OpenAI {
            base_url: p
                .openai_base_url
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg.openai_base_url.clone()),
            api_key: p
                .openai_api_key
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg.openai_api_key.clone()),
            model: p
                .openai_model
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg.openai_model.clone()),
            glossary: rumi_translate::glossary::Glossary::parse(&cfg.glossary)
                .terms
                .into_iter()
                .map(|t| (t.src, t.dst))
                .collect(),
        }),
        _ => None,
    }
}

fn parse_doc_strategy(s: Option<&str>) -> Option<rumi_translate::docmt::BiStrategy> {
    match s {
        None | Some("inline") => Some(rumi_translate::docmt::BiStrategy::Inline),
        Some("only") => Some(rumi_translate::docmt::BiStrategy::Only),
        Some("appendix") => Some(rumi_translate::docmt::BiStrategy::Appendix),
        Some("page") | Some("pagealt") => Some(rumi_translate::docmt::BiStrategy::PageAlt),
        Some(_) => None,
    }
}

fn translate_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn mirrors_from_core_settings(
    s: &rumi_core::settings::TranslateSettings,
) -> rumi_translate::download::Mirrors {
    let mut m = rumi_translate::download::Mirrors::default();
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

async fn api_translate(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    let parsed: TranslateBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return translate_error(StatusCode::BAD_REQUEST, format!("请求体不是合法 JSON：{e}")),
    };
    let texts = match (&parsed.text, &parsed.texts) {
        (Some(_), Some(_)) => {
            return translate_error(StatusCode::BAD_REQUEST, "text 与 texts 只能传其一（二选一）");
        }
        (Some(t), None) => vec![t.clone()],
        (None, Some(v)) => v.clone(),
        (None, None) => {
            return translate_error(StatusCode::BAD_REQUEST, "缺少参数：需要 text 或 texts 之一");
        }
    };
    let tr_cfg = st.rec.backend().load_settings().translate;
    let engine_name = parsed.engine.clone().unwrap_or_else(|| "offline".to_string());
    let Some(engine) = parse_engine_with_settings(&engine_name, &parsed, &tr_cfg) else {
        return translate_error(
            StatusCode::BAD_REQUEST,
            format!("未知引擎：{engine_name}（可选 offline / google / microsoft / deepl / deeplx / openai）"),
        );
    };
    if texts.is_empty() {
        return Json(json!({ "texts": [], "engine": engine_name, "elapsed_ms": 0 })).into_response();
    }
    let from = parsed.from.unwrap_or_else(|| "en".to_string());
    let to = parsed.to.unwrap_or_else(|| "zh".to_string());
    let polish = parsed.polish.unwrap_or(true);
    let started = std::time::Instant::now();
    let offline = engine_name == "offline";
    match tokio::task::spawn_blocking(move || {
        rumi_translate::translate(&texts, &from, &to, &engine, polish)
    })
    .await
    {
        Ok(Ok(translated)) => Json(json!({
            "texts": translated,
            "engine": engine_name,
            "elapsed_ms": started.elapsed().as_millis() as u64,
        }))
        .into_response(),
        Ok(Err(msg)) => {
            let status = if offline {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            translate_error(status, msg)
        }
        Err(_) => translate_error(StatusCode::INTERNAL_SERVER_ERROR, "翻译线程意外退出"),
    }
}

async fn api_translate_doc(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    #[derive(serde::Deserialize)]
    struct DocBody {
        input: String,
        output: String,
        from: Option<String>,
        to: Option<String>,
        engine: Option<String>,
        strategy: Option<String>,
        polish: Option<bool>,
        deepl_api_key: Option<String>,
        deepl_pro: Option<bool>,
        deeplx_url: Option<String>,
        openai_base_url: Option<String>,
        openai_api_key: Option<String>,
        openai_model: Option<String>,
    }
    let b: DocBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return translate_error(StatusCode::BAD_REQUEST, format!("请求体不是合法 JSON：{e}")),
    };
    let tr_cfg = st.rec.backend().load_settings().translate;
    let engine_name = b.engine.clone().unwrap_or_else(|| "offline".to_string());
    let bridge = TranslateBody {
        deepl_api_key: b.deepl_api_key.clone(),
        deepl_pro: b.deepl_pro,
        deeplx_url: b.deeplx_url.clone(),
        openai_base_url: b.openai_base_url.clone(),
        openai_api_key: b.openai_api_key.clone(),
        openai_model: b.openai_model.clone(),
        ..Default::default()
    };
    let Some(engine) = parse_engine_with_settings(&engine_name, &bridge, &tr_cfg) else {
        return translate_error(
            StatusCode::BAD_REQUEST,
            format!("未知引擎：{engine_name}（可选 offline / google / microsoft / deepl / deeplx / openai）"),
        );
    };
    let Some(strategy) = parse_doc_strategy(b.strategy.as_deref()) else {
        return translate_error(
            StatusCode::BAD_REQUEST,
            format!("未知策略：{}（可选 inline / only / appendix / page）", b.strategy.unwrap_or_default()),
        );
    };
    let from = b.from.unwrap_or_else(|| "en".to_string());
    let to = b.to.unwrap_or_else(|| "zh".to_string());
    let polish = b.polish.unwrap_or(true);
    let input = PathBuf::from(&b.input);
    let output = PathBuf::from(&b.output);
    let glossary = rumi_translate::glossary::Glossary::parse(&tr_cfg.glossary);
    let offline = engine_name == "offline";
    match tokio::task::spawn_blocking(move || {
        rumi_translate::docmt::translate_document(
            &input,
            &output,
            &rumi_translate::docmt::DocTranslateOptions {
                engine,
                from,
                to,
                strategy,
                polish,
                min_chars: 2,
                use_cache: true,
                glossary,
                ocr_engine: Some(Arc::new(rumi_ocr::RumiOcrAdapter::new(
                    rumi_ocr::OcrEngine::global(),
                ))),
                on_progress: None,
            },
        )
    })
    .await
    {
        Ok(Ok(stats)) => Json(json!({
            "ok": true,
            "units": stats.units,
            "chars": stats.chars,
            "cache_hits": stats.cache_hits,
            "running_merged": stats.running_merged,
            "glossary_hits": stats.glossary_hits,
            "elapsed_ms": stats.elapsed_ms as u64,
            "note": stats.note,
            "output": b.output,
        }))
        .into_response(),
        Ok(Err(msg)) => {
            let status = if msg.starts_with("文件不存在")
                || msg.contains("不支持的输出格式")
                || msg.contains("需要同格式输入")
                || msg.contains("无可翻译文本单元")
                || offline
            {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            translate_error(status, msg)
        }
        Err(_) => translate_error(StatusCode::INTERNAL_SERVER_ERROR, "文档翻译线程意外退出"),
    }
}

async fn api_translate_doc_upload(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    #[derive(serde::Deserialize)]
    struct UploadDocBody {
        filename: String,
        base64: String,
        from: Option<String>,
        to: Option<String>,
        engine: Option<String>,
        strategy: Option<String>,
        polish: Option<bool>,
    }
    let (b, bytes) = match tokio::task::spawn_blocking(move || -> Result<(UploadDocBody, Vec<u8>), String> {
        let b: UploadDocBody =
            serde_json::from_slice(&body).map_err(|e| format!("请求体不是合法 JSON：{e}"))?;
        let bytes = pipeline::decode_base64_payload(&b.base64)?;
        Ok((b, bytes))
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(msg)) => return translate_error(StatusCode::BAD_REQUEST, msg),
        Err(e) => return translate_error(StatusCode::BAD_REQUEST, format!("解析上传请求失败：{e}")),
    };
    let tr_cfg = st.rec.backend().load_settings().translate;
    let engine_name = b.engine.unwrap_or_else(|| "offline".to_string());
    let Some(engine) = parse_engine_with_settings(&engine_name, &TranslateBody::default(), &tr_cfg)
    else {
        return translate_error(StatusCode::BAD_REQUEST, format!("未知引擎：{engine_name}"));
    };
    let Some(strategy) = parse_doc_strategy(b.strategy.as_deref()) else {
        return translate_error(StatusCode::BAD_REQUEST, "未知策略（可选 inline / only / appendix / page）");
    };
    let ext = std::path::Path::new(&b.filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric()) && !s.is_empty())
        .unwrap_or_else(|| "txt".to_string());
    let stem = std::path::Path::new(&b.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("doc");
    let safe_stem: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let dl_name = format!("{}.bilingual.md", if safe_stem.is_empty() { "doc" } else { &safe_stem });
    let from = b.from.unwrap_or_else(|| "auto".to_string());
    let to = b.to.unwrap_or_else(|| "zh".to_string());
    let polish = b.polish.unwrap_or(true);
    let glossary = rumi_translate::glossary::Glossary::parse(&tr_cfg.glossary);
    let offline = engine_name == "offline";

    let res = tokio::task::spawn_blocking(move || {
        let in_guard = pipeline::TempFileGuard::new("rumi-doc-in", &ext);
        let out_guard = pipeline::TempFileGuard::new("rumi-doc-out", "md");
        std::fs::write(in_guard.path(), &bytes).map_err(|e| format!("写临时文件失败：{e}"))?;
        let stats = rumi_translate::docmt::translate_document(
            in_guard.path(),
            out_guard.path(),
            &rumi_translate::docmt::DocTranslateOptions {
                engine,
                from,
                to,
                strategy,
                polish,
                min_chars: 2,
                use_cache: true,
                glossary,
                ocr_engine: Some(Arc::new(rumi_ocr::RumiOcrAdapter::new(
                    rumi_ocr::OcrEngine::global(),
                ))),
                on_progress: None,
            },
        )?;
        let out_bytes = std::fs::read(out_guard.path()).map_err(|e| format!("读译文失败：{e}"))?;
        Ok::<_, String>((out_bytes, stats))
    })
    .await;

    match res {
        Ok(Ok((out_bytes, stats))) => {
            let mut resp = (StatusCode::OK, out_bytes).into_response();
            let h = resp.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/markdown; charset=utf-8"));
            if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{dl_name}\"")) {
                h.insert(header::CONTENT_DISPOSITION, v);
            }
            if let Ok(v) = HeaderValue::from_str(&stats.units.to_string()) {
                h.insert("x-rumi-units", v);
            }
            if let Ok(v) = HeaderValue::from_str(&(stats.elapsed_ms as u64).to_string()) {
                h.insert("x-rumi-elapsed-ms", v);
            }
            resp
        }
        Ok(Err(msg)) => {
            let status = if offline || msg.contains("不支持") || msg.contains("无可翻译") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            translate_error(status, msg)
        }
        Err(_) => translate_error(StatusCode::INTERNAL_SERVER_ERROR, "文档翻译线程意外退出"),
    }
}

async fn api_translate_models(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    let installed = tokio::task::spawn_blocking(|| rumi_translate::engine::shared().installed())
        .await
        .unwrap_or_default();
    let models: Vec<Value> = rumi_translate::registry::MODELS
        .iter()
        .map(|m| {
            json!({
                "key": m.key,
                "from": m.from,
                "to": m.to,
                "size_mb": m.size_mb,
                "installed": installed.iter().any(|i| i.key == m.key),
            })
        })
        .collect();
    let imported: Vec<Value> = installed
        .iter()
        .filter(|i| !rumi_translate::registry::MODELS.iter().any(|m| m.key == i.key))
        .map(|i| json!({ "key": i.key, "from": i.from, "to": i.to, "bytes": i.bytes }))
        .collect();
    Json(json!({ "models": models, "imported": imported })).into_response()
}

async fn api_translate_models_install(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    #[derive(serde::Deserialize)]
    struct InstallBody {
        key: String,
    }
    let parsed: InstallBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return translate_error(StatusCode::BAD_REQUEST, format!("请求体不是合法 JSON：{e}")),
    };
    let Some(spec) = rumi_translate::registry::by_key(&parsed.key) else {
        return translate_error(
            StatusCode::BAD_REQUEST,
            format!(
                "未知模型 key：{}（可选 {}）",
                parsed.key,
                rumi_translate::registry::MODELS
                    .iter()
                    .map(|m| m.key)
                    .collect::<Vec<_>>()
                    .join(" / ")
            ),
        );
    };
    let tr_cfg = st.rec.backend().load_settings().translate;
    let mirrors = mirrors_from_core_settings(&tr_cfg);
    let dir = rumi_translate::models_dir();
    match tokio::task::spawn_blocking(move || {
        rumi_translate::download::install(spec, &dir, &mirrors, &|_| {})
    })
    .await
    {
        Ok(Ok(_)) => Json(json!({ "ok": true, "key": parsed.key })).into_response(),
        Ok(Err(msg)) => translate_error(StatusCode::BAD_GATEWAY, msg),
        Err(e) => translate_error(StatusCode::INTERNAL_SERVER_ERROR, format!("安装任务失败：{e}")),
    }
}

async fn api_translate_models_remove(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_auth(&st, &q, &headers) {
        return resp;
    }
    #[derive(serde::Deserialize)]
    struct RemoveBody {
        key: String,
    }
    let parsed: RemoveBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return translate_error(StatusCode::BAD_REQUEST, format!("请求体不是合法 JSON：{e}")),
    };
    if parsed.key.trim().is_empty()
        || parsed.key.contains('/')
        || parsed.key.contains('\\')
        || parsed.key.contains("..")
    {
        return translate_error(StatusCode::BAD_REQUEST, "非法模型 key");
    }
    let key = parsed.key.clone();
    let dir = rumi_translate::models_dir();
    match tokio::task::spawn_blocking(move || {
        let _ = rumi_translate::engine::shared().unload_key(&key);
        rumi_translate::download::remove(&key, &dir)
    })
    .await
    {
        Ok(Ok(_)) => Json(json!({ "ok": true, "key": parsed.key })).into_response(),
        Ok(Err(msg)) => translate_error(StatusCode::BAD_REQUEST, msg),
        Err(e) => translate_error(StatusCode::INTERNAL_SERVER_ERROR, format!("删除任务失败：{e}")),
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: IpAddr,
    pub port: u16,
    pub config_path: PathBuf,
    pub plugins_dir: Option<PathBuf>,
    pub python: PathBuf,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 1224,
            config_path: default_config_path().unwrap_or_else(|| PathBuf::from("config.toml")),
            plugins_dir: None,
            python: PathBuf::from("python3"),
        }
    }
}

pub async fn serve(cfg: ServerConfig) -> std::io::Result<(SocketAddr, ServerHandle)> {
    let rec = Arc::new(Recognizer::new(cfg.config_path, cfg.plugins_dir, cfg.python));
    let rec_cleanup = rec.clone();
    let app = build_router(rec);
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(cfg.host, cfg.port)).await?;
    let addr = listener.local_addr()?;
    let (tx, rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
        // BlockingPluginProcess 内部持有 tokio runtime，必须在阻塞线程上 drop。
        let _ = tokio::task::spawn_blocking(move || rec_cleanup.backend().drop_plugin_worker()).await;
    });
    Ok((addr, ServerHandle { shutdown: Some(tx), join }))
}

pub struct ServerHandle {
    shutdown: Option<oneshot::Sender<()>>,
    join: JoinHandle<()>,
}

impl ServerHandle {
    pub fn signal_shutdown(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }

    pub async fn shutdown(mut self) {
        self.signal_shutdown();
        let _ = self.join.await;
    }

    pub fn into_join(mut self) -> JoinHandle<()> {
        self.signal_shutdown();
        self.join
    }
}
