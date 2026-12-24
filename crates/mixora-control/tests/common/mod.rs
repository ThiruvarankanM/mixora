// Not every test file uses every helper.
#![allow(dead_code)]

use std::net::SocketAddr;

use mixora_control::{Access, Desk};
use mixora_core::{FrameRate, Show, VideoFormat};
use mixora_engine::{Engine, EngineHandle};
use mixora_render::RenderError;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub async fn start() -> Option<(EngineHandle, SocketAddr)> {
    start_with(None).await
}

pub async fn start_with(password: Option<&str>) -> Option<(EngineHandle, SocketAddr)> {
    let password = password.map(str::to_owned);
    start_for(Access::new(password, None).unwrap()).await
}

pub async fn start_for(access: Access) -> Option<(EngineHandle, SocketAddr)> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    let engine = match Engine::spawn(show) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let app = Desk::new(engine.controller(), access).unwrap().router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Some((engine, addr))
}

pub async fn get(addr: SocketAddr, path: &str) -> (u16, String, String) {
    request(addr, &format!("GET {path}"), "", "").await
}

/// Sends one request; each of `headers` ends with a line break.
pub async fn request(
    addr: SocketAddr,
    line: &str,
    headers: &str,
    body: &str,
) -> (u16, String, String) {
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    exchange(stream, addr, line, headers, body).await
}

pub async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    addr: SocketAddr,
    line: &str,
    headers: &str,
    body: &str,
) -> (u16, String, String) {
    let length = body.len();
    let request = format!(
        "{line} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{headers}Content-Length: {length}\r\n\r\n{body}"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head[9..12].parse().unwrap();
    (status, head.to_ascii_lowercase(), body.to_owned())
}
