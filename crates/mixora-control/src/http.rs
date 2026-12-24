use axum::Router;
use axum::extract::State as Shared;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use mixora_core::Action;
use mixora_engine::ControlError;
use serde_json::Value;
use tokio::sync::watch;

use crate::{Api, Call, Message};

type Shows = Shared<watch::Sender<Api>>;

pub(crate) fn routes() -> Router<watch::Sender<Api>> {
    Router::new()
        .route(
            "/api/v1/state",
            get(|shows: Shows| answer(shows, Call::GetState)),
        )
        .route(
            "/api/v1/diagnostics",
            get(|shows: Shows| answer(shows, Call::GetDiagnostics)),
        )
        .route(
            "/api/v1/meters",
            get(|shows: Shows| answer(shows, Call::GetMeters)),
        )
        .route(
            "/api/v1/scopes",
            get(|shows: Shows| answer(shows, Call::GetScopes)),
        )
        .route("/api/v1/actions", post(act))
}

async fn act(headers: HeaderMap, shows: Shows, body: String) -> Response {
    if !crate::same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    match serde_json::from_str::<Action>(&body) {
        Ok(action) => {
            answer(
                shows,
                Call::Apply {
                    action: Box::new(action),
                },
            )
            .await
        }
        Err(e) => error(StatusCode::BAD_REQUEST, format!("invalid action: {e}")),
    }
}

async fn answer(Shared(shows): Shows, call: Call) -> Response {
    let api = shows.borrow().clone();
    match crate::run(&api, Value::Null, call).await {
        Ok(message) => json(StatusCode::OK, &message),
        Err(e @ ControlError::Action(_)) => error(StatusCode::CONFLICT, e.to_string()),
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
