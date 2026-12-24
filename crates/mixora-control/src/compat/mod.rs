//! Answers in the format of vMix's published HTTP and TCP APIs, so that controllers made for
//! those also work with Mixora. See `docs/how-to/controllers.md` for what is covered.

mod acts;
mod functions;
mod request;
mod state;
mod tcp;
mod xml;

use std::path::PathBuf;

use axum::extract::{RawQuery, State as Shared};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use mixora_engine::{ControlError, Controller};
use tokio::sync::watch;

use crate::{Api, Operator};
use request::Request;
pub(crate) use tcp::serve;

pub(crate) fn routes() -> Router<watch::Sender<Api>> {
    ["/api", "/api/", "/API", "/API/"]
        .into_iter()
        .fold(Router::new(), |router, path| {
            router.route(path, get(answer))
        })
}

async fn answer(
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Extension(operator): Extension<Operator>,
    Shared(shows): Shared<watch::Sender<Api>>,
) -> Response {
    // Links and pictures on other pages send no Origin, but this can change the show.
    let site = headers.get("sec-fetch-site").map(HeaderValue::as_bytes);
    if !crate::same_origin(&headers) || !matches!(site, None | Some(b"same-origin" | b"none")) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let controller = shows.borrow().controller.with_role(operator.role);
    let query = query.unwrap_or_default();
    let result = blocking(move || match Request::from_query(&query) {
        Some(request) => run(&controller, &request).map(|()| {
            let done = format!("{} completed", request.name);
            ("text/plain; charset=utf-8", done)
        }),
        None if query.is_empty() => read(&controller)
            .map(|xml| ("text/xml; charset=utf-8", xml))
            .map_err(|e| e.to_string()),
        None => Err("Function is missing".into()),
    });
    match result.await {
        Ok((kind, body)) => ([(header::CONTENT_TYPE, kind)], body).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

/// Controller calls wait for up to one frame, so they stay off the async workers.
async fn blocking<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(call)
        .await
        .expect("controller calls do not panic")
}

fn node(controller: &Controller) -> Result<xml::Node, ControlError> {
    Ok(state::state(&controller.show()?, &controller.meters()?))
}

fn read(controller: &Controller) -> Result<String, ControlError> {
    let mut xml = String::new();
    node(controller)?.write(&mut xml);
    Ok(xml)
}

fn run(controller: &Controller, request: &Request) -> Result<(), String> {
    let show = controller.show().map_err(|e| e.to_string())?;
    for action in functions::plan(&show, request, &folder())? {
        controller.apply(action).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Where recordings and pictures go when a controller names no folder.
fn folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let videos = home.join(if cfg!(target_os = "macos") {
        "Movies"
    } else {
        "Videos"
    });
    if videos.is_dir() { videos } else { home }
}
