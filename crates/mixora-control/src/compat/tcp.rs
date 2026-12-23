use std::time::Duration;

use mixora_core::Event;
use mixora_engine::Controller;
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};

use super::acts::{self, Acts};
use super::{Request, blocking, node, read, run};
use crate::Api;
use crate::tcp::Lines;

pub(crate) async fn serve(listener: TcpListener, shows: watch::Sender<Api>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tokio::spawn(client(stream, shows.subscribe()));
            }
            // Such as too many open files, which would otherwise spin.
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn client(stream: TcpStream, mut active: watch::Receiver<Api>) {
    let (read, mut write) = stream.into_split();
    let mut lines = Lines::new(read);
    let api = active.borrow_and_update().clone();
    tokio::select! {
        biased;
        _ = active.changed() => {}
        _ = session(&mut lines, &mut write, &api) => {}
    }
}

/// What a client has subscribed to, as it was last told.
#[derive(Debug, Clone, Default)]
struct Told {
    tally: Option<String>,
    acts: Option<Acts>,
}

async fn session(lines: &mut Lines, write: &mut OwnedWriteHalf, api: &Api) -> Option<()> {
    let mut events: broadcast::Receiver<Event> = api.events.subscribe();
    let mut told = Told::default();
    let mut first = true;
    loop {
        tokio::select! {
            line = lines.next() => {
                let line = line?;
                // A web page could otherwise send commands inside an HTTP request.
                if std::mem::take(&mut first) && line.contains(" HTTP/") {
                    return None;
                }
                if line.eq_ignore_ascii_case("QUIT") {
                    return None;
                }
                if line.is_empty() {
                    continue;
                }
                let controller = api.controller.clone();
                let mut state = std::mem::take(&mut told);
                let (reply, state) = blocking(move || {
                    let reply = answer(&controller, &line, &mut state);
                    (reply, state)
                })
                .await;
                told = state;
                write.write_all(reply?.as_bytes()).await.ok()?;
            }
            event = events.recv() => {
                if matches!(event, Err(broadcast::error::RecvError::Closed)) {
                    return None;
                }
                // One look at the show covers every event that is waiting.
                while !matches!(
                    events.try_recv(),
                    Err(broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed)
                ) {}
                if told.tally.is_none() && told.acts.is_none() {
                    continue;
                }
                let controller = api.controller.clone();
                let mut state = std::mem::take(&mut told);
                let (news, state) = blocking(move || {
                    let news = news(&controller, &mut state);
                    (news, state)
                })
                .await;
                told = state;
                write.write_all(news?.as_bytes()).await.ok()?;
            }
        }
    }
}

/// The reply to one line, or `None` once the engine has stopped.
fn answer(controller: &Controller, line: &str, told: &mut Told) -> Option<String> {
    let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    Some(match command.to_ascii_uppercase().as_str() {
        "PING" => "PING OK PONG\r\n".into(),
        "TALLY" => acts::tally(&controller.show().ok()?),
        "ACTS" => acts::answer(&controller.show().ok()?, rest),
        "FUNCTION" => {
            let (name, query) = rest.split_once(' ').unwrap_or((rest, ""));
            match run(controller, &Request::new(name, query)) {
                Ok(()) => format!("FUNCTION OK {name}\r\n"),
                Err(e) => format!("FUNCTION ER {}\r\n", one_line(&e)),
            }
        }
        "XML" => {
            let xml = read(controller).ok()?;
            // The length counts the line end.
            format!("XML {}\r\n{xml}\r\n", xml.len() + 2)
        }
        "XMLTEXT" => match node(controller).ok()?.find(rest) {
            Some(text) => format!("XMLTEXT OK {}\r\n", one_line(&text)),
            None => "XMLTEXT ER No Such Path\r\n".into(),
        },
        "SUBSCRIBE" => subscribe(controller, rest, told)?,
        "UNSUBSCRIBE" => {
            let topic = rest.to_ascii_uppercase();
            match topic.as_str() {
                "TALLY" => told.tally = None,
                "ACTS" => told.acts = None,
                _ => return Some("UNSUBSCRIBE ER Unknown Topic\r\n".into()),
            }
            format!("UNSUBSCRIBE OK {topic}\r\n")
        }
        command => format!("{command} ER Unknown Command\r\n"),
    })
}

fn subscribe(controller: &Controller, topic: &str, told: &mut Told) -> Option<String> {
    let show = controller.show().ok()?;
    Some(match topic.to_ascii_uppercase().as_str() {
        "TALLY" => {
            let tally = acts::tally(&show);
            told.tally = Some(tally.clone());
            format!("SUBSCRIBE OK TALLY\r\n{tally}")
        }
        "ACTS" => {
            told.acts = Some(acts::acts(&show));
            "SUBSCRIBE OK ACTS\r\n".into()
        }
        _ => "SUBSCRIBE ER Unknown Topic\r\n".into(),
    })
}

/// Lines for everything subscribed to that has changed.
fn news(controller: &Controller, told: &mut Told) -> Option<String> {
    let show = controller.show().ok()?;
    let mut news = String::new();
    if let Some(old) = &mut told.tally {
        let tally = acts::tally(&show);
        if *old != tally {
            news.push_str(&tally);
            *old = tally;
        }
    }
    if let Some(old) = &mut told.acts {
        let acts = acts::acts(&show);
        for (key, value) in &acts {
            if old.get(key) != Some(value) {
                news.push_str(&acts::line(key, value));
            }
        }
        *old = acts;
    }
    Some(news)
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}
