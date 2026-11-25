//! Remote control for Mixora: a WebSocket API that speaks the show's actions and events,
//! and a browser remote built on it.
//!
//! See `docs/api.md` for the protocol.

mod protocol;
mod web;

use std::thread;

use axum::Router;
use axum::extract::State as Shared;
use axum::extract::ws::{self, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use mixora_core::Event;
use mixora_engine::{ControlError, Controller};
use tokio::sync::broadcast;

pub use protocol::{Call, Message, PROTOCOL_VERSION, Request, State, TransitionState};

/// Events buffered per client before it is treated as lagging and resynced.
const EVENT_BUFFER: usize = 1024;

#[derive(Clone)]
struct Api {
    controller: Controller,
    events: broadcast::Sender<Event>,
}

/// Builds the HTTP router: the browser remote at `/` and the WebSocket API at `/api/v1/ws`.
pub fn router(controller: Controller) -> Result<Router, ControlError> {
    let (events, _) = broadcast::channel(EVENT_BUFFER);
    let feed = controller.subscribe()?;
    let forward = events.clone();
    thread::Builder::new()
        .name("mixora-events".into())
        .spawn(move || {
            for event in feed {
                let _ = forward.send(event);
            }
        })
        .expect("spawning the event thread");
    Ok(Router::new()
        .route("/api/v1/ws", get(upgrade))
        .merge(web::routes())
        .with_state(Api { controller, events }))
}

async fn upgrade(ws: WebSocketUpgrade, headers: HeaderMap, Shared(api): Shared<Api>) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin WebSocket refused").into_response();
    }
    ws.on_upgrade(move |socket| session(socket, api))
}

/// Browsers send Origin; refusing other sites stops a web page from driving the mixer.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let origin = origin.to_str().ok().and_then(|o| o.split_once("://"));
    matches!((origin, host), (Some((_, o)), Some(h)) if o == h)
}

async fn session(mut socket: WebSocket, api: Api) {
    let mut events = api.events.subscribe();
    if send_state(&mut socket, &api).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(message)) = incoming else { return };
                let reply = match message {
                    ws::Message::Text(text) => handle(&api, &text).await,
                    ws::Message::Close(_) => return,
                    _ => continue,
                };
                if send(&mut socket, &reply).await.is_err() {
                    return;
                }
            }
            event = events.recv() => {
                let sent = match event {
                    Ok(event) => send(&mut socket, &Message::Event(event)).await,
                    Err(broadcast::error::RecvError::Lagged(_)) => send_state(&mut socket, &api).await,
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if sent.is_err() {
                    return;
                }
            }
        }
    }
}

async fn handle(api: &Api, text: &str) -> Message {
    let request: Request = match serde_json::from_str(text) {
        Ok(request) => request,
        Err(e) => {
            return Message::Error {
                id: serde_json::Value::Null,
                message: format!("invalid request: {e}"),
            };
        }
    };
    let controller = api.controller.clone();
    let Request { id, call } = request;
    // Controller calls block for up to one frame, so keep them off the async workers.
    tokio::task::spawn_blocking(move || {
        let reply = match call {
            Call::Apply { action } => controller.apply(action).map(|events| Message::Result {
                id: id.clone(),
                events,
            }),
            Call::GetState => controller.show().map(|show| Message::state(&show)),
        };
        reply.unwrap_or_else(|e| Message::Error {
            id,
            message: e.to_string(),
        })
    })
    .await
    .expect("controller calls do not panic")
}

async fn state(api: &Api) -> Result<Message, ControlError> {
    let controller = api.controller.clone();
    let show = tokio::task::spawn_blocking(move || controller.show())
        .await
        .expect("controller call does not panic")?;
    Ok(Message::state(&show))
}

async fn send_state(socket: &mut WebSocket, api: &Api) -> Result<(), axum::Error> {
    match state(api).await {
        Ok(state) => send(socket, &state).await,
        Err(_) => socket.send(ws::Message::Close(None)).await,
    }
}

async fn send(socket: &mut WebSocket, message: &Message) -> Result<(), axum::Error> {
    socket
        .send(ws::Message::Text(message.to_json().into()))
        .await
}
