mod common;

use std::net::SocketAddr;
use std::num::NonZeroUsize;
use std::time::Duration;

use common::{get, request, start, start_with};
use mixora_control::{Access, Desk};
use mixora_core::{Action, InputId, InputSource, Rgba};
use mixora_engine::EngineHandle;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn add(engine: &EngineHandle, names: &[&str]) {
    for name in names {
        let source = InputSource::Color { color: Rgba::BLACK };
        let name = (*name).to_owned();
        let add = Action::AddInput { name, source };
        engine.controller().apply(add).unwrap();
    }
}

struct Client(BufReader<TcpStream>);

impl Client {
    async fn open(engine: &EngineHandle) -> Self {
        let desk = Desk::new(engine.controller(), Access::default()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        tokio::spawn(desk.serve_compat(listener));
        Self(BufReader::new(TcpStream::connect(addr).await.unwrap()))
    }

    async fn send(&mut self, line: &str) {
        let line = format!("{line}\r\n");
        self.0.write_all(line.as_bytes()).await.unwrap();
    }

    /// The next line, or an empty one once the server has closed the connection.
    async fn next(&mut self) -> String {
        let mut line = String::new();
        let read = self.0.read_line(&mut line);
        let read = tokio::time::timeout(Duration::from_secs(15), read).await;
        read.expect("no answer").unwrap_or(0);
        line.trim_end().to_owned()
    }

    async fn ask(&mut self, line: &str) -> String {
        self.send(line).await;
        self.next().await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_functions_change_the_show_and_the_state_is_xml() {
    let Some((engine, addr)) = start().await else {
        return;
    };
    add(&engine, &["Cam <1>", "Cam 2"]);
    let (status, _, _) = get(addr, "/api/?Function=CutDirect&Input=Cam%202").await;
    assert_eq!(status, 200);
    let program = || engine.controller().show().unwrap().program();
    assert_eq!(program(), Some(InputId(2)));

    for path in ["/api", "/api/", "/API/"] {
        let (status, headers, xml) = get(addr, path).await;
        assert_eq!(status, 200);
        assert!(headers.contains("text/xml"));
        assert!(xml.starts_with("<vmix><version>") && xml.ends_with("</vmix>"));
        assert!(xml.contains("title=\"Cam &lt;1&gt;\""));
        assert!(xml.contains("<active>2</active>"));
    }
    let name = "Slides".to_owned();
    let path = "slides.pdf".into();
    let (page, pages) = (NonZeroUsize::MIN, 0);
    let source = InputSource::Pdf { path, page, pages };
    let add = Action::AddInput { name, source };
    engine.controller().apply(add).unwrap();
    let turn = "/api/?Function=SelectIndex&Input=Slides&Value=2";
    assert_eq!(get(addr, turn).await.0, 200);
    let (_, _, xml) = get(addr, "/api").await;
    assert!(xml.contains("type=\"PDF\"") && xml.contains("selectedIndex=\"2\""));

    for wrong in ["?Function=FlyToMoon", "?Function=Cut&Input=9", "?Input=1"] {
        assert_eq!(get(addr, &format!("/api/{wrong}")).await.0, 500, "{wrong}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn other_web_pages_and_strangers_cannot_use_http_functions() {
    let Some((engine, addr)) = start_with(Some("s3cret")).await else {
        return;
    };
    add(&engine, &["Cam 1"]);
    let line = "GET /api/?Function=CutDirect&Input=1";
    assert_eq!(request(addr, line, "", "").await.0, 401);
    let password = "Authorization: Bearer s3cret\r\n";
    for header in [
        "Origin: http://evil.example\r\n",
        "Sec-Fetch-Site: cross-site\r\n",
        "Sec-Fetch-Site: same-site\r\n",
    ] {
        let headers = format!("{password}{header}");
        assert_eq!(request(addr, line, &headers, "").await.0, 403, "{header}");
    }
    assert_eq!(engine.controller().show().unwrap().program(), None);
    assert_eq!(request(addr, line, password, "").await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcp_commands_are_answered_in_the_published_format() {
    let Some((engine, _)) = start().await else {
        return;
    };
    add(&engine, &["Cam 1", "Cam 2", "Cam 3"]);
    let mut client = Client::open(&engine).await;
    for (line, reply) in [
        ("PING", "PING OK PONG"),
        ("TALLY", "TALLY OK 000"),
        ("FUNCTION cutDirect input=1&mix=0", "FUNCTION OK cutDirect"),
        ("FUNCTION PreviewInput Input=3", "FUNCTION OK PreviewInput"),
        ("tally", "TALLY OK 102"),
        ("ACTS Input 1", "ACTS OK Input 1 1"),
        ("ACTS InputPreview 1", "ACTS OK InputPreview 1 0"),
        ("ACTS InputVolume 9", "ACTS ER No Input"),
        ("ACTS BusASolo", "ACTS OK BusASolo 0"),
        ("ACTS ReplayQuadMode", "ACTS ER Unknown Activator"),
        ("XMLTEXT vmix/inputs/input[2]/@title", "XMLTEXT OK Cam 2"),
        ("XMLTEXT vmix/active", "XMLTEXT OK 1"),
        ("XMLTEXT vmix/moon", "XMLTEXT ER No Such Path"),
        ("SUBSCRIBE MOON", "SUBSCRIBE ER Unknown Topic"),
        ("DANCE", "DANCE ER Unknown Command"),
    ] {
        assert_eq!(client.ask(line).await, reply, "{line}");
    }
    let reply = client.ask("FUNCTION FlyToMoon").await;
    assert!(reply.starts_with("FUNCTION ER "), "{reply}");

    let header = client.ask("XML").await;
    let length = header.strip_prefix("XML ").unwrap().parse().unwrap();
    let mut xml = vec![0; length];
    client.0.read_exact(&mut xml).await.unwrap();
    let xml = String::from_utf8(xml).unwrap();
    assert!(xml.starts_with("<vmix>") && xml.ends_with("</vmix>\r\n"));
    assert_eq!(client.ask("PING").await, "PING OK PONG");
    assert_eq!(client.ask("QUIT").await, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribers_hear_of_changes_until_they_leave() {
    let Some((engine, _)) = start().await else {
        return;
    };
    add(&engine, &["Cam 1", "Cam 2"]);
    let mut tally = Client::open(&engine).await;
    let mut acts = Client::open(&engine).await;
    assert_eq!(tally.ask("SUBSCRIBE TALLY").await, "SUBSCRIBE OK TALLY");
    assert_eq!(tally.next().await, "TALLY OK 00");
    assert_eq!(acts.ask("SUBSCRIBE ACTS").await, "SUBSCRIBE OK ACTS");

    let input = InputId(2);
    let apply = |action| engine.controller().apply(action).unwrap();
    apply(Action::SetProgram { input });
    assert_eq!(tally.next().await, "TALLY OK 01");
    assert_eq!(acts.next().await, "ACTS OK Input 2 1");
    apply(Action::SetOverlay {
        channel: 1,
        input: Some(InputId(1)),
    });
    assert_eq!(tally.next().await, "TALLY OK 11");
    assert_eq!(acts.next().await, "ACTS OK Overlay1 1 1");

    assert_eq!(tally.ask("UNSUBSCRIBE TALLY").await, "UNSUBSCRIBE OK TALLY");
    apply(Action::SetOverlay {
        channel: 1,
        input: None,
    });
    assert_eq!(acts.next().await, "ACTS OK Overlay1 1 0");
    assert_eq!(tally.ask("PING").await, "PING OK PONG");
}

#[tokio::test(flavor = "multi_thread")]
async fn web_pages_cannot_reach_the_tcp_commands() {
    let Some((engine, _)) = start().await else {
        return;
    };
    add(&engine, &["Cam 1"]);
    let mut client = Client::open(&engine).await;
    client
        .send("POST / HTTP/1.1\r\n\r\nFUNCTION CutDirect Input=1")
        .await;
    assert_eq!(client.next().await, "");
    assert_eq!(engine.controller().show().unwrap().program(), None);
}
