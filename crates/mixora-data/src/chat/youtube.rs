use std::time::Duration;

use serde_json::Value;

use super::{Change, Comment, Listener};

pub(super) const API: &str = "https://youtube.googleapis.com/youtube/v3";
/// A key may ask only so often in a day, so this is slower than `YouTube` allows.
const LEAST_WAIT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(15);

/// The video in a link to a live stream.
pub(super) fn video(from: &str) -> Option<String> {
    let link = from.split_once("://").map_or(from, |(_, rest)| rest);
    let (site, path) = link.split_once('/')?;
    let id = match site.to_lowercase().as_str() {
        "youtu.be" => path,
        "youtube.com" | "www.youtube.com" | "m.youtube.com" => {
            if let Some(id) = path.strip_prefix("live/") {
                id
            } else {
                let (_, query) = path.strip_prefix("watch")?.split_once('?')?;
                query.split('&').find_map(|part| part.strip_prefix("v="))?
            }
        }
        _ => return None,
    };
    let id = id.split(['?', '&', '#', '/']).next()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    (!id.is_empty() && id.chars().all(plain)).then(|| id.to_owned())
}

#[derive(Debug)]
pub(super) struct Stream {
    api: String,
    video: String,
    key: String,
    agent: ureq::Agent,
    page: Option<String>,
}

impl Stream {
    pub fn new(api: &str, video: String, key: String) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .user_agent("mixora")
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            api: api.to_owned(),
            video,
            key,
            agent,
            page: None,
        }
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let request = self.agent.get(format!("{}/{path}", self.api));
        let request = query
            .iter()
            .fold(request, |request, (name, value)| request.query(name, value))
            .header("x-goog-api-key", &self.key);
        let mut answer = request.call().map_err(|e| e.to_string())?;
        let ok = answer.status().is_success();
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "YouTube gave an answer that cannot be read".to_owned())?;
        if ok {
            return Ok(value);
        }
        let error = &value["error"];
        Err(match error["errors"][0]["reason"].as_str() {
            Some("liveChatEnded") => "the live chat has ended".into(),
            Some("quotaExceeded") => "the key has asked as often as it may today".into(),
            _ => error["message"]
                .as_str()
                .unwrap_or("YouTube refused")
                .into(),
        })
    }

    pub fn listen(&mut self, to: &Listener) -> String {
        match self.session(to) {
            Ok(()) => String::new(),
            Err(error) => error,
        }
    }

    fn session(&mut self, to: &Listener) -> Result<(), String> {
        let query = [("part", "liveStreamingDetails"), ("id", &self.video)];
        let videos = self.get("videos", &query)?;
        let chat = videos["items"][0]["liveStreamingDetails"]["activeLiveChatId"].as_str();
        let chat = chat.ok_or("this video has no live chat now")?.to_owned();
        while to.wanted() {
            let mut query = vec![
                ("liveChatId", chat.as_str()),
                ("part", "id,snippet,authorDetails"),
            ];
            if let Some(page) = &self.page {
                query.push(("pageToken", page));
            }
            let answer = self.get("liveChat/messages", &query);
            if answer.is_err() {
                self.page = None;
            }
            let answer = answer?;
            to.joined();
            for item in answer["items"].as_array().into_iter().flatten() {
                if let Some(change) = change(item) {
                    to.take(change);
                }
            }
            self.page = answer["nextPageToken"].as_str().map(str::to_owned);
            if answer["offlineAt"].is_string() {
                return Err("the live stream has ended".into());
            }
            let wait = answer["pollingIntervalMillis"].as_u64().unwrap_or(0);
            to.wait(Duration::from_millis(wait).max(LEAST_WAIT));
        }
        Ok(())
    }
}

fn change(item: &Value) -> Option<Change> {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let snippet = &item["snippet"];
    match snippet["type"].as_str()? {
        "tombstone" => text(&item["id"]).map(Change::Deleted),
        "userBannedEvent" => {
            let user = &snippet["userBannedDetails"]["bannedUserDetails"]["channelId"];
            text(user).map(|user| Change::Cleared(Some(user)))
        }
        // Super chats and new members have a text too; polls do not.
        _ => Some(Change::Said(Comment {
            id: text(&item["id"])?,
            author: text(&item["authorDetails"]["channelId"])?,
            name: text(&item["authorDetails"]["displayName"])?,
            text: text(&snippet["displayMessage"])?,
        })),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::chat::{Log, lock};

    #[test]
    fn a_live_stream_is_known_by_its_link() {
        for link in [
            "https://www.youtube.com/watch?v=aB-_1&t=3",
            "https://youtube.com/watch?t=3&v=aB-_1",
            "https://www.youtube.com/live/aB-_1?feature=share",
            "youtu.be/aB-_1",
        ] {
            assert_eq!(video(link).as_deref(), Some("aB-_1"), "{link}");
        }
        for other in [
            "https://www.youtube.com/feeds/videos.xml?channel_id=1",
            "https://www.youtube.com/watch?v=",
            "https://example.com/watch?v=a",
            "twitch.tv/a",
        ] {
            assert_eq!(video(other), None, "{other}");
        }
    }

    /// Answers each request with the next value, and returns what was asked.
    fn serve(answers: Vec<(u16, Value)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let requests = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, body) in answers {
                let (mut client, _) = server.accept().unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    client.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                asked.push(String::from_utf8(request).unwrap());
                let body = body.to_string();
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                     Connection: close\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                client.write_all((head + &body).as_bytes()).unwrap();
            }
            asked
        });
        (address, requests)
    }

    fn said(id: &str, author: &str) -> Value {
        json!({
            "id": id,
            "snippet": {"type": "textMessageEvent", "displayMessage": format!("I am {author}")},
            "authorDetails": {"channelId": author, "displayName": author.to_uppercase()},
        })
    }

    #[test]
    fn comments_are_read_and_removed_ones_go_empty() {
        let items = json!([
            said("1", "ann"),
            said("2", "bob"),
            said("3", "cy"),
            {"id": "1", "snippet": {"type": "tombstone"}},
            {"id": "9", "snippet": {"type": "userBannedEvent", "userBannedDetails":
                {"bannedUserDetails": {"channelId": "bob"}}}},
            {"id": "8", "snippet": {"type": "pollEvent"}},
        ]);
        let chat = json!({"items": [{"liveStreamingDetails": {"activeLiveChatId": "room"}}]});
        let (api, requests) = serve(vec![
            (200, chat),
            (
                200,
                json!({"items": items, "nextPageToken": "p", "offlineAt": "2026-01-01"}),
            ),
        ]);
        let mut stream = Stream::new(&api, "vid".into(), "secret".into());
        let log = Arc::new(Mutex::new(Log::default()));
        let ended = stream.listen(&Listener(Arc::downgrade(&log)));
        assert_eq!(ended, "the live stream has ended");
        let rows = lock(&log).table().rows;
        assert_eq!(
            rows[1..],
            [["", "", "1"], ["", "", "2"], ["CY", "I am cy", "3"]]
        );
        let asked = requests.join().unwrap();
        assert!(asked[0].starts_with("GET /videos?part=liveStreamingDetails&id=vid "));
        assert!(asked[1].contains("liveChatId=room"), "{}", asked[1]);
        for request in asked {
            let (line, headers) = request.split_once("\r\n").unwrap();
            assert!(!line.contains("secret"));
            assert!(headers.to_lowercase().contains("x-goog-api-key: secret"));
        }
    }

    #[test]
    fn a_refusal_says_why() {
        let refused =
            |reason: &str| json!({"error": {"message": "No.", "errors": [{"reason": reason}]}});
        for (status, answer, wanted) in [
            (200, json!({"items": []}), "no live chat"),
            (403, refused("quotaExceeded"), "as often as it may"),
            (400, refused("other"), "No."),
        ] {
            let (api, requests) = serve(vec![(status, answer)]);
            let mut stream = Stream::new(&api, "vid".into(), "secret".into());
            let log = Arc::new(Mutex::new(Log::default()));
            let error = stream.listen(&Listener(Arc::downgrade(&log)));
            assert!(error.contains(wanted), "{error}");
            requests.join().unwrap();
        }
    }
}
