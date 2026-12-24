#![cfg(feature = "gstreamer")]

mod common;

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{exchange, start};
use mixora_control::{GuestOptions, GuestServer};
use mixora_core::{Action, InputSource, Sender};
use mixora_engine::EngineHandle;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

const KEY: &str = "abcdefghijklmnop";
const OFFER: &str = "Content-Type: application/sdp\r\n";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("mixora-guests-{name}-{}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn serve(engine: &EngineHandle, folder: &Path, host: Option<&str>) -> GuestServer {
    let options = GuestOptions {
        address: "127.0.0.1:0".parse().unwrap(),
        host: host.map(str::to_owned),
        folder: folder.to_owned(),
    };
    GuestServer::start(options, engine.controller()).unwrap()
}

/// Asks as a browser that trusts the certificate in `folder`.
async fn ask(
    server: &GuestServer,
    folder: &Path,
    line: &str,
    headers: &str,
    body: &str,
) -> (u16, String, String) {
    let mut roots = RootCertStore::empty();
    let trusted = CertificateDer::from_pem_file(folder.join("guests.crt")).unwrap();
    roots.add(trusted).unwrap();
    let provider = Arc::new(aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let address = server.address().into();
    let stream = TcpStream::connect(address).await.unwrap();
    let name = ServerName::from(std::net::IpAddr::from(Ipv4Addr::LOCALHOST));
    let connector = TlsConnector::from(Arc::new(config));
    let stream = connector.connect(name, stream).await.unwrap();
    exchange(stream, address, line, headers, body).await
}

#[tokio::test]
async fn guests_get_the_page_and_nothing_else() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let folder = Folder::new("page");
    let server = serve(&engine, &folder.0, None);
    let link = server.link(KEY);
    assert_eq!(link, format!("https://{}/join/{KEY}", server.address()));

    for path in [&format!("/join/{KEY}"), "/join.js", "/join.css"] {
        let (status, _, body) = ask(&server, &folder.0, &format!("GET {path}"), "", "").await;
        assert_eq!(status, 200, "{path}");
        assert!(!body.is_empty(), "{path}");
    }
    for path in ["/", "/api/v1/ws", "/api/v1/show", "/remote"] {
        let (status, ..) = ask(&server, &folder.0, &format!("GET {path}"), "", "").await;
        assert_eq!(status, 404, "{path}");
    }
}

#[tokio::test]
async fn only_the_link_of_an_input_lets_a_guest_in() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let folder = Folder::new("link");
    let server = serve(&engine, &folder.0, None);
    let line = format!("POST /whip/{KEY}");
    let join = |headers| ask(&server, &folder.0, &line, headers, "hello");
    assert_eq!(join("Content-Type: text/plain\r\n").await.0, 415);
    assert_eq!(join(OFFER).await.0, 404);

    let add = Action::AddInput {
        name: "Guest".into(),
        source: InputSource::Guest {
            key: KEY.into(),
            waiting: false,
        },
    };
    engine.controller().apply(add).unwrap();
    let open = async {
        // The input opens in the background.
        while join(OFFER).await.0 == 404 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(15), open)
        .await
        .unwrap();
    assert_eq!(
        join(OFFER).await.0,
        400,
        "the link is known, the offer is not one"
    );

    let Some((other, _)) = start().await else {
        return;
    };
    server.switch_show(other.controller());
    assert_eq!(join(OFFER).await.0, 404, "the new show has no guests");
}

#[tokio::test]
async fn a_guest_waits_and_writes_with_the_producer() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let folder = Folder::new("room");
    let server = serve(&engine, &folder.0, None);
    let controller = engine.controller();
    let get = format!("GET /room/{KEY}");
    let post = format!("POST /room/{KEY}");
    let json = "Content-Type: application/json\r\n";
    let look = || async {
        let (status, _, body) = ask(&server, &folder.0, &get, "", "").await;
        let room: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        (status, room)
    };
    let write = |headers, body| ask(&server, &folder.0, &post, headers, body);
    assert_eq!(look().await.0, 404);
    assert_eq!(write(json, r#"{"text": "Hello"}"#).await.0, 404);

    let key = KEY.into();
    let source = InputSource::Guest { key, waiting: true };
    let name = "Guest".into();
    controller.apply(Action::AddInput { name, source }).unwrap();
    let input = controller.show().unwrap().inputs().last().unwrap().id;
    let becomes = |place: &'static str| async move {
        let changed = async {
            while look().await.1["place"] != place {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let changed = tokio::time::timeout(Duration::from_secs(15), changed);
        assert!(changed.await.is_ok(), "{place}");
    };
    becomes("waiting").await;

    let refused = write("Content-Type: text/plain\r\n", r#"{"text": "Hello"}"#);
    assert_eq!(refused.await.0, 415);
    assert_eq!(write(json, "Hello").await.0, 400);
    assert_eq!(write(json, r#"{"text": "Hello"}"#).await.0, 204);
    assert_eq!(write(json, r#"{"text": "Hello?"}"#).await.0, 429);
    let answer = Action::SendGuestMessage {
        input,
        from: Sender::Producer,
        text: "On in five".into(),
    };
    controller.apply(answer).unwrap();
    let messages = serde_json::json!([
        { "id": 1, "from": "guest", "text": "Hello" },
        { "id": 2, "from": "producer", "text": "On in five" },
    ]);
    assert_eq!(look().await.1["messages"], messages);

    let waiting = false;
    let let_in = Action::SetGuestWaiting { input, waiting };
    controller.apply(let_in).unwrap();
    becomes("in_show").await;
    controller.apply(Action::SetProgram { input }).unwrap();
    becomes("on_air").await;
}

#[tokio::test]
async fn the_certificate_stays_the_same_for_a_year() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let folder = Folder::new("certificate");
    let file = folder.0.join("guests.crt");
    let server = serve(&engine, &folder.0, Some("studio.example"));
    assert!(server.link(KEY).starts_with("https://studio.example:"));
    drop(server);
    let made = std::fs::read(&file).unwrap();

    drop(serve(&engine, &folder.0, None));
    assert_eq!(std::fs::read(&file).unwrap(), made);

    let long_ago = std::time::SystemTime::now() - Duration::from_hours(400 * 24);
    let age = || {
        let file = std::fs::File::options().write(true).open(&file).unwrap();
        file.set_modified(long_ago).unwrap();
    };
    age();
    drop(serve(&engine, &folder.0, None));
    let renewed = std::fs::read(&file).unwrap();
    assert_ne!(renewed, made);

    // Without the first line it counts as the user's own.
    let own = renewed.splitn(2, |&byte| byte == b'\n').nth(1).unwrap();
    std::fs::write(&file, own).unwrap();
    age();
    drop(serve(&engine, &folder.0, None));
    assert_eq!(std::fs::read(&file).unwrap(), own);
}
