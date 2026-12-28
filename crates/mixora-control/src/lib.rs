//! Remote control for Mixora: WebSocket and HTTP APIs that speak the show's actions and events,
//! and a browser remote built on them.
//!
//! See `docs/api.md` for the protocol.

mod access;
mod compat;
mod fader;
pub mod file;
mod guests;
mod http;
mod midi;
mod osc;
mod protocol;
mod remote;
mod scripts;
mod tally;
pub use access::{Access, Operator, User};
pub use guests::{GuestOptions, GuestServer, new_guest_key, plugins_folder, settings_folder};
pub use midi::{Midi, MidiMap, MidiStatus};
pub use osc::{Osc, OscOptions};
pub use remote::{Remote, validate_compat, validate_listener};
pub use scripts::ScriptRunner;
pub use tally::{TallyLights, TallyOptions, TslVersion};
mod tcp;
mod web;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use access::{Presence, Present};
use axum::extract::Request as HttpRequest;
use axum::extract::State as Shared;
use axum::extract::ws::{self, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use mixora_core::{Event, InputId, Role};
use mixora_engine::{ControlError, Controller, LEVELS, Output};
use mixora_media::GuestStats;
use mixora_plugin::PluginError;
use tokio::sync::{broadcast, watch};

pub use protocol::{
    BrokenPlugin, Call, Message, PROTOCOL_VERSION, Request, State, TransitionState,
};

/// Events buffered per client before it is treated as lagging and resynced.
const EVENT_BUFFER: usize = 1024;
/// Sampled columns of the picture in each published column of the waveform.
const WAVEFORM_COLUMNS: usize = 8;

#[derive(Clone)]
struct Api {
    controller: Controller,
    events: broadcast::Sender<Event>,
    present: Present,
    /// Where to save the show, when a client may ask for that.
    file: Option<PathBuf>,
    plugins: PathBuf,
}

impl Api {
    /// The show as `operator` may use it.
    fn as_seen_by(&self, operator: &Operator) -> Self {
        Self {
            controller: self.controller.with_role(operator.role),
            ..self.clone()
        }
    }

    fn join(&self, operator: Operator) -> Seat {
        let presence = self.present.join(operator.clone());
        Seat {
            operator,
            others: self.present.watch(),
            _presence: presence,
        }
    }
}

/// The place of one connected client.
struct Seat {
    operator: Operator,
    others: watch::Receiver<Vec<(u64, Operator)>>,
    _presence: Presence,
}

impl Seat {
    /// Who is connected, now and after each change.
    async fn news(&mut self) -> Message {
        // The sender lives in `_presence`.
        let _ = self.others.changed().await;
        self.list()
    }

    fn list(&mut self) -> Message {
        let all = self.others.borrow_and_update();
        Message::Operators {
            you: self.operator.clone(),
            operators: all.iter().map(|(_, operator)| operator.clone()).collect(),
        }
    }
}

/// Offers one show to everyone `access` lets in, over any number of listeners.
#[derive(Clone)]
pub struct Desk {
    shows: watch::Sender<Api>,
    access: Arc<Access>,
}

impl std::fmt::Debug for Desk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desk")
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

impl Desk {
    pub fn new(controller: Controller, access: Access) -> Result<Self, ControlError> {
        Ok(Self {
            shows: watch::Sender::new(subscribe(controller)?),
            access: Arc::new(access),
        })
    }

    /// Lets directors save the show to `path`.
    #[must_use]
    pub fn saving_to(self, path: PathBuf) -> Self {
        self.shows.send_modify(|api| api.file = Some(path));
        self
    }

    /// Looks for plugins in `folder`.
    #[must_use]
    pub fn plugins_in(self, folder: PathBuf) -> Self {
        self.shows.send_modify(|api| api.plugins = folder);
        self
    }

    /// The browser remote at `/` and the API under `/api/v1`. Unless anyone may enter, every
    /// request must carry HTTP Basic auth or `Authorization: Bearer <shared password>`.
    pub fn router(&self) -> Router {
        let access = self.access.clone();
        Router::new()
            .route("/api/v1/ws", get(upgrade))
            .merge(http::routes())
            .merge(compat::routes())
            .merge(web::routes())
            .with_state(self.shows.clone())
            .layer(middleware::from_fn_with_state(access, authorize))
    }

    /// Serves the same messages over plain TCP, one JSON object per line.
    /// Unless anyone may enter, the first line must be
    /// `{"method":"login","user":"...","password":"..."}`.
    pub async fn serve_tcp(self, listener: tokio::net::TcpListener) {
        tcp::serve(listener, self.shows, self.access).await;
    }

    /// Serves the vMix-compatible TCP API. It has no password, so keep `listener` on this computer.
    pub async fn serve_compat(self, listener: tokio::net::TcpListener) {
        compat::serve(listener, self.shows).await;
    }

    /// Everyone who is connected now.
    pub fn operators(&self) -> Vec<Operator> {
        self.shows.borrow().present.list()
    }

    /// Disconnects everyone, so that they come back to the new show.
    pub fn switch_show(&self, controller: Controller) -> Result<(), ControlError> {
        let mut api = subscribe(controller)?;
        api.plugins.clone_from(&self.shows.borrow().plugins);
        self.shows.send_replace(api);
        Ok(())
    }
}

fn subscribe(controller: Controller) -> Result<Api, ControlError> {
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
    Ok(Api {
        controller,
        events,
        present: Present::default(),
        file: None,
        plugins: plugins_folder(),
    })
}

async fn authorize(
    Shared(access): Shared<Arc<Access>>,
    mut request: HttpRequest,
    next: Next,
) -> Response {
    if let Some(operator) = access.enter_with(request.headers()) {
        request.extensions_mut().insert(operator);
        return next.run(request).await;
    }
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Basic realm=\"Mixora\"")],
        "password required",
    )
        .into_response()
}

async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    Extension(operator): Extension<Operator>,
    Shared(shows): Shared<watch::Sender<Api>>,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let mut active = shows.subscribe();
    let api = active.borrow_and_update().clone();
    ws.on_upgrade(move |socket| async move {
        tokio::select! {
            biased;
            _ = active.changed() => {}
            () = session(socket, api.as_seen_by(&operator), operator) => {}
        }
    })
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

async fn session(mut socket: WebSocket, api: Api, operator: Operator) {
    let mut events = api.events.subscribe();
    if send_state(&mut socket, &api).await.is_err() {
        return;
    }
    let mut place = api.join(operator);
    if send(&mut socket, &place.list()).await.is_err() {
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
            news = place.news() => {
                if send(&mut socket, &news).await.is_err() {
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
    let Request { id, call } = request;
    run(api, id.clone(), call)
        .await
        .unwrap_or_else(|e| Message::Error {
            id,
            message: e.to_string(),
        })
}

async fn run(api: &Api, id: serde_json::Value, call: Call) -> Result<Message, ControlError> {
    let (controller, file) = (api.controller.clone(), api.file.clone());
    let plugins = api.plugins.clone();
    // Controller calls block for up to one frame, so keep them off the async workers.
    tokio::task::spawn_blocking(move || match call {
        Call::Apply { action } => controller
            .apply(*action)
            .map(|events| Message::Result { id, events }),
        Call::GetDiagnostics => api_diagnostics(&controller, id),
        Call::GetMeters => api_meters(&controller, id),
        Call::GetScopes => api_scopes(&controller, id),
        Call::GetPlugins => Ok(list_plugins(&plugins, id)),
        Call::InstallPlugin { from } => change_plugins(&controller, &plugins, id, |folder| {
            mixora_plugin::install(folder, &from).map(drop)
        }),
        Call::UpdatePlugin { plugin } => change_plugins(&controller, &plugins, id, |folder| {
            mixora_plugin::update(folder, &plugin).map(drop)
        }),
        Call::RemovePlugin { plugin } => change_plugins(&controller, &plugins, id, |folder| {
            mixora_plugin::remove(folder, &plugin)
        }),
        Call::SaveShow => save_show(&controller, file.as_deref(), id),
        Call::GetState => controller.show().map(|show| Message::state(&show)),
    })
    .await
    .expect("controller calls do not panic")
}

fn list_plugins(folder: &Path, id: serde_json::Value) -> Message {
    let (plugins, broken) = mixora_plugin::read_all(folder);
    let broken = broken.into_iter().map(|(folder, error)| BrokenPlugin {
        folder,
        error: error.to_string(),
    });
    Message::Plugins {
        id,
        plugins,
        broken: broken.collect(),
    }
}

/// Replies with the plugins there are afterwards.
fn change_plugins(
    controller: &Controller,
    folder: &Path,
    id: serde_json::Value,
    change: impl FnOnce(&Path) -> Result<(), PluginError>,
) -> Result<Message, ControlError> {
    if controller.role() != Role::Director {
        return Err(ControlError::NotAllowed(controller.role()));
    }
    Ok(match change(folder) {
        Ok(()) => list_plugins(folder, id),
        Err(e) => Message::Error {
            id,
            message: e.to_string(),
        },
    })
}

fn save_show(
    controller: &Controller,
    file: Option<&Path>,
    id: serde_json::Value,
) -> Result<Message, ControlError> {
    if controller.role() != Role::Director {
        return Err(ControlError::NotAllowed(controller.role()));
    }
    let show = controller.show()?;
    let saved = match file {
        Some(file) => file::write(file, &show).map_err(|e| format!("could not save: {e}")),
        None => Err("this Mixora was not started with a show file to save to".into()),
    };
    Ok(match saved {
        Ok(()) => Message::Result {
            id,
            events: Vec::new(),
        },
        Err(message) => Message::Error { id, message },
    })
}

fn api_diagnostics(
    controller: &Controller,
    id: serde_json::Value,
) -> Result<Message, ControlError> {
    use serde_json::json;
    let d = controller.diagnostics()?;
    let sources: Vec<_> = d
        .sources
        .iter()
        .map(|(input, s)| {
            json!({
                "input":input, "late":s.late, "received":s.received, "replaced":s.replaced, "age_ms":s.age_ms,
                "size":s.size
            })
        })
        .collect();
    let guests: Vec<_> = d
        .guests
        .iter()
        .map(|(&input, stats)| api_guest(input, stats))
        .collect();
    let omt = d.omt.iter().map(|(feed, s)| {
        json!({
            "feed": feed, "port": s.port, "viewers": s.viewers, "missed": s.missed,
            "preview": s.preview, "program": s.program
        })
    });
    let omt: Vec<_> = omt.collect();
    let mut outputs = serde_json::Map::new();
    for (name, stats, queue) in [
        ("recording", d.recording, d.recording_queue),
        ("streaming", d.streaming, d.streaming_queue),
        ("replay", d.replay, None),
    ] {
        if let Some(s) = stats {
            outputs.insert(
                name.into(),
                json!({
                    "input_format": s.input_format,
                    "video_factory": s.video_factory,
                    "submitted": s.submitted, "skipped": s.skipped,
                    "video_ms": s.video_ms, "audio_ms": s.audio_ms,
                    "skew_ms": s.skew_ms(), "queue": queue
                }),
            );
        }
    }
    Ok(Message::Diagnostics {
        id,
        data: json!({
            "rendered": d.frames.rendered, "dropped": d.frames.dropped,
            "missed_slots": {
                "wake": d.frames.wake_misses, "commands": d.frames.command_misses,
                "media": d.frames.media_misses, "render": d.frames.render_misses
            },
            "media_mean_us": d.frames.media_mean().as_micros(),
            "media_max_us": d.frames.media_max.as_micros(),
            "render_mean_us": d.frames.render_mean().as_micros(),
            "render_max_us": d.frames.render_max.as_micros(),
            "sources": sources, "guests": guests, "outputs": outputs, "omt": omt,
            "failed_inputs": d.input_errors.keys().collect::<Vec<_>>(),
            "failed_buses": d.bus_errors.keys().collect::<Vec<_>>()
        }),
    })
}

fn api_meters(controller: &Controller, id: serde_json::Value) -> Result<Message, ControlError> {
    use serde_json::json;
    let meters = controller.meters()?;
    let inputs: Vec<_> = meters
        .inputs
        .iter()
        .map(|(input, level)| {
            json!({"input": input, "peak_db": tenths(level.peak_db), "rms_db": tenths(level.rms_db)})
        })
        .collect();
    let buses: Vec<_> = meters
        .loudness
        .iter()
        .map(|&(bus, loudness)| {
            let other = meters.buses.iter().find(|(b, _)| *b == bus);
            let level = other.map_or(meters.master, |&(_, level)| level);
            json!({
                "bus": bus, "peak_db": tenths(level.peak_db), "rms_db": tenths(level.rms_db),
                "momentary": loudness.momentary.map(tenths),
                "short_term": loudness.short_term.map(tenths),
                "integrated": loudness.integrated.map(tenths),
                "range": loudness.range.map(tenths),
                "true_peak_db": loudness.true_peak_db.map(tenths)
            })
        })
        .collect();
    Ok(Message::Meters {
        id,
        data: json!({ "inputs": inputs, "buses": buses }),
    })
}

fn api_scopes(controller: &Controller, id: serde_json::Value) -> Result<Message, ControlError> {
    let scopes = controller.scopes(Output::Program)?;
    let [luma, red, green, blue] = &scopes.histogram;
    let [cb, cr] = scopes.average_color();
    let thousandths = |part: f64| (part * 1000.0).round() / 1000.0;
    let columns = scopes.waveform.chunks(WAVEFORM_COLUMNS);
    let waveform: Vec<_> = columns
        .map(|columns| {
            let used = |&level: &usize| columns.iter().any(|counts| counts[level] > 0);
            let lowest = (0..LEVELS).find(used);
            [lowest, (0..LEVELS).rfind(used)]
        })
        .collect();
    Ok(Message::Scopes {
        id,
        data: serde_json::json!({
            "histogram": {"luma": luma, "red": red, "green": green, "blue": blue},
            "waveform": waveform,
            "color": {"cb": thousandths(cb), "cr": thousandths(cr)}
        }),
    })
}

fn tenths(value: f32) -> f64 {
    (f64::from(value) * 10.0).round() / 10.0
}

fn api_guest(input: InputId, stats: &GuestStats) -> serde_json::Value {
    let share = |lost: f32| (f64::from(lost) * 1000.0).round() / 1000.0;
    serde_json::json!({
        "input": input,
        "round_trip_ms": stats.round_trip.map(|time| time.as_millis()),
        "receiving_kbps": stats.receiving / 1000,
        "sending_kbps": stats.sending / 1000,
        "lost_receiving": stats.lost_receiving.map(share),
        "lost_sending": stats.lost_sending.map(share)
    })
}

async fn send_state(socket: &mut WebSocket, api: &Api) -> Result<(), axum::Error> {
    match run(api, serde_json::Value::Null, Call::GetState).await {
        Ok(state) => send(socket, &state).await,
        Err(_) => socket.send(ws::Message::Close(None)).await,
    }
}

async fn send(socket: &mut WebSocket, message: &Message) -> Result<(), axum::Error> {
    socket
        .send(ws::Message::Text(message.to_json().into()))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_is_reported_in_round_numbers() {
        let stats = GuestStats {
            round_trip: Some(std::time::Duration::from_micros(42_700)),
            receiving: 2_100_900,
            sending: 640_000,
            lost_receiving: Some(0.03),
            lost_sending: None,
        };
        let expected = serde_json::json!({
            "input": 7, "round_trip_ms": 42, "receiving_kbps": 2100, "sending_kbps": 640,
            "lost_receiving": 0.03, "lost_sending": null
        });
        assert_eq!(api_guest(InputId(7), &stats), expected);
    }
}
