use axum::Router;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;

const CSP: &str = "default-src 'self'; connect-src 'self'; frame-ancestors 'none'";

pub(crate) fn page(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
}

/// The browser remote, built into the binary so it works offline.
pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(
            "/",
            get(|| async {
                page(
                    "text/html; charset=utf-8",
                    include_str!("../web/index.html"),
                )
            }),
        )
        .route(
            "/remote.js",
            get(|| async {
                page(
                    "text/javascript; charset=utf-8",
                    include_str!("../web/remote.js"),
                )
            }),
        )
        .route(
            "/remote.css",
            get(|| async { page("text/css; charset=utf-8", include_str!("../web/remote.css")) }),
        )
}
