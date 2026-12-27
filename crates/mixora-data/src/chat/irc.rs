use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use super::{Change, Comment, Listener};

const TWITCH: &str = "irc.chat.twitch.tv";
const CONNECT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(500);
const ENTER: Duration = Duration::from_secs(20);
/// The server is asked for a sign of life after this long.
const QUIET: Duration = Duration::from_secs(60);
const LOST: Duration = Duration::from_secs(90);
const MAX_LINE: usize = 16 * 1024;

trait Wire: Read + Write {}
impl<T: Read + Write> Wire for T {}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Room {
    host: String,
    port: u16,
    tls: bool,
    login: Option<(String, String)>,
    channel: String,
}

impl Room {
    /// `twitch.tv/name` or `ircs://[user:password@]host[:port]/channel`.
    pub fn parse(from: &str) -> Option<Self> {
        if from.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return None;
        }
        let (scheme, rest) = from.split_once("://").unwrap_or(("", from));
        let (tls, usual) = match scheme.to_lowercase().as_str() {
            "ircs" => (true, 6697),
            "irc" => (false, 6667),
            "" | "http" | "https" => return Self::twitch(rest),
            _ => return None,
        };
        let (server, channel) = rest.split_once('/')?;
        let (login, server) = match server.rsplit_once('@') {
            Some((login, server)) => (Some(login.split_once(':')?), server),
            None => (None, server),
        };
        let (host, port) = match server.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (server, usual),
        };
        let channel = channel.trim_start_matches('#').to_lowercase();
        if host.is_empty() || channel.is_empty() || channel.contains([',', ':']) {
            return None;
        }
        Some(Self {
            host: host.to_lowercase(),
            port,
            tls,
            login: login.map(|(name, password)| (name.into(), password.into())),
            channel,
        })
    }

    fn twitch(page: &str) -> Option<Self> {
        let (site, path) = page.split_once('/')?;
        let site = site.to_lowercase();
        if !["twitch.tv", "www.twitch.tv", "m.twitch.tv"].contains(&site.as_str()) {
            return None;
        }
        let path = path.strip_prefix("popout/").unwrap_or(path);
        let name = path.split(['/', '?', '#']).next()?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if name.is_empty() || !name.chars().all(plain) {
            return None;
        }
        Some(Self {
            host: TWITCH.into(),
            port: 6697,
            tls: true,
            login: None,
            channel: name.to_lowercase(),
        })
    }

    pub fn listen(&self, to: &Listener) -> String {
        match self.session(to) {
            Ok(()) => "the server closed the chat".into(),
            Err(error) => error.to_string(),
        }
    }

    fn connect(&self) -> std::io::Result<Box<dyn Wire>> {
        let mut last = std::io::Error::other("there is no such server");
        for address in (self.host.as_str(), self.port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, CONNECT) {
                Ok(socket) => {
                    socket.set_read_timeout(Some(POLL))?;
                    socket.set_write_timeout(Some(CONNECT))?;
                    return if self.tls {
                        self.secure(socket)
                    } else {
                        Ok(Box::new(socket))
                    };
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn secure(&self, mut socket: TcpStream) -> std::io::Result<Box<dyn Wire>> {
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(std::io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = ServerName::try_from(self.host.clone()).map_err(std::io::Error::other)?;
        let mut tls =
            ClientConnection::new(Arc::new(config), name).map_err(std::io::Error::other)?;
        let started = Instant::now();
        while tls.is_handshaking() {
            match tls.complete_io(&mut socket) {
                Err(e) if is_pause(&e) && started.elapsed() < CONNECT => {}
                result => {
                    result?;
                }
            }
        }
        Ok(Box::new(StreamOwned::new(tls, socket)))
    }

    fn session(&self, to: &Listener) -> std::io::Result<()> {
        let mut wire = BufReader::new(self.connect()?);
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        // Goes on from the time, so that no number comes back after a new connection.
        let mut count = now.map_or(0, |time| time.as_secs() * 1_000_000);
        let digits = count / 1_000_000 % 100_000;
        let mut hello = String::new();
        if self.host.ends_with("twitch.tv") {
            hello += "CAP REQ :twitch.tv/tags twitch.tv/commands\r\n";
        }
        let nick = if let Some((name, password)) = &self.login {
            hello.extend(["PASS ", password, "\r\n"]);
            name.clone()
        } else {
            // The name with which Twitch lets anyone read.
            format!("justinfan{digits:05}")
        };
        send(
            &mut wire,
            &format!("{hello}NICK {nick}\r\nUSER {nick} 0 * :{nick}\r\n"),
        )?;

        let started = Instant::now();
        let (mut heard, mut asked, mut inside) = (started, false, false);
        let mut line = Vec::new();
        while to.wanted() {
            let room = (MAX_LINE - line.len()) as u64;
            match wire.by_ref().take(room).read_until(b'\n', &mut line) {
                Ok(0) => return Ok(()),
                Ok(_) if !line.ends_with(b"\n") => {
                    if line.len() >= MAX_LINE {
                        return Err(std::io::Error::other("this is not a chat server"));
                    }
                    continue;
                }
                Ok(_) => {}
                Err(e) if is_pause(&e) => {
                    if !inside && started.elapsed() > ENTER {
                        return Err(std::io::Error::other("there is no such channel"));
                    }
                    if heard.elapsed() > LOST {
                        return Err(std::io::Error::other("the server does not answer"));
                    }
                    if heard.elapsed() > QUIET && !asked {
                        asked = true;
                        send(&mut wire, "PING :mixora\r\n")?;
                    }
                    continue;
                }
                Err(e) => return Err(e),
            }
            (heard, asked) = (Instant::now(), false);
            let text = String::from_utf8_lossy(&line).into_owned();
            line.clear();
            let Some(message) = Message::parse(text.trim_end_matches(['\r', '\n'])) else {
                continue;
            };
            match message.command {
                "PING" => send(&mut wire, &format!("PONG :{}\r\n", message.last()))?,
                "001" => send(&mut wire, &format!("JOIN #{}\r\n", self.channel))?,
                "366" => {
                    inside = true;
                    to.joined();
                }
                "RECONNECT" => return Ok(()),
                // Before the channel is entered, these say why it cannot be.
                "NOTICE" if !inside && message.params.first() == Some(&"*") => {
                    let hopeless = ["auth", "Login"].iter().any(|w| message.last().contains(w));
                    if hopeless {
                        return Err(std::io::Error::other(message.last().to_owned()));
                    }
                }
                "ERROR" | "433" | "464" | "403" | "471" | "473" | "474" | "475" => {
                    return Err(std::io::Error::other(message.last().to_owned()));
                }
                _ => {
                    count += 1;
                    if let Some(change) = message.change(count) {
                        to.take(change);
                    }
                }
            }
        }
        Ok(())
    }
}

fn is_pause(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

fn send(wire: &mut BufReader<Box<dyn Wire>>, text: &str) -> std::io::Result<()> {
    wire.get_mut().write_all(text.as_bytes())?;
    wire.get_mut().flush()
}

#[derive(Debug)]
struct Message<'a> {
    tags: &'a str,
    nick: &'a str,
    command: &'a str,
    params: Vec<&'a str>,
}

impl<'a> Message<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (tags, line) = match line.strip_prefix('@') {
            Some(line) => line.split_once(' ')?,
            None => ("", line),
        };
        let (from, line) = match line.trim_start().strip_prefix(':') {
            Some(line) => line.split_once(' ')?,
            None => ("", line),
        };
        let (line, last) = match line.split_once(" :") {
            Some((line, last)) => (line, Some(last)),
            None => (line, None),
        };
        let mut words = line.split_whitespace();
        Some(Self {
            tags,
            nick: from.split('!').next()?,
            command: words.next()?,
            params: words.chain(last).collect(),
        })
    }

    fn last(&self) -> &'a str {
        self.params.last().copied().unwrap_or_default()
    }

    fn tag(&self, name: &str) -> Option<String> {
        let mut tags = self.tags.split(';').filter_map(|tag| tag.split_once('='));
        let (_, value) = tags.find(|(tag, value)| *tag == name && !value.is_empty())?;
        let mut plain = String::new();
        let mut letters = value.chars();
        while let Some(letter) = letters.next() {
            if letter != '\\' {
                plain.push(letter);
                continue;
            }
            plain.push(match letters.next() {
                Some(':') => ';',
                Some('s' | 'r' | 'n') => ' ',
                Some(other) => other,
                None => break,
            });
        }
        Some(plain)
    }

    /// `count` names a comment whose server does not.
    fn change(&self, count: u64) -> Option<Change> {
        let nick = self.nick.to_lowercase();
        match self.command {
            "PRIVMSG" if self.params.len() == 2 => {
                let text = self.last();
                // Written with /me.
                let action = text.strip_prefix("\u{1}ACTION ");
                if action.is_none() && text.starts_with('\u{1}') {
                    return None;
                }
                Some(Change::Said(Comment {
                    id: self.tag("id").unwrap_or_else(|| count.to_string()),
                    name: self.tag("display-name").unwrap_or(self.nick.to_owned()),
                    author: nick,
                    text: action.unwrap_or(text).replace('\u{1}', ""),
                }))
            }
            "CLEARMSG" => self.tag("target-msg-id").map(Change::Deleted),
            "CLEARCHAT" => {
                let user = self.params.get(1).map(|user| user.to_lowercase());
                Some(Change::Cleared(user))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::Mutex;

    use mixora_core::{DataSource, Table};

    use super::*;
    use crate::DataError;
    use crate::chat::{Chat, Log};

    #[test]
    fn a_room_is_read_from_its_address() {
        let twitch = Room::parse("https://www.twitch.tv/Some_Name?x=1").unwrap();
        assert_eq!((twitch.host.as_str(), twitch.port), (TWITCH, 6697));
        assert_eq!((twitch.channel.as_str(), twitch.tls), ("some_name", true));
        for same in [
            "twitch.tv/some_name",
            "https://www.twitch.tv/popout/some_name/chat",
        ] {
            assert_eq!(Room::parse(same).as_ref(), Some(&twitch));
        }
        let own = Room::parse("irc://me:oauth:x@Chat.example:7000/#News").unwrap();
        let login = Some(("me".into(), "oauth:x".into()));
        assert_eq!((own.login, own.port, own.tls), (login, 7000, false));
        assert_eq!(
            (own.host.as_str(), own.channel.as_str()),
            ("chat.example", "news")
        );
        for wrong in [
            "https://example.com/name",
            "twitch.tv/",
            "irc://host",
            "irc://host/",
            "irc://host/a,b",
            "irc://host/a\r\nQUIT",
            "ftp://host/a",
        ] {
            assert_eq!(Room::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn messages_are_read_as_twitch_documents_them() {
        let change = |line| Message::parse(line).and_then(|m| m.change(7));
        let line = "@badges=;display-name=Ann\\sB;id=c1;user-id=5 :ann!ann@ann.tmi.twitch.tv \
                    PRIVMSG #dallas :Hello :) all";
        let Some(Change::Said(comment)) = change(line) else {
            panic!("no comment");
        };
        assert_eq!(
            (comment.id.as_str(), comment.author.as_str()),
            ("c1", "ann")
        );
        assert_eq!(
            (comment.name.as_str(), comment.text.as_str()),
            ("Ann B", "Hello :) all")
        );
        let Some(Change::Said(plain)) = change(":bob!b@host PRIVMSG #a :\u{1}ACTION waves\u{1}")
        else {
            panic!("no comment");
        };
        assert_eq!((plain.id.as_str(), plain.name.as_str()), ("7", "bob"));
        assert_eq!(plain.text, "waves");
        let deleted = "@login=foo;room-id=;target-msg-id=94e6;tmi-sent-ts=1 \
                       :tmi.twitch.tv CLEARMSG #bar :what a great day";
        assert!(matches!(change(deleted), Some(Change::Deleted(id)) if id == "94e6"));
        let one = change(":tmi.twitch.tv CLEARCHAT #dallas :ronni");
        assert!(matches!(one, Some(Change::Cleared(Some(user))) if user == "ronni"));
        let all = change(":tmi.twitch.tv CLEARCHAT #dallas");
        assert!(matches!(all, Some(Change::Cleared(None))));
        for other in ["", "@a", ":x", ":a PRIVMSG #b", ":a!b@c JOIN #b"] {
            assert!(change(other).is_none(), "{other}");
        }
    }

    fn next(chat: &Chat) -> Result<Table, DataError> {
        for _ in 0..400 {
            if let Some(read) = chat.read() {
                return read;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("nothing happened");
    }

    fn until(chat: &Chat, rows: usize) -> Table {
        loop {
            let table = next(chat).unwrap();
            if table.rows.len() == rows {
                return table;
            }
        }
    }

    #[test]
    fn a_chat_is_followed_and_the_server_is_answered() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let from = format!("irc://me:word@{}/News", server.local_addr().unwrap());
        let source = DataSource {
            from,
            ..DataSource::default()
        };
        let chat = Chat::open(&source).unwrap();
        let (client, _) = server.accept().unwrap();
        let mut client = BufReader::new(client);
        let expect = |client: &mut BufReader<TcpStream>, start: &str| {
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            assert!(line.starts_with(start), "{line}");
        };
        expect(&mut client, "PASS word");
        expect(&mut client, "NICK me");
        expect(&mut client, "USER me");
        client.get_mut().write_all(b"PING :early\r\n").unwrap();
        expect(&mut client, "PONG :early");
        client
            .get_mut()
            .write_all(b":s 001 me :Welcome\r\n")
            .unwrap();
        expect(&mut client, "JOIN #news");
        let welcome = b":s 366 me #news :End of /NAMES list\r\n:ann!a@b PRIVMSG #news :Hel";
        client.get_mut().write_all(welcome).unwrap();
        assert_eq!(until(&chat, 1).columns, ["Name", "Text", "Id"]);
        // A line may arrive in pieces.
        std::thread::sleep(Duration::from_millis(700));
        client.get_mut().write_all(b"lo\r\n").unwrap();
        assert_eq!(until(&chat, 2).rows[1][..2], ["ann", "Hello"]);
        // The rows are still there when the connection is lost.
        drop(client);
        assert!(matches!(next(&chat), Err(DataError::Read(_))));
        assert_eq!(super::super::lock(&chat.0).comments.len(), 1);
    }

    #[test]
    fn a_refused_login_is_told_without_the_password() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let from = format!("irc://me:secret@{}/news", server.local_addr().unwrap());
        let room = Room::parse(&from).unwrap();
        let log = Arc::new(Mutex::new(Log::default()));
        let listener = Listener(Arc::downgrade(&log));
        let answers = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let refused = b":tmi.twitch.tv NOTICE * :Login authentication failed\r\n";
            client.write_all(refused).unwrap();
            client
        });
        assert_eq!(room.listen(&listener), "Login authentication failed");
        drop(answers.join());
    }

    /// `MIXORA_TEST_CHAT=twitch.tv/name cargo test -p mixora-data -- --ignored`
    #[test]
    #[ignore = "needs the Internet"]
    fn a_real_chat_is_entered() {
        let from = std::env::var("MIXORA_TEST_CHAT").unwrap();
        let source = DataSource {
            from,
            ..DataSource::default()
        };
        let chat = Chat::open(&source).unwrap();
        let mut rows = next(&chat).unwrap().rows.len();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if let Some(read) = chat.read() {
                rows = read.unwrap().rows.len();
            }
            std::thread::sleep(POLL);
        }
        println!("{} comments", rows - 1);
    }
}
