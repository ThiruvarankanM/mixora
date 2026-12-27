use axum::extract::State as Shared;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use mixora_core::Action;
use mixora_engine::{ControlError, Output};
use serde_json::Value;
use tokio::sync::watch;

use crate::{Api, Call, Message, Operator};

type Shows = Shared<watch::Sender<Api>>;
type Who = Extension<Operator>;

pub(crate) fn routes() -> Router<watch::Sender<Api>> {
    Router::new()
        .route(
            "/api/v1/state",
            get(|shows: Shows, who: Who| answer(shows, who, Call::GetState)),
        )
        .route(
            "/api/v1/diagnostics",
            get(|shows: Shows, who: Who| answer(shows, who, Call::GetDiagnostics)),
        )
        .route(
            "/api/v1/meters",
            get(|shows: Shows, who: Who| answer(shows, who, Call::GetMeters)),
        )
        .route(
            "/api/v1/scopes",
            get(|shows: Shows, who: Who| answer(shows, who, Call::GetScopes)),
        )
        .route(
            "/api/v1/plugins",
            get(|shows: Shows, who: Who| answer(shows, who, Call::GetPlugins)),
        )
        .route("/api/v1/program.jpg", get(program))
        .route("/api/v1/actions", post(act))
}

/// A small picture of what is on air.
async fn program(Shared(shows): Shows) -> Response {
    let controller = shows.borrow().controller.clone();
    let picture = tokio::task::spawn_blocking(move || controller.picture(Output::Program));
    match picture.await.expect("controller calls do not panic") {
        Ok(jpeg) => {
            let headers = [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "no-store"),
            ];
            (headers, jpeg).into_response()
        }
        Err(e) => error(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    }
}

async fn act(headers: HeaderMap, shows: Shows, who: Who, body: String) -> Response {
    if !crate::same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    match serde_json::from_str::<Action>(&body) {
        Ok(action) => {
            answer(
                shows,
                who,
                Call::Apply {
                    action: Box::new(action),
                },
            )
            .await
        }
        Err(e) => error(StatusCode::BAD_REQUEST, format!("invalid action: {e}")),
    }
}

async fn answer(Shared(shows): Shows, Extension(operator): Who, call: Call) -> Response {
    let api = shows.borrow().as_seen_by(&operator);
    match crate::run(&api, Value::Null, call).await {
        Ok(message) => json(StatusCode::OK, &message),
        Err(e @ ControlError::Action(_)) => error(StatusCode::CONFLICT, e.to_string()),
        Err(e @ ControlError::NotAllowed(_)) => error(StatusCode::FORBIDDEN, e.to_string()),
        Err(e @ ControlError::Stopped) => error(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    }
}

fn error(status: StatusCode, message: String) -> Response {
    let id = Value::Null;
    json(status, &Message::Error { id, message })
}

fn json(status: StatusCode, message: &Message) -> Response {
    let kind = [(header::CONTENT_TYPE, "application/json")];
    (status, kind, message.to_json()).into_response()
}
