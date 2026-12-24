use std::sync::Arc;
use std::time::Duration;

use mixora_core::Event;
use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};

use crate::{Access, Api, Call, Message, Operator};

const MAX_LINE: usize = 1024 * 1024;
const LOGIN_TIME: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
enum Login {
    Login {
        #[serde(default)]
        user: String,
        password: String,
    },
}

/// Serves the WebSocket's messages over plain TCP, one JSON object per line.
pub(crate) async fn serve(listener: TcpListener, shows: watch::Sender<Api>, access: Arc<Access>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tokio::spawn(client(stream, shows.subscribe(), access.clone()));
            }
            // Such as too many open files, which would otherwise spin.
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn client(stream: TcpStream, mut active: watch::Receiver<Api>, access: Arc<Access>) {
    let (read, mut write) = stream.into_split();
    let mut lines = Lines::new(read);
    let operator = if access.is_open() {
        access.enter("", "")
    } else {
        let line = tokio::time::timeout(LOGIN_TIME, lines.next()).await;
        let given = line
            .ok()
            .flatten()
            .and_then(|l| serde_json::from_str(&l).ok());
        given.and_then(|Login::Login { user, password }| access.enter(&user, &password))
    };
    let Some(operator) = operator else {
        let _ = send(&mut write, &refusal("password required")).await;
        return;
    };
    let api = active.borrow_and_update().as_seen_by(&operator);
    tokio::select! {
        biased;
        _ = active.changed() => {}
        _ = session(&mut lines, &mut write, &api, operator) => {}
    }
}

async fn session(
    lines: &mut Lines,
    write: &mut OwnedWriteHalf,
    api: &Api,
    operator: Operator,
) -> Option<()> {
    let mut events: broadcast::Receiver<Event> = api.events.subscribe();
    send_state(write, api).await?;
    let mut seat = api.join(operator);
    send(write, &seat.list()).await?;
    loop {
        tokio::select! {
            line = lines.next() => {
                let line = line?;
                // Closing on anything else stops web pages from sending commands inside HTTP.
                if !line.starts_with('{') {
                    return send(write, &refusal("expected one JSON object per line")).await;
                }
                send(write, &crate::handle(api, &line).await).await?;
            }
            news = seat.news() => send(write, &news).await?,
            event = events.recv() => match event {
                Ok(event) => send(write, &Message::Event(event)).await?,
                Err(broadcast::error::RecvError::Lagged(_)) => send_state(write, api).await?,
                Err(broadcast::error::RecvError::Closed) => return None,
            },
        }
    }
}

pub(crate) struct Lines {
    reader: BufReader<OwnedReadHalf>,
    // Keeps a half-received line when `next` is cancelled.
    buffer: Vec<u8>,
}

impl Lines {
    pub(crate) fn new(read: OwnedReadHalf) -> Self {
        Self {
            reader: BufReader::new(read),
            buffer: Vec::new(),
        }
    }

    /// The next line, or `None` once the connection ends or a line is too long.
    pub(crate) async fn next(&mut self) -> Option<String> {
        let room = MAX_LINE.saturating_sub(self.buffer.len());
        (&mut self.reader)
            .take(room as u64)
            .read_until(b'\n', &mut self.buffer)
            .await
            .ok()?;
        if self.buffer.pop()? != b'\n' {
            return None;
        }
        let line = String::from_utf8(std::mem::take(&mut self.buffer)).ok()?;
        Some(line.trim().to_owned())
    }
}

fn refusal(message: &str) -> Message {
    Message::Error {
        id: Value::Null,
        message: message.into(),
    }
}

async fn send_state(write: &mut OwnedWriteHalf, api: &Api) -> Option<()> {
    let state = crate::run(api, Value::Null, Call::GetState).await.ok()?;
    send(write, &state).await
}

async fn send(write: &mut OwnedWriteHalf, message: &Message) -> Option<()> {
    let line = message.to_json() + "\n";
    write.write_all(line.as_bytes()).await.ok()
}
