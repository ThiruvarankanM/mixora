use std::fmt::Write;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use crate::{DataError, Stamp};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn is_web(from: &str) -> bool {
    let start = from.get(..8).unwrap_or(from).to_lowercase();
    start.starts_with("http://") || start.starts_with("https://")
}

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let about = path.metadata().ok()?;
    Some((about.modified().ok()?, about.len()))
}

pub(crate) fn load(path: &Path) -> Result<Vec<u8>, DataError> {
    let fail = |error: std::io::Error| DataError::Read(error.to_string());
    let file = File::open(path).map_err(fail)?;
    if !file.metadata().map_err(fail)?.is_file() {
        return Err(DataError::Read("it is not a file".into()));
    }
    let mut bytes = Vec::new();
    let read = file.take(MAX_BYTES + 1).read_to_end(&mut bytes);
    read.map_err(fail)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(DataError::TooLarge);
    }
    Ok(bytes)
}

pub(crate) fn fetch(address: &str) -> Result<Vec<u8>, DataError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent("mixora")
        .build()
        .into();
    // An address can hold a password, so errors leave it out.
    let fail = |error| match error {
        ureq::Error::BodyExceedsLimit(_) => DataError::TooLarge,
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => {
            DataError::Read("the web address is not valid".into())
        }
        error => DataError::Read(error.to_string()),
    };
    let mut answer = agent.get(address).call().map_err(fail)?;
    let body = answer.body_mut().with_config().limit(MAX_BYTES);
    let bytes = body.read_to_vec().map_err(fail)?;
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
    let start = start.trim_start_matches(['\u{feff}', ' ', '\r', '\n', '\t']);
    if start.starts_with("<!doctype html") || start.starts_with("<html") {
        return Err(DataError::WebPage);
    }
    Ok(bytes)
}

/// A link to a Google sheet, as its owner shares it, becomes the address of its rows.
pub(crate) fn address(from: &str, sheet: &str) -> String {
    let Some((_, rest)) = from.split_once("://docs.google.com/spreadsheets/d/") else {
        return from.to_owned();
    };
    let (id, rest) = rest.split_once('/').unwrap_or((rest, ""));
    // Sheets published to the web already have an address of their own.
    if id == "e" || rest.starts_with("export") || rest.starts_with("gviz") {
        return from.to_owned();
    }
    let id = id.split(['?', '#']).next().unwrap_or_default();
    let book = format!("https://docs.google.com/spreadsheets/d/{id}");
    if !sheet.trim().is_empty() {
        return format!(
            "{book}/gviz/tq?tqx=out:csv&headers=0&sheet={}",
            encoded(sheet.trim())
        );
    }
    let digits = |(_, after): (&str, &str)| -> String {
        after.chars().take_while(char::is_ascii_digit).collect()
    };
    match rest.split_once("gid=").map(digits) {
        Some(tab) if !tab.is_empty() => format!("{book}/export?format=csv&gid={tab}"),
        _ => format!("{book}/export?format=csv"),
    }
}

fn encoded(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn a_shared_google_sheet_is_read_as_rows() {
        let book = "https://docs.google.com/spreadsheets/d/1aB_c-9";
        let edit = format!("{book}/edit?usp=sharing#gid=42");
        assert_eq!(
            address(&edit, ""),
            format!("{book}/export?format=csv&gid=42")
        );
        assert_eq!(address(book, ""), format!("{book}/export?format=csv"));
        let named = format!("{book}/gviz/tq?tqx=out:csv&headers=0&sheet=Day%201%20%26%20%C3%A9");
        assert_eq!(address(&edit, "Day 1 & é"), named);
        for other in [
            "https://docs.google.com/spreadsheets/d/e/2PACX/pub?output=csv",
            "https://example.com/scores.json?key=1",
            &named,
        ] {
            assert_eq!(address(other, ""), other);
        }
    }

    #[test]
    fn only_web_addresses_are_fetched() {
        assert!(is_web("HTTPS://example.com"));
        assert!(is_web("http://a"));
        for path in ["C:\\scores.csv", "/scores.csv", "ftp://a", "é", ""] {
            assert!(!is_web(path));
        }
    }

    fn serve(answer: &'static str) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/?key=secret", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let _ = client.read(&mut [0; 2048]);
            client.write_all(answer.as_bytes()).unwrap();
        });
        address
    }

    #[test]
    fn a_web_address_is_read_and_its_failures_do_not_tell_the_key() {
        let ok = serve("HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nTeam\nA");
        assert_eq!(fetch(&ok).unwrap(), b"Team\nA");
        let page = serve("HTTP/1.1 200 OK\r\nContent-Length: 21\r\n\r\n\n<!DOCTYPE html><html>");
        assert_eq!(fetch(&page), Err(DataError::WebPage));
        let missing = serve("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        for address in [
            missing,
            "http://127.0.0.1:1/?key=secret".into(),
            "http://a b?secret".into(),
        ] {
            let error = fetch(&address).unwrap_err().to_string();
            assert!(!error.contains("secret"), "{error}");
        }
    }
}
