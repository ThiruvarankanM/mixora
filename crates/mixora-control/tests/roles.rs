mod common;

use std::time::Duration;

use common::{get, request, start_for};
use futures_util::{SinkExt, StreamExt};
use mixora_control::{Access, Desk, User};
use mixora_core::{Action, InputSource, Rgba, Role};
use mixora_engine::EngineHandle;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const VOLUME: &str = r#"{"action":"set_audio","input":1,"audio":{"gain_db":-6.0}}"#;
const OVERLAY: &str = r#"{"action":"set_overlay","channel":1,"input":2}"#;
const PREVIEW: &str = r#"{"action":"set_preview","input":1}"#;

fn crew() -> Access {
    let user = |name: &str, role| User {
        name: name.into(),
        password: format!("{name}-pass"),
        role,
    };
    Access {
        password: Some("s3cret".into()),
        users: vec![
            user("Dana", Role::Director),
            user("Ben", Role::Audio),
            user("Gia", Role::Graphics),
            user("Vic", Role::Viewer),
        ],
    }
}

/// HTTP Basic auth for one of the crew.
fn login(name: &str) -> String {
    use base64::Engine as _;
    let text = format!("{name}:{name}-pass");
    let text = base64::engine::general_purpose::STANDARD.encode(text);
    format!("Basic {text}")
}

fn add_inputs(engine: &EngineHandle) {
    for name in ["Cam", "Logo"] {
        let source = InputSource::Color { color: Rgba::BLACK };
        let name = name.to_owned();
        let add = Action::AddInput { name, source };
        engine.controller().apply(add).unwrap();
    }
}

async fn connect(addr: std::net::SocketAddr, name: &str) -> Socket {
    let mut request = format!("ws://{addr}/api/v1/ws")
        .into_client_request()
        .unwrap();
    let headers = request.headers_mut();
    headers.insert("Authorization", login(name).parse().unwrap());
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// The next message that `wanted` accepts.
async fn until(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Value {
    let search = async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            if let Message::Text(text) = message {
                let message = serde_json::from_str(&text).unwrap();
                if wanted(&message) {
                    return message;
                }
            }
        }
    };
    let found = tokio::time::timeout(Duration::from_secs(15), search).await;
    found.expect("the message did not come")
}

async fn apply(socket: &mut Socket, action: &str) -> Value {
    let action: Value = serde_json::from_str(action).unwrap();
    let call = json!({"id": "apply", "method": "apply", "action": action});
    let call = Message::Text(call.to_string().into());
    socket.send(call).await.unwrap();
    until(socket, |message| message["id"] == "apply").await
}

/// Waits until the crew that `socket` sees is `expected`.
async fn sees(socket: &mut Socket, expected: Value) {
    until(socket, |message| message["operators"] == expected).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_role_changes_only_its_part_of_the_show() {
    let Some((engine, addr)) = start_for(crew()).await else {
        return;
    };
    add_inputs(&engine);
    for (name, allowed) in [
        ("Ben", [true, false, false]),
        ("Gia", [false, true, false]),
        ("Vic", [false, false, false]),
        ("Dana", [true, true, true]),
    ] {
        let headers = format!("Authorization: {}\r\n", login(name));
        let mut socket = connect(addr, name).await;
        for (action, allowed) in [VOLUME, OVERLAY, PREVIEW].into_iter().zip(allowed) {
            let (status, _, body) = request(addr, "POST /api/v1/actions", &headers, action).await;
            assert_eq!(status, if allowed { 200 } else { 403 }, "{name}: {body}");
            let reply = apply(&mut socket, action).await;
            let expected = if allowed { "result" } else { "error" };
            assert_eq!(reply["type"], expected, "{name}: {reply}");
        }
        let state = request(addr, "GET /api/v1/state", &headers, "").await;
        assert_eq!(state.0, 200, "{name} may look");
        // The compatible API does not say why a function failed, so look at the show.
        let program = || engine.controller().show().unwrap().program();
        let cut = "GET /api/?Function=CutDirect&Input=1";
        request(addr, cut, &headers, "").await;
        assert_eq!(program().is_some(), name == "Dana", "{name}");
    }
    assert_eq!(get(addr, "/api/v1/state").await.0, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn operators_work_at_once_and_see_who_is_there() {
    let Some((engine, addr)) = start_for(crew()).await else {
        return;
    };
    add_inputs(&engine);
    let person = |name: &str, role: &str| json!({"name": name, "role": role});
    let (ben, gia) = (person("Ben", "audio"), person("Gia", "graphics"));
    let mut sound = connect(addr, "Ben").await;
    let first = until(&mut sound, |message| message["type"] == "operators").await;
    assert_eq!(first["you"], ben);
    assert_eq!(first["operators"], json!([ben]));
    let mut titles = connect(addr, "Gia").await;
    sees(&mut sound, json!([ben, gia])).await;
    sees(&mut titles, json!([ben, gia])).await;

    let volumes = async {
        for step in 1_u8..=50 {
            let gain = -f32::from(step) / 2.0;
            let action = json!({"action": "set_audio", "input": 1, "audio": {"gain_db": gain}});
            assert_eq!(
                apply(&mut sound, &action.to_string()).await["type"],
                "result"
            );
        }
    };
    let overlays = async {
        for step in 1_u8..=50 {
            let input = if step % 2 == 0 { json!(2) } else { Value::Null };
            let action = json!({"action": "set_overlay", "channel": 1, "input": input});
            assert_eq!(
                apply(&mut titles, &action.to_string()).await["type"],
                "result"
            );
        }
    };
    tokio::join!(volumes, overlays);
    let show = engine.controller().show().unwrap();
    let gain = show.inputs()[0].audio.gain_db;
    assert!((gain + 25.0).abs() < f32::EPSILON, "{gain}");
    assert_eq!(show.overlays()[0], Some(show.inputs()[1].id));

    titles.close(None).await.unwrap();
    sees(&mut sound, json!([ben])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tcp_clients_log_in_by_name() {
    let Some((engine, _)) = start_for(Access::default()).await else {
        return;
    };
    add_inputs(&engine);
    let desk = Desk::new(engine.controller(), crew()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(desk.clone().serve_tcp(listener));
    for (user, password, role) in [
        ("Ben", "Ben-pass", Some(Role::Audio)),
        ("", "s3cret", Some(Role::Director)),
        ("Ben", "Gia-pass", None),
    ] {
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut stream = BufReader::new(stream);
        let login = json!({"method": "login", "user": user, "password": password});
        let cut = format!(r#"{{"id":1,"method":"apply","action":{PREVIEW}}}"#);
        let text = format!("{login}\n{cut}\n");
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut lines = stream.lines();
        let mut reply = Value::Null;
        while let Ok(Some(line)) = lines.next_line().await {
            reply = serde_json::from_str(&line).unwrap();
            if reply["id"] == 1 {
                break;
            }
        }
        let expected = match role {
            Some(Role::Director) => "result",
            _ => "error",
        };
        assert_eq!(reply["type"], expected, "{user}: {reply}");
        let there: Vec<Role> = desk.operators().iter().map(|one| one.role).collect();
        assert!(role.is_none_or(|role| there.contains(&role)), "{there:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn directors_save_the_show_from_afar() {
    let Some((engine, open)) = start_for(Access::default()).await else {
        return;
    };
    add_inputs(&engine);
    let folder = std::env::temp_dir().join(format!("mixora-remote-save-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("show.json");
    let desk = Desk::new(engine.controller(), crew()).unwrap();
    let app = desk.saving_to(path.clone()).router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let save = json!({"id": "save", "method": "save_show"}).to_string();
    for (name, expected) in [("Ben", "error"), ("Dana", "result")] {
        let mut socket = connect(addr, name).await;
        let call = Message::Text(save.clone().into());
        socket.send(call).await.unwrap();
        let reply = until(&mut socket, |message| message["id"] == "save").await;
        assert_eq!(reply["type"], expected, "{name}: {reply}");
        assert_eq!(path.exists(), name == "Dana");
    }
    let saved = mixora_control::file::read(&path).unwrap();
    assert_eq!(saved.inputs(), engine.controller().show().unwrap().inputs());
    std::fs::remove_dir_all(folder).unwrap();

    let mut socket = connect(open, "Dana").await;
    socket.send(Message::Text(save.into())).await.unwrap();
    let reply = until(&mut socket, |message| message["id"] == "save").await;
    assert_eq!(reply["type"], "error", "there is no file to save to");
}

#[tokio::test(flavor = "multi_thread")]
async fn directors_change_plugins_from_afar() {
    let Some((engine, _)) = start_for(Access::default()).await else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("mixora-remote-plugins-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("plugin.json", options).unwrap();
    let manifest = json!({"mixora_plugin": 1, "id": "pack", "name": "Pack", "version": "1.0"});
    std::io::Write::write_all(&mut zip, manifest.to_string().as_bytes()).unwrap();
    zip.finish().unwrap();

    let desk = Desk::new(engine.controller(), crew()).unwrap();
    let app = desk.plugins_in(folder.join("plugins")).router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let install = json!({"method": "install_plugin", "from": file});
    let update = json!({"method": "update_plugin", "plugin": "pack"});
    let remove = json!({"method": "remove_plugin", "plugin": "pack"});
    for (name, mut call, expected) in [
        ("Ben", install.clone(), None),
        ("Dana", install, Some(1)),
        ("Ben", remove.clone(), None),
        // It has no address for updates.
        ("Dana", update, None),
        ("Dana", remove.clone(), Some(0)),
        ("Dana", remove, None),
    ] {
        call["id"] = "change".into();
        let mut socket = connect(addr, name).await;
        let message = Message::Text(call.to_string().into());
        socket.send(message).await.unwrap();
        let reply = until(&mut socket, |message| message["id"] == "change").await;
        let plugins = reply["plugins"].as_array().map(Vec::len);
        assert_eq!(plugins, expected, "{call}: {reply}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}
