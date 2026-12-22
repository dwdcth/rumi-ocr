//! 内嵌离线 Web UI（零外部 CDN、零构建步骤，全部由 `include_str!` 静态打进二进制）。
//!
//! 内容协商规则（`GET /`）：
//! - 若 `?format=json` 显式要求 JSON，一律返回 JSON 状态对象；
//! - 否则按 HTTP `Accept` 头中 `text/html` 与 `application/json` 的最高 `q` 值判定，
//!   仅当 `html_q > 0.0 && html_q >= json_q` 时返回 HTML 页面；
//! - `curl`（`Accept: */*`）、缺少 `Accept` 或显式偏爱 JSON 的 API 客户端一律返回 JSON。

use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");
const FAVICON_SVG: &str = include_str!("../web/favicon.svg");

fn static_response(content_type: &'static str, body: &'static str, vary_accept: bool) -> Response {
    let mut resp = (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        body,
    )
        .into_response();
    if vary_accept {
        resp.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Accept"));
    }
    resp
}

/// 返回内嵌 HTML 首页（供 `GET /` 浏览器分支与 `GET /web` 共用）。
pub async fn index_html() -> Response {
    static_response("text/html; charset=utf-8", INDEX_HTML, false)
}

/// 返回内嵌 CSS。
pub async fn asset_css() -> Response {
    static_response("text/css; charset=utf-8", APP_CSS, false)
}

/// 返回内嵌 JS。
pub async fn asset_js() -> Response {
    static_response("application/javascript; charset=utf-8", APP_JS, false)
}

/// 返回内嵌 SVG 图标。
pub async fn favicon_svg() -> Response {
    static_response("image/svg+xml", FAVICON_SVG, false)
}

/// 解析单个 `Accept` 列表项中的 `q` 权重（缺省 1.0，非法值视为 0.0，限幅 `[0.0, 1.0]`）。
fn parse_q<'a>(params: impl Iterator<Item = &'a str>) -> f32 {
    for param in params {
        let p = param.trim();
        if let Some((k, v)) = p.split_once('=')
            && k.trim().eq_ignore_ascii_case("q")
        {
            return match v.trim().parse::<f32>() {
                Ok(q) if q.is_finite() => q.clamp(0.0, 1.0),
                _ => 0.0,
            };
        }
    }
    1.0
}

/// 判断请求头 `Accept` 是否偏好返回 HTML 页面（仅看显式 `text/html` vs `application/json`）。
pub fn accept_wants_html(headers: &HeaderMap) -> bool {
    let mut html_q: f32 = 0.0;
    let mut json_q: f32 = 0.0;

    for raw in headers.get_all(header::ACCEPT) {
        let Ok(val) = raw.to_str() else { continue };
        for entry in val.split(',') {
            let mut parts = entry.split(';');
            let Some(media) = parts.next().map(str::trim) else {
                continue;
            };
            let q = parse_q(parts);
            if media.eq_ignore_ascii_case("text/html") {
                html_q = html_q.max(q);
            } else if media.eq_ignore_ascii_case("application/json") {
                json_q = json_q.max(q);
            }
        }
    }

    html_q > 0.0 && html_q >= json_q
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with_accept(val: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT, HeaderValue::from_str(val).unwrap());
        h
    }

    #[test]
    fn browser_accept_prefers_html() {
        let h = headers_with_accept("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8");
        assert!(accept_wants_html(&h));
    }

    #[test]
    fn missing_or_wildcard_accept_returns_json() {
        assert!(!accept_wants_html(&HeaderMap::new()));
        assert!(!accept_wants_html(&headers_with_accept("*/*")));
        assert!(!accept_wants_html(&headers_with_accept("application/json")));
    }

    #[test]
    fn q_value_priority_and_zero_handled() {
        assert!(!accept_wants_html(&headers_with_accept(
            "application/json, text/html;q=0.5"
        )));
        assert!(accept_wants_html(&headers_with_accept(
            "text/html, application/json;q=0.5"
        )));
        assert!(accept_wants_html(&headers_with_accept(
            "text/html;q=1, application/json;q=1"
        )));
        assert!(!accept_wants_html(&headers_with_accept("text/html;q=0")));
        assert!(!accept_wants_html(&headers_with_accept("text/html;q=bogus")));
    }
}
