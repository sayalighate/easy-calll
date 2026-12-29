//! Static web client, embedded in the binary, plus security headers.

use crate::state::SharedState;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, Response, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;

const INDEX: &str = include_str!("../web/index.html");

/// (path, content type, bytes) for every embedded asset except index.html.
const ASSETS: &[(&str, &str, &[u8])] = &[
    (
        "app.css",
        "text/css; charset=utf-8",
        include_bytes!("../web/app.css"),
    ),
    (
        "icon.svg",
        "image/svg+xml",
        include_bytes!("../web/icon.svg"),
    ),
    (
        "manifest.webmanifest",
        "application/manifest+json",
        include_bytes!("../web/manifest.webmanifest"),
    ),
    (
        "js/main.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/js/main.js"),
    ),
    (
        "js/api.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/js/api.js"),
    ),
    (
        "js/call.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/js/call.js"),
    ),
    (
        "js/chat.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/js/chat.js"),
    ),
    (
        "js/signaling.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/js/signaling.js"),
    ),
    (
        "js/util.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/js/util.js"),
    ),
];

pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; \
img-src 'self' data:; media-src 'self' blob: mediastream:; connect-src 'self'; \
manifest-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; object-src 'none'";

/// "/call", "call/", "/" or "" -> "/call/" or "/".
pub fn base_href(base_path: &str) -> String {
    let trimmed = base_path.trim().trim_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        format!("/{trimmed}/")
    }
}

/// index.html with the base href filled in (HTML-escaped).
pub fn render_index(base_path: &str) -> String {
    let href: String = base_href(base_path)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "/-_.~".contains(*c))
        .collect();
    INDEX.replace("%BASE_HREF%", &href)
}

pub fn find_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    ASSETS
        .iter()
        .find(|(p, _, _)| *p == path)
        .map(|(_, ct, body)| (*ct, *body))
}

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/", get(index))
        .route("/r/:id", get(index))
        .route("/:file", get(asset))
        .route("/js/:file", get(js_asset))
}

async fn index(State(state): State<SharedState>) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        state.index_html.clone(),
    )
}

fn serve(path: &str) -> Response<axum::body::Body> {
    match find_asset(path) {
        Some((ct, body)) => (
            [
                (header::CONTENT_TYPE, ct),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            body,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn asset(Path(file): Path<String>) -> impl IntoResponse {
    serve(&file)
}

async fn js_asset(Path(file): Path<String>) -> impl IntoResponse {
    serve(&format!("js/{file}"))
}

/// Add security headers to every response.
pub async fn security_headers<B>(mut res: Response<B>) -> Response<B> {
    let h = res.headers_mut();
    let set = |h: &mut axum::http::HeaderMap, k: &'static str, v: &'static str| {
        h.entry(k).or_insert(HeaderValue::from_static(v));
    };
    set(h, "content-security-policy", CSP);
    set(h, "referrer-policy", "no-referrer");
    set(h, "x-content-type-options", "nosniff");
    set(h, "x-frame-options", "DENY");
    set(
        h,
        "permissions-policy",
        "camera=(self), microphone=(self), display-capture=(), geolocation=()",
    );
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_href_normalizes() {
        assert_eq!(base_href(""), "/");
        assert_eq!(base_href("/"), "/");
        assert_eq!(base_href("/call"), "/call/");
        assert_eq!(base_href("call/"), "/call/");
        assert_eq!(base_href(" /a/b/ "), "/a/b/");
    }

    #[test]
    fn index_gets_base_href_and_strips_unsafe_chars() {
        assert!(render_index("/call").contains(r#"<base href="/call/">"#));
        assert!(render_index("").contains(r#"<base href="/">"#));
        let evil = render_index(r#"/x"><script>"#);
        assert!(!evil.contains("<script>\""));
        assert!(!evil.contains("%BASE_HREF%"));
    }

    #[test]
    fn every_asset_referenced_by_the_client_is_embedded() {
        for path in [
            "app.css",
            "icon.svg",
            "manifest.webmanifest",
            "js/main.js",
            "js/api.js",
            "js/call.js",
            "js/chat.js",
            "js/signaling.js",
            "js/util.js",
        ] {
            assert!(find_asset(path).is_some(), "{path}");
        }
        assert!(find_asset("../Cargo.toml").is_none());
        assert!(find_asset("index.html").is_none());
    }

    #[test]
    fn js_imports_resolve_to_embedded_files() {
        for (path, _, body) in ASSETS.iter().filter(|(p, _, _)| p.ends_with(".js")) {
            let text = std::str::from_utf8(body).unwrap();
            for line in text.lines().filter(|l| l.contains(" from './")) {
                let name = line
                    .split("from './")
                    .nth(1)
                    .unwrap()
                    .split('\'')
                    .next()
                    .unwrap();
                assert!(
                    find_asset(&format!("js/{name}")).is_some(),
                    "{path} imports {name}"
                );
            }
        }
    }
}
