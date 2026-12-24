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

/// The browser pages, built into the binary so they work offline.
pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    const HTML: &str = "text/html; charset=utf-8";
    const JS: &str = "text/javascript; charset=utf-8";
    const CSS: &str = "text/css; charset=utf-8";
    [
        ("/", HTML, include_str!("../web/index.html")),
        ("/remote.js", JS, include_str!("../web/remote.js")),
        ("/remote.css", CSS, include_str!("../web/remote.css")),
        ("/tally", HTML, include_str!("../web/tally.html")),
        ("/tally.js", JS, include_str!("../web/tally.js")),
        ("/tally.css", CSS, include_str!("../web/tally.css")),
    ]
    .into_iter()
    .fold(Router::new(), |router, (path, kind, body)| {
        router.route(path, get(move || async move { page(kind, body) }))
    })
}
