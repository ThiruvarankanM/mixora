use std::net::SocketAddr;

mod common;

use common::{get, request, start, start_with};
use futures_util::{SinkExt, StreamExt};
use mixora_control::{Access, Desk};
use mixora_core::Show;
use mixora_engine::EngineHandle;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(addr: SocketAddr) -> Socket {
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws"))
        .await
        .unwrap();
    socket
}

async fn next(socket: &mut Socket) -> Value {
    next_or_closed(socket).await.expect("the server hung up")
}

/// The next message, or `None` once the server has closed the connection.
async fn next_or_closed(socket: &mut Socket) -> Option<Value> {
    while let Some(Ok(message)) = socket.next().await {
        if let Message::Text(text) = message {
            let message: Value = serde_json::from_str(&text).unwrap();
            if !comes_by_itself(&message) {
                return Some(message);
            }
        }
    }
    None
}

/// Sent by the engine between frames, so at any point of a test.
fn comes_by_itself(message: &Value) -> bool {
    message["type"] == "operators"
        || [
            "minute_started",
            "tally_changed",
            "ptz_failed",
            "replay_ticked",
            "replay_camera_failed",
            "instant_replay_stopped",
        ]
        .contains(&message["event"].as_str().unwrap_or_default())
}

async fn call(socket: &mut Socket, request: Value) {
    socket
        .send(Message::Text(request.to_string().into()))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_get_state_results_and_each_others_events() {
    let Some((_engine, addr)) = start().await else {
        return;
    };
    let mut a = connect(addr).await;
    let mut b = connect(addr).await;
    for socket in [&mut a, &mut b] {
        let hello = next(socket).await;
        assert_eq!(hello["type"], "state");
        assert_eq!(hello["protocol"], 1);
        assert_eq!(hello["show"]["format"]["width"], 32);
    }

    let add = json!({"action": "add_input", "name": "Cam 1",
        "source": {"type": "color", "color": [255, 0, 0, 255]}});
    call(
        &mut a,
        json!({"id": "r1", "method": "apply", "action": add}),
    )
    .await;
    let mut got = [next(&mut a).await, next(&mut a).await];
    got.sort_by_key(|m| m["type"].as_str().unwrap().to_owned());
    assert_eq!(got[0]["type"], "event");
    assert_eq!(
        got[1],
        json!({"type": "result", "id": "r1",
        "events": [{"event": "input_added", "input": 1}]})
    );
    assert_eq!(
        next(&mut b).await,
        json!({"type": "event", "event": "input_added", "input": 1})
    );

    call(&mut b, json!({"method": "get_state"})).await;
    let state = next(&mut b).await;
    assert_eq!(state["show"]["inputs"][0]["name"], "Cam 1");
}

fn action(value: &Value) -> mixora_core::Action {
    serde_json::from_value(value.clone()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_hear_which_inputs_are_live_and_next() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let events = engine.controller().subscribe().unwrap();
    for name in ["One", "Two"] {
        let add = json!({"action": "add_input", "name": name,
            "source": {"type": "color", "color": [1, 2, 3, 255]}});
        engine.controller().apply(action(&add)).unwrap();
    }
    for set in [
        json!({"action": "set_program", "input": 2}),
        json!({"action": "set_preview", "input": 1}),
    ] {
        engine.controller().apply(action(&set)).unwrap();
    }
    let lit = json!({"event": "tally_changed", "program": [2], "preview": [1]});
    let wait = std::time::Duration::from_secs(15);
    while serde_json::to_value(events.recv_timeout(wait).unwrap()).unwrap() != lit {}

    let state = next(&mut connect(addr).await).await;
    let expected = json!({"program": [2], "preview": [1]});
    assert_eq!(state["show"]["tally"], expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_requests_and_rejected_actions_return_errors() {
    let Some((_engine, addr)) = start().await else {
        return;
    };
    let mut socket = connect(addr).await;
    next(&mut socket).await;

    call(&mut socket, json!({"id": 1, "method": "fly_to_moon"})).await;
    let reply = next(&mut socket).await;
    assert_eq!(reply["type"], "error");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .starts_with("invalid request")
    );

    call(
        &mut socket,
        json!({"id": 2, "method": "apply", "action": {"action": "cut"}}),
    )
    .await;
    assert_eq!(
        next(&mut socket).await,
        json!({"type": "error", "id": 2, "message": "no input is selected in preview"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn other_websites_cannot_connect() {
    let Some((_engine, addr)) = start().await else {
        return;
    };
    let mut request = format!("ws://{addr}/api/v1/ws")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", "https://evil.example".parse().unwrap());
    match tokio_tungstenite::connect_async(request).await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 403),
        other => panic!("expected 403, got {other:?}"),
    }

    let mut same = format!("ws://{addr}/api/v1/ws")
        .into_client_request()
        .unwrap();
    same.headers_mut()
        .insert("Origin", format!("http://{addr}").parse().unwrap());
    assert!(tokio_tungstenite::connect_async(same).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_the_browser_remote() {
    let Some((_engine, addr)) = start().await else {
        return;
    };
    for (path, kind, marker) in [
        ("/", "text/html", "/remote.js"),
        ("/remote.js", "text/javascript", "/api/v1/ws"),
        ("/remote.css", "text/css", "--program"),
        ("/tally", "text/html", "/tally.js"),
        ("/tally.js", "text/javascript", "/api/v1/ws"),
        ("/tally.css", "text/css", "body.program"),
    ] {
        let (status, headers, body) = get(addr, path).await;
        assert_eq!(status, 200, "{path}");
        assert!(headers.contains(&format!("content-type: {kind}")), "{path}");
        assert!(headers.contains("content-security-policy: default-src 'self'"));
        assert!(body.contains(marker), "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_requests_run_actions_and_read_the_show() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let mut watcher = connect(addr).await;
    next(&mut watcher).await;
    let post = async |headers: &str, body: &str| {
        let (status, _, body) = request(addr, "POST /api/v1/actions", headers, body).await;
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    };
    let add =
        r#"{"action":"add_input","name":"Cam 1","source":{"type":"color","color":[1,2,3,255]}}"#;
    let added = json!({"event": "input_added", "input": 1});
    assert_eq!(
        post("", add).await,
        (
            200,
            json!({"type": "result", "id": null, "events": [added]})
        )
    );
    assert_eq!(next(&mut watcher).await["event"], "input_added");

    let (status, headers, body) = get(addr, "/api/v1/state").await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: application/json"));
    let state: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(state["show"]["inputs"][0]["name"], "Cam 1");
    let (status, _, body) = get(addr, "/api/v1/diagnostics").await;
    assert_eq!(status, 200);
    assert!(body.contains("missed_slots"));
    let (status, _, body) = get(addr, "/api/v1/meters").await;
    assert_eq!(status, 200);
    let meters: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(meters["type"], "meters");
    assert!(meters["data"]["buses"].is_array());
    let (status, _, body) = get(addr, "/api/v1/scopes").await;
    assert_eq!(status, 200);
    let scopes: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(scopes["type"], "scopes");
    let pixels = 512 * 288;
    assert_eq!(scopes["data"]["histogram"]["luma"][0], pixels, "black");
    assert_eq!(scopes["data"]["waveform"], json!(vec![[0, 0]; 64]));
    assert_eq!(scopes["data"]["color"], json!({"cb": 0.0, "cr": 0.0}));

    for (headers, body, expected) in [
        ("", r#"{"action":"cut"}"#, 409),
        ("", r#"{"action":"fly_to_moon"}"#, 400),
        ("", "", 400),
        ("Origin: https://evil.example\r\n", add, 403),
    ] {
        assert_eq!(post(headers, body).await.0, expected, "{body}");
    }
    assert_eq!(engine.controller().show().unwrap().inputs().len(), 1);
    engine.stop().unwrap();
    assert_eq!(post("", add).await.0, 503);
}

struct Lines(tokio::io::BufReader<tokio::net::TcpStream>);

impl Lines {
    async fn open(engine: &EngineHandle, access: Access) -> Self {
        let desk = Desk::new(engine.controller(), access).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(desk.serve_tcp(listener));
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        Self(tokio::io::BufReader::new(stream))
    }

    async fn send(&mut self, text: &str) {
        use tokio::io::AsyncWriteExt;
        self.0.write_all(text.as_bytes()).await.unwrap();
    }

    /// The next message, or `None` once the server has closed the connection.
    async fn next(&mut self) -> Option<Value> {
        use tokio::io::AsyncBufReadExt;
        loop {
            let mut line = String::new();
            // Closing with unread input resets the connection on some systems.
            self.0.read_line(&mut line).await.unwrap_or(0);
            let message = serde_json::from_str(&line).ok()?;
            if !comes_by_itself(&message) {
                return Some(message);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tcp_clients_send_and_get_one_message_per_line() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let mut lines = Lines::open(&engine, Access::default()).await;
    assert_eq!(lines.next().await.unwrap()["type"], "state");
    let mut other = connect(addr).await;
    next(&mut other).await;

    // An event arriving in the middle of a line must not lose its first half.
    lines.send(r#"{"id":1,"method":"apply","#).await;
    let add = json!({"action": "add_input", "name": "Cam 1",
        "source": {"type": "color", "color": [1, 2, 3, 255]}});
    call(&mut other, json!({"method": "apply", "action": add})).await;
    assert_eq!(lines.next().await.unwrap()["event"], "input_added");
    lines
        .send("\"action\":{\"action\":\"set_preview\",\"input\":1}}\r\n")
        .await;
    let mut got = [lines.next().await.unwrap(), lines.next().await.unwrap()];
    got.sort_by_key(|m| m["type"].as_str().unwrap().to_owned());
    assert_eq!(got[0]["event"], "preview_changed");
    assert_eq!(got[1]["id"], 1);

    lines.send("{\"method\":\"fly_to_moon\"}\n").await;
    assert_eq!(lines.next().await.unwrap()["type"], "error");
    lines
        .send("POST / HTTP/1.1\r\n{\"method\":\"apply\",\"action\":{\"action\":\"cut\"}}\n")
        .await;
    assert_eq!(lines.next().await.unwrap()["type"], "error");
    assert_eq!(lines.next().await, None);
    assert_eq!(engine.controller().show().unwrap().program(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcp_clients_log_in_first() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let access = Access::new(Some("s3cret".into()), None).unwrap();
    for first in [
        r#"{"method":"login","password":"wrong"}"#,
        r#"{"method":"get_state"}"#,
    ] {
        let mut lines = Lines::open(&engine, access.clone()).await;
        lines.send(&format!("{first}\n")).await;
        assert_eq!(lines.next().await.unwrap()["message"], "password required");
        assert_eq!(lines.next().await, None);
    }
    let mut lines = Lines::open(&engine, access.clone()).await;
    lines
        .send("{\"method\":\"login\",\"password\":\"s3cret\"}\n")
        .await;
    assert_eq!(lines.next().await.unwrap()["type"], "state");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_guards_the_api_and_the_remote() {
    let Some((_engine, addr)) = start_with(Some("s3cret")).await else {
        return;
    };
    for path in [
        "/api/v1/state",
        "/api/v1/diagnostics",
        "/api/v1/meters",
        "/api/v1/scopes",
        "/api/v1/plugins",
        "/api/v1/program.jpg",
        "/api/v1/actions",
    ] {
        assert_eq!(get(addr, path).await.0, 401, "{path}");
    }
    let allowed = "Authorization: Bearer s3cret\r\n";
    let state = request(addr, "GET /api/v1/state", allowed, "").await;
    assert_eq!(state.0, 200);
    let (status, headers, _) = get(addr, "/").await;
    assert_eq!(status, 401);
    assert!(headers.contains("www-authenticate: basic"));
    match tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws")).await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 401),
        other => panic!("expected 401, got {other:?}"),
    }

    for (value, ok) in [("Bearer wrong", false), ("Bearer s3cret", true)] {
        let mut request = format!("ws://{addr}/api/v1/ws")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("Authorization", value.parse().unwrap());
        assert_eq!(
            tokio_tungstenite::connect_async(request).await.is_ok(),
            ok,
            "{value}"
        );
    }
}

#[test]
fn desktop_remote_follows_the_active_engine() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let Some((first, _)) = runtime.block_on(start()) else {
        return;
    };
    let Some((second, _)) = runtime.block_on(start()) else {
        return;
    };
    let mut remote = mixora_control::Remote::start(
        "127.0.0.1:0".parse().unwrap(),
        None,
        None,
        Access::default(),
        first.controller(),
    )
    .unwrap();
    let addr = remote.address();
    let deadline = std::time::Duration::from_secs(15);
    let mut client = runtime.block_on(async {
        tokio::time::timeout(deadline, async {
            let mut client = connect(addr).await;
            assert_eq!(next(&mut client).await["show"]["inputs"], json!([]));
            call(
                &mut client,
                json!({"method":"apply","action":{
                    "action":"add_input","name":"Logo","source":{"type":"color","color":[1,2,3,255]}
                }}),
            )
            .await;
            next(&mut client).await;
            next(&mut client).await;
            client
        })
        .await
        .expect("initial remote connection timed out")
    });
    assert_eq!(first.controller().show().unwrap().inputs()[0].name, "Logo");
    remote.switch_show(second.controller()).unwrap();
    runtime.block_on(async {
        tokio::time::timeout(deadline, async {
            assert_eq!(next_or_closed(&mut client).await, None);
            let mut fresh = connect(addr).await;
            assert_eq!(next(&mut fresh).await["show"]["inputs"], json!([]));
        })
        .await
        .expect("show change did not disconnect and reconnect");
    });
}

/// Sends `action` and returns its reply, skipping events.
async fn apply(socket: &mut Socket, action: Value) -> Value {
    call(
        socket,
        json!({"id": "apply", "method": "apply", "action": action}),
    )
    .await;
    loop {
        let message = next(socket).await;
        if message["id"] == "apply" {
            return message;
        }
    }
}

/// The show a client sees, skipping events.
async fn show(socket: &mut Socket) -> Value {
    call(socket, json!({"method": "get_state"})).await;
    loop {
        let message = next(socket).await;
        if message["type"] == "state" {
            return message["show"].clone();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_action_is_understood_and_keeps_clients_and_desktop_in_step() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let mut a = connect(addr).await;
    let mut b = connect(addr).await;
    for socket in [&mut a, &mut b] {
        next(socket).await;
    }
    let actions: Vec<Value> =
        serde_json::from_str(include_str!("../../mixora-core/tests/actions.json")).unwrap();
    let footage = std::env::temp_dir().join(format!("mixora-ws-{}", std::process::id()));
    for (index, mut action) in actions.into_iter().enumerate() {
        let name = action["action"].clone();
        if name == "start_instant_replay" {
            action["folder"] = json!(footage);
        }
        // Later actions need the 100 ms transition to finish.
        while engine.controller().show().unwrap().transition().is_some()
            && name != "set_transition_position"
        {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let sender = if index % 2 == 0 { &mut a } else { &mut b };
        let reply = apply(sender, action).await;
        if reply["type"] == "error" {
            let message = reply["message"].as_str().unwrap();
            assert!(!message.starts_with("invalid request"), "{name}: {message}");
        }
        let desktop = loop {
            let live = engine.controller().show().unwrap();
            let saved = Show::from_show_file(&live.to_show_file()).unwrap();
            // A file saves where a moving input is going, so let it arrive.
            if name != "move_input" || live.inputs() == saved.inputs() {
                break saved;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        };
        // Through text, as clients get it: `json!` alone widens 0.1 to 0.10000000149.
        let inputs = serde_json::to_string(desktop.inputs()).unwrap();
        let mut inputs: Value = serde_json::from_str(&inputs).unwrap();
        // Clients get effects without their code.
        for input in inputs.as_array_mut().unwrap() {
            if let Some(code) = input.pointer_mut("/effect/code") {
                *code = "".into();
            }
        }
        for socket in [&mut a, &mut b] {
            let seen = show(socket).await;
            assert_eq!(seen["inputs"], inputs, "{name}");
            assert_eq!(seen["program"], json!(desktop.program()), "{name}");
            assert_eq!(seen["preview"], json!(desktop.preview()), "{name}");
        }
    }
    drop(b);
    let mut back = connect(addr).await;
    assert_eq!(next(&mut back).await["show"], show(&mut a).await);
    drop(engine);
    let _ = std::fs::remove_dir_all(footage);
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_follow_the_instant_replay() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let mut client = connect(addr).await;
    next(&mut client).await;
    let before = show(&mut client).await["instant_replay"].clone();
    assert_eq!(before["recording"], false);
    assert_eq!(before["moments"], json!([]));
    let replay = json!({"type": "replay"});
    let add = json!({"action": "add_input", "name": "Replay", "source": replay});
    apply(&mut client, add).await;
    let input = engine
        .controller()
        .show()
        .unwrap()
        .inputs()
        .last()
        .unwrap()
        .id;
    let after = show(&mut client).await["instant_replay"]["players"].clone();
    let player = &after[input.0.to_string()];
    assert_eq!(player["angles"], json!([1]));
    assert_eq!(player["live"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_reading_does_not_hold_up_another() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let _stalled = connect(addr).await;
    let mut operator = connect(addr).await;
    for id in 1..=2 {
        let source = json!({"type": "color", "color": [id, 0, 0, 255]});
        let add = json!({"action": "add_input", "name": "x".repeat(2000), "source": source});
        apply(&mut operator, add).await;
    }
    apply(&mut operator, json!({"action": "set_program", "input": 1})).await;
    apply(&mut operator, json!({"action": "set_preview", "input": 2})).await;
    // More events than one client may fall behind by.
    let floods: Vec<_> = (0..16)
        .map(|_| {
            let controller = engine.controller();
            std::thread::spawn(move || {
                for round in 0..100 {
                    let name = format!("{round}{}", "x".repeat(4000));
                    let input = mixora_core::InputId(1);
                    controller
                        .apply(mixora_core::Action::RenameInput { input, name })
                        .unwrap();
                }
            })
        })
        .collect();
    tokio::task::spawn_blocking(|| floods.into_iter().for_each(|f| f.join().unwrap()))
        .await
        .unwrap();
    let cut = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        apply(&mut operator, json!({"action": "cut"})),
    )
    .await
    .expect("the stalled client blocked the operator");
    assert_eq!(cut["type"], "result");
    assert_eq!(
        engine.controller().show().unwrap().program(),
        Some(mixora_core::InputId(2))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_see_the_current_row_but_not_the_address() {
    let Some((_engine, addr)) = start().await else {
        return;
    };
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("api-scores.csv");
    std::fs::write(&file, "Team,Points\nLions,3\nBears,5\n").unwrap();
    let mut client = connect(addr).await;
    next(&mut client).await;
    let source = json!({"name": "Scores", "from": file});
    apply(
        &mut client,
        json!({"action": "set_data_source", "source": source}),
    )
    .await;
    let mut state = Value::Null;
    for _ in 0..200 {
        state = show(&mut client).await["data"][0].clone();
        if state["rows"] == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    apply(
        &mut client,
        json!({"action": "next_data_row", "name": "scores"}),
    )
    .await;
    let now = show(&mut client).await["data"][0].clone();
    assert_eq!(state["values"], json!(["Lions", "3"]));
    assert_eq!(
        now,
        json!({"name": "Scores", "columns": ["Team", "Points"], "rows": 2, "row": 2,
               "values": ["Bears", "5"], "error": null})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_program_picture_shows_what_is_on_air() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    let controller = engine.controller();
    let color = mixora_core::Rgba([200, 40, 90, 255]);
    let source = mixora_core::InputSource::Color { color };
    let name = "Red".into();
    let add = mixora_core::Action::AddInput { name, source };
    controller.apply(add).unwrap();
    let input = controller.show().unwrap().inputs()[0].id;
    let air = mixora_core::Action::SetProgram { input };
    controller.apply(air).unwrap();
    let file = std::env::temp_dir().join(format!("mixora-on-air-{}.jpg", std::process::id()));
    let start = std::time::Instant::now();
    loop {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let ask = "GET /api/v1/program.jpg HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
        let mut answer = Vec::new();
        tokio::io::AsyncWriteExt::write_all(&mut stream, ask.as_bytes())
            .await
            .unwrap();
        tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut answer)
            .await
            .unwrap();
        let body = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let head = String::from_utf8_lossy(&answer[..body]).to_lowercase();
        assert!(head.contains("content-type: image/jpeg"), "{head}");
        std::fs::write(&file, &answer[body..]).unwrap();
        let picture = mixora_media::load_image(&file).unwrap();
        let pixel = &picture.rgba[..3];
        let near = pixel.iter().zip([200, 40, 90]);
        if near.into_iter().all(|(&got, want)| got.abs_diff(want) < 6) {
            std::fs::remove_file(file).unwrap();
            return;
        }
        assert!(start.elapsed().as_secs() < 15, "{pixel:?}");
    }
}
