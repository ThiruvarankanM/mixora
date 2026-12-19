use std::net::SocketAddr;

use futures_util::{SinkExt, StreamExt};
use mixora_core::{FrameRate, Show, VideoFormat};
use mixora_engine::{Engine, EngineHandle};
use mixora_render::RenderError;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start() -> Option<(EngineHandle, SocketAddr)> {
    start_with(None).await
}

async fn start_with(password: Option<&str>) -> Option<(EngineHandle, SocketAddr)> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    let engine = match Engine::spawn(show) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) => {
            eprintln!("skipping GPU test: {e}");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let app = mixora_control::router(engine.controller(), password.map(str::to_owned)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Some((engine, addr))
}

async fn connect(addr: SocketAddr) -> Socket {
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws"))
        .await
        .unwrap();
    socket
}

async fn next(socket: &mut Socket) -> Value {
    loop {
        if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
            return serde_json::from_str(&text).unwrap();
        }
    }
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
    ] {
        let (status, headers, body) = get(addr, path).await;
        assert_eq!(status, 200, "{path}");
        assert!(headers.contains(&format!("content-type: {kind}")), "{path}");
        assert!(headers.contains("content-security-policy: default-src 'self'"));
        assert!(body.contains(marker), "{path}");
    }
}

async fn get(addr: SocketAddr, path: &str) -> (u16, String, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head[9..12].parse().unwrap();
    (status, head.to_ascii_lowercase(), body.to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_guards_the_api_and_the_remote() {
    let Some((_engine, addr)) = start_with(Some("s3cret")).await else {
        return;
    };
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
    let mut remote =
        mixora_control::Remote::start("127.0.0.1:0".parse().unwrap(), None, first.controller())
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
            assert!(!matches!(client.next().await, Some(Ok(Message::Text(_)))));
            let mut fresh = connect(addr).await;
            assert_eq!(next(&mut fresh).await["show"]["inputs"], json!([]));
        })
        .await
        .expect("show change did not disconnect and reconnect");
    });
}
