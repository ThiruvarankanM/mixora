use std::collections::{BTreeSet, HashMap};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::serve::IncomingStream;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Datelike;
use mixora_core::{Action, GuestMessage, Input, InputSource, Sender, Show, Tally};
use mixora_engine::{ControlError, Controller};
use mixora_media::{GuestHub, JoinError};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::server::TlsStream;

use crate::web::page;

const HANDSHAKE: Duration = Duration::from_secs(10);
const HANDSHAKES: usize = 64;
const RENEWAL: Duration = Duration::from_hours(365 * 24);
const MADE_HERE: &str = "Made by Mixora\n";
const LARGEST_OFFER: usize = 64 * 1024;
/// The shortest time between two messages of a guest.
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct GuestOptions {
    /// Carries the page over TCP and the guests' media over UDP.
    pub address: SocketAddrV4,
    /// The name or address guests reach this computer at, if not its own on the local network.
    pub host: Option<String>,
    /// Keeps the certificate, so browsers that accepted it once know it again.
    pub folder: PathBuf,
}

/// Lets people join the show from a browser. It serves nothing else.
#[derive(Debug)]
pub struct GuestServer {
    address: SocketAddrV4,
    host: Option<String>,
    shows: watch::Sender<Controller>,
    runtime: Option<Runtime>,
}

impl GuestServer {
    pub fn start(options: GuestOptions, controller: Controller) -> io::Result<Self> {
        let GuestOptions {
            address,
            host,
            folder,
        } = options;
        let listener = std::net::TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let address = SocketAddrV4::new(*address.ip(), listener.local_addr()?.port());
        let hub = GuestHub::start(UdpSocket::bind(address)?).map_err(io::Error::other)?;
        let acceptor = TlsAcceptor::from(Arc::new(certificate(&folder, host.as_deref())?));

        let (shows, show) = watch::channel(controller);
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mixora-guest-page")
            .enable_all()
            .build()?;
        let guard = runtime.enter();
        let (ready, streams) = mpsc::channel(HANDSHAKES);
        runtime.spawn(accept(TcpListener::from_std(listener)?, acceptor, ready));
        let app = routes(Lobby {
            hub: Arc::new(hub),
            show,
            host: host.clone(),
            port: address.port(),
            wrote: Arc::default(),
        });
        let listener = Secure {
            streams,
            local: Local((*address.ip()).into()),
        };
        runtime.spawn(async move {
            let app = app.into_make_service_with_connect_info::<Local>();
            let _ = axum::serve(listener, app).await;
        });
        drop(guard);
        Ok(Self {
            address,
            host,
            shows,
            runtime: Some(runtime),
        })
    }

    pub fn address(&self) -> SocketAddrV4 {
        self.address
    }

    /// The address to send to the guest with `key`.
    pub fn link(&self, key: &str) -> String {
        let ip = *self.address.ip();
        let host = self.host.clone().unwrap_or_else(|| {
            let ip = if ip.is_unspecified() {
                own_address()
            } else {
                ip
            };
            ip.to_string()
        });
        format!("https://{host}:{}/join/{key}", self.address.port())
    }

    pub fn switch_show(&self, controller: Controller) {
        self.shows.send_replace(controller);
    }
}

impl Drop for GuestServer {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// Where this computer keeps the settings of the person using it.
pub fn settings_folder() -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let folder = if cfg!(windows) {
        PathBuf::from(folder("APPDATA")?)
    } else if cfg!(target_os = "macos") {
        Path::new(&folder("HOME")?).join("Library/Application Support")
    } else if let Some(folder) = folder("XDG_CONFIG_HOME") {
        folder.into()
    } else {
        Path::new(&folder("HOME")?).join(".config")
    };
    Some(folder.join("Mixora"))
}

/// Where plugins are kept, unless told otherwise.
pub fn plugins_folder() -> PathBuf {
    settings_folder().unwrap_or_default().join("plugins")
}

/// This computer's address on the local network. Connecting a UDP socket sends nothing.
fn own_address() -> Ipv4Addr {
    let address = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|socket| {
        socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
        socket.local_addr()
    });
    match address.map(|address| address.ip()) {
        Ok(IpAddr::V4(ip)) => ip,
        _ => Ipv4Addr::LOCALHOST,
    }
}

/// Loads the certificate in `folder`, or makes one there.
fn certificate(folder: &Path, host: Option<&str>) -> io::Result<ServerConfig> {
    let (chain, key) = (folder.join("guests.crt"), folder.join("guests.key"));
    let missing = !chain.exists() && !key.exists();
    if missing || is_worn(&chain) {
        let own = own_address().to_string();
        let names = BTreeSet::from(["localhost", "127.0.0.1", &own, host.unwrap_or("localhost")]);
        let names: Vec<_> = names.into_iter().map(str::to_owned).collect();
        let secret = rcgen::KeyPair::generate().map_err(io::Error::other)?;
        let mut wanted = rcgen::CertificateParams::new(names).map_err(io::Error::other)?;
        let mut name = rcgen::DistinguishedName::new();
        name.push(rcgen::DnType::CommonName, "Mixora");
        wanted.distinguished_name = name;
        wanted.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        // Apple devices refuse certificates that last longer than 825 days.
        let today = chrono::Utc::now().date_naive();
        let month = u8::try_from(today.month()).unwrap_or(1);
        wanted.not_before = rcgen::date_time_ymd(today.year(), month, 1);
        wanted.not_after = rcgen::date_time_ymd(today.year() + 2, month, 1);
        let made = wanted.self_signed(&secret).map_err(io::Error::other)?;
        std::fs::create_dir_all(folder)?;
        write_secret(&key, &secret.serialize_pem())?;
        std::fs::write(&chain, format!("{MADE_HERE}{}", made.pem()))?;
    }
    let invalid = |path: &Path, e: &dyn std::fmt::Display| {
        let message = format!("{}: {e}", path.display());
        io::Error::new(io::ErrorKind::InvalidData, message)
    };
    let certificates = CertificateDer::pem_file_iter(&chain)
        .and_then(Iterator::collect)
        .map_err(|e| invalid(&chain, &e))?;
    let secret = PrivateKeyDer::from_pem_file(&key).map_err(|e| invalid(&key, &e))?;
    let provider = Arc::new(aws_lc_rs::default_provider());
    ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(certificates, secret)
        .map_err(|e| invalid(&chain, &e))
}

/// Whether Mixora made this certificate over a year ago. One the user put there is left alone.
fn is_worn(chain: &Path) -> bool {
    let made_here = std::fs::read_to_string(chain).is_ok_and(|text| text.starts_with(MADE_HERE));
    let age = std::fs::metadata(chain)
        .and_then(|file| file.modified())
        .map(|made| made.elapsed().unwrap_or_default());
    made_here && age.is_ok_and(|age| age > RENEWAL)
}

fn write_secret(path: &Path, text: &str) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(path)?, text.as_bytes())
}

/// A new secret for a guest's link.
pub fn new_guest_key() -> io::Result<String> {
    let mut bytes = [0; 18];
    let random = aws_lc_rs::default_provider().secure_random;
    random
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("no random numbers"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

type Ready = (TlsStream<TcpStream>, Local);

/// The address a guest reached this computer at.
#[derive(Debug, Clone, Copy)]
struct Local(IpAddr);

/// Connections whose handshake is done, so a slow one holds up no one else.
struct Secure {
    streams: mpsc::Receiver<Ready>,
    local: Local,
}

impl axum::serve::Listener for Secure {
    type Io = TlsStream<TcpStream>;
    type Addr = Local;

    async fn accept(&mut self) -> Ready {
        match self.streams.recv().await {
            Some(ready) => ready,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Local> {
        Ok(self.local)
    }
}

impl Connected<IncomingStream<'_, Secure>> for Local {
    fn connect_info(stream: IncomingStream<'_, Secure>) -> Self {
        *stream.remote_addr()
    }
}

async fn accept(listener: TcpListener, acceptor: TlsAcceptor, ready: mpsc::Sender<Ready>) {
    let slots = Arc::new(Semaphore::new(HANDSHAKES));
    while let Ok(slot) = slots.clone().acquire_owned().await {
        let Ok((stream, _)) = listener.accept().await else {
            // Out of file handles, most likely.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let Ok(local) = stream.local_addr() else {
            continue;
        };
        let (acceptor, ready) = (acceptor.clone(), ready.clone());
        tokio::spawn(async move {
            let _slot = slot;
            if let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE, acceptor.accept(stream)).await {
                let _ = ready.send((stream, Local(local.ip()))).await;
            }
        });
    }
}

#[derive(Clone)]
struct Lobby {
    hub: Arc<GuestHub>,
    show: watch::Receiver<Controller>,
    host: Option<String>,
    port: u16,
    /// When each guest last wrote.
    wrote: Arc<Mutex<HashMap<String, Instant>>>,
}

impl Lobby {
    /// The show and the input of the guest with `key`.
    fn find(&self, key: &str) -> Result<(Controller, Show, Input), StatusCode> {
        let controller = self.show.borrow().clone();
        // Spares the engine from questions about links that do not exist.
        if !controller.guests().knows(key) {
            return Err(StatusCode::NOT_FOUND);
        }
        let show = controller
            .show()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let theirs = |input: &&Input| matches!(&input.source, InputSource::Guest { key: own, .. } if own == key);
        let input = show.inputs().iter().find(theirs).cloned();
        let input = input.ok_or(StatusCode::NOT_FOUND)?;
        Ok((controller, show, input))
    }

    /// Whether this guest may write now.
    fn may_write(&self, key: &str) -> bool {
        let mut wrote = self.wrote.lock().unwrap_or_else(PoisonError::into_inner);
        wrote.retain(|_, at| at.elapsed() < PAUSE);
        if wrote.contains_key(key) {
            return false;
        }
        wrote.insert(key.to_owned(), Instant::now());
        true
    }

    /// Where a guest who came to `local` can send media.
    fn hosts(&self, local: IpAddr) -> Vec<IpAddr> {
        let mut hosts = vec![local];
        // Browsers may refuse to send media to the loopback address.
        if local.is_loopback() {
            hosts.push(own_address().into());
        }
        if let Some(host) = &self.host
            && let Ok(found) = (host.as_str(), self.port).to_socket_addrs()
        {
            hosts.extend(found.map(|address| address.ip()).filter(IpAddr::is_ipv4));
        }
        let mut seen = BTreeSet::new();
        hosts.retain(|&host| seen.insert(host));
        hosts
    }
}

fn routes(lobby: Lobby) -> Router {
    Router::new()
        .route(
            "/join/{key}",
            get(|| async { page("text/html; charset=utf-8", include_str!("../web/join.html")) }),
        )
        .route(
            "/join.js",
            get(|| async {
                page(
                    "text/javascript; charset=utf-8",
                    include_str!("../web/join.js"),
                )
            }),
        )
        .route(
            "/join.css",
            get(|| async { page("text/css; charset=utf-8", include_str!("../web/join.css")) }),
        )
        .route("/room/{key}", get(room).post(write))
        .route("/whip/{key}", post(join))
        .route("/whip/{key}/{id}", delete(leave))
        .layer(DefaultBodyLimit::max(LARGEST_OFFER))
        .with_state(lobby)
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Place {
    Waiting,
    InShow,
    OnAir,
}

/// All that a guest learns about the show from the page.
#[derive(Serialize)]
struct Room {
    place: Place,
    messages: Vec<GuestMessage>,
}

async fn room(State(lobby): State<Lobby>, UrlPath(key): UrlPath<String>) -> Response {
    let found = tokio::task::spawn_blocking(move || {
        let (_, show, input) = lobby.find(&key)?;
        let place = match input.source {
            _ if show.tallies().of(input.id) == Some(Tally::Program) => Place::OnAir,
            InputSource::Guest { waiting: true, .. } => Place::Waiting,
            _ => Place::InShow,
        };
        let messages = show.guest_messages(input.id).to_vec();
        Ok::<_, StatusCode>(Room { place, messages })
    });
    let room = match found.await {
        Ok(Ok(room)) => room,
        Ok(Err(status)) => return status.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let headers = [
        (header::CONTENT_TYPE, "application/json"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    let text = serde_json::to_string(&room).expect("a room always serializes");
    (headers, text).into_response()
}

#[derive(Deserialize)]
struct Written {
    text: String,
}

async fn write(
    State(lobby): State<Lobby>,
    UrlPath(key): UrlPath<String>,
    headers: HeaderMap,
    body: String,
) -> StatusCode {
    // Other sites cannot send this type without asking first.
    let json = |kind: &HeaderValue| kind.as_bytes() == b"application/json";
    if !headers.get(header::CONTENT_TYPE).is_some_and(json) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE;
    }
    let Ok(Written { text }) = serde_json::from_str(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    let sent = tokio::task::spawn_blocking(move || {
        let (controller, _, input) = lobby.find(&key)?;
        if !lobby.may_write(&key) {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let message = Action::SendGuestMessage {
            input: input.id,
            from: Sender::Guest,
            text,
        };
        controller.apply(message).map_err(|e| match e {
            ControlError::Action(_) => StatusCode::BAD_REQUEST,
            ControlError::NotAllowed(_) => StatusCode::FORBIDDEN,
            ControlError::Stopped => StatusCode::SERVICE_UNAVAILABLE,
        })
    });
    match sent.await {
        Ok(Ok(_)) => StatusCode::NO_CONTENT,
        Ok(Err(status)) => status,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// Follows WHIP (RFC 9725), so other WebRTC senders can join too.
async fn join(
    State(lobby): State<Lobby>,
    ConnectInfo(Local(local)): ConnectInfo<Local>,
    UrlPath(key): UrlPath<String>,
    headers: HeaderMap,
    offer: String,
) -> Response {
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    // Other sites cannot send this type without asking first.
    if header(header::CONTENT_TYPE.as_str()) != Some("application/sdp") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let again = header("mixora-again").and_then(|id| id.parse().ok());
    let answer = tokio::task::spawn_blocking(move || {
        let guests = lobby.show.borrow().guests().clone();
        let hosts = lobby.hosts(local);
        let answer = lobby.hub.join(&guests, &key, &offer, again, &hosts);
        answer.map(|(answer, id)| (answer, format!("/whip/{key}/{id}")))
    });
    match answer.await {
        Ok(Ok((answer, place))) => (
            StatusCode::CREATED,
            [
                (header::CONTENT_TYPE, "application/sdp".to_owned()),
                (header::LOCATION, place),
            ],
            answer,
        )
            .into_response(),
        Ok(Err(e)) => {
            let status = match e {
                JoinError::NoGuest => StatusCode::NOT_FOUND,
                JoinError::Taken => StatusCode::CONFLICT,
                JoinError::Offer(_) => StatusCode::BAD_REQUEST,
            };
            (status, e.to_string()).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn leave(State(lobby): State<Lobby>, UrlPath((key, id)): UrlPath<(String, u64)>) {
    lobby.hub.leave(&key, id);
}
