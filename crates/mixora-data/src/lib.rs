//! Reads the tables that titles show, from files and web addresses.

mod chat;
mod place;
mod sheet;
mod tree;

use std::path::Path;
use std::time::{Duration, SystemTime};

use mixora_core::{DataKind, DataSource, Table};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DataError {
    #[error("cannot read it: {0}")]
    Read(String),
    #[error("it is larger than 16 MB")]
    TooLarge,
    #[error("the file is empty")]
    Empty,
    #[error("this is a web page, not data. Is the sheet shared with anyone who has the link?")]
    WebPage,
    #[error("it is not valid {kind}: {message}")]
    Invalid { kind: &'static str, message: String },
    #[error("there is no {0:?} in it")]
    NoPart(String),
    #[error("this is not the address of a chat")]
    NoChat,
    #[error("YouTube needs an API key")]
    NoKey,
}

type Stamp = (SystemTime, u64);

/// Reads one source again and again.
#[derive(Debug)]
pub struct Reader {
    source: DataSource,
    seen: Option<Stamp>,
    chat: Option<chat::Chat>,
}

impl Reader {
    pub fn new(source: DataSource) -> Self {
        Self {
            source,
            seen: None,
            chat: None,
        }
    }

    /// Reads the file even if it has not changed.
    pub fn forget(&mut self) {
        self.seen = None;
    }

    /// `None` when the file has not changed since it was last read.
    pub fn read(&mut self) -> Option<Result<Table, DataError>> {
        if self.source.is_chat() {
            return self.read_chat();
        }
        let from = self.source.from.trim();
        if place::is_web(from) {
            let bytes = place::fetch(&place::address(from, &self.source.part));
            return Some(bytes.and_then(|bytes| parse(&bytes, &self.source)));
        }
        let path = Path::new(from);
        let mut stamp = place::stamp(path);
        if stamp.is_some() && stamp == self.seen {
            return None;
        }
        let mut bytes = place::load(path);
        for _ in 0..5 {
            let now = place::stamp(path);
            if now == stamp {
                break;
            }
            // Another program is still writing it.
            std::thread::sleep(Duration::from_millis(100));
            stamp = place::stamp(path);
            bytes = place::load(path);
        }
        self.seen = stamp;
        Some(bytes.and_then(|bytes| parse(&bytes, &self.source)))
    }

    fn read_chat(&mut self) -> Option<Result<Table, DataError>> {
        if let Some(chat) = &self.chat {
            return chat.read();
        }
        match chat::Chat::open(&self.source) {
            Ok(chat) => {
                self.chat = Some(chat);
                None
            }
            Err(error) => Some(Err(error)),
        }
    }
}

/// Makes a table of the contents of a file.
pub fn parse(bytes: &[u8], source: &DataSource) -> Result<Table, DataError> {
    // Programs often empty a file before they write it again.
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(DataError::Empty);
    }
    let mut table = match kind(bytes, source) {
        DataKind::Excel => sheet::excel(bytes, &source.part, source.header)?,
        DataKind::Json => tree::json(&text(bytes), &source.part, source.header)?,
        DataKind::Xml => tree::xml(&text(bytes), &source.part)?,
        DataKind::Text => Table {
            columns: vec!["Text".into()],
            rows: text(bytes)
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| vec![line.to_owned()])
                .collect(),
        },
        DataKind::Csv | DataKind::Auto | DataKind::Chat => sheet::csv(&text(bytes), source.header)?,
    };
    table.rows.truncate(Table::MAX_ROWS);
    Ok(table)
}

fn kind(bytes: &[u8], source: &DataSource) -> DataKind {
    if source.kind != DataKind::Auto {
        return source.kind;
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return DataKind::Excel;
    }
    let name = source.from.trim().to_lowercase();
    let ends = |end: &str| name.ends_with(end);
    if ends(".csv") || ends(".tsv") {
        return DataKind::Csv;
    }
    if ends(".txt") {
        return DataKind::Text;
    }
    match text(bytes).trim_start().chars().next() {
        Some('<') => DataKind::Xml,
        Some('{' | '[') => DataKind::Json,
        _ => DataKind::Csv,
    }
}

/// UTF-8, UTF-16 with its mark, or else Latin-1.
fn text(bytes: &[u8]) -> String {
    let wide = |read: fn([u8; 2]) -> u16| {
        let units: Vec<_> = bytes[2..]
            .as_chunks()
            .0
            .iter()
            .map(|pair| read(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            match std::str::from_utf8(bytes) {
                Ok(text) => text.to_owned(),
                Err(_) => bytes.iter().copied().map(char::from).collect(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_is_found_by_looking() {
        let look = |bytes: &[u8], from: &str| {
            let from = from.into();
            kind(
                bytes,
                &DataSource {
                    from,
                    ..DataSource::default()
                },
            )
        };
        assert_eq!(look(b"PK\x03\x04", "a.csv"), DataKind::Excel);
        assert_eq!(look(b"  <rss>", "https://a/feed"), DataKind::Xml);
        assert_eq!(look(b"\xEF\xBB\xBF[1]", "a"), DataKind::Json);
        assert_eq!(look(b"[a],b", "A.CSV"), DataKind::Csv);
        assert_eq!(look(b"Hello, all", "a.txt"), DataKind::Text);
        assert_eq!(look(b"Team,Points", "https://a/b"), DataKind::Csv);
    }

    #[test]
    fn letters_survive_every_usual_encoding() {
        let little: Vec<u8> = "\u{feff}Zoë"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let big: Vec<u8> = "\u{feff}Zoë"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let marked = "\u{feff}Zoë".as_bytes();
        for bytes in [&little, &big, marked, "Zoë".as_bytes(), b"Zo\xEB"] {
            assert_eq!(text(bytes), "Zoë");
        }
    }

    #[test]
    fn each_line_of_a_text_is_a_row() {
        let source = DataSource {
            kind: DataKind::Text,
            ..DataSource::default()
        };
        let table = parse(b"One, two\r\n\r\nThree", &source).unwrap();
        assert_eq!(table.columns, ["Text"]);
        assert_eq!(table.rows, [["One, two"], ["Three"]]);
        assert_eq!(parse(b" \n", &source), Err(DataError::Empty));
        let long = "line\n".repeat(Table::MAX_ROWS + 5);
        let table = parse(long.as_bytes(), &source).unwrap();
        assert_eq!(table.rows.len(), Table::MAX_ROWS);
    }

    #[test]
    fn a_spreadsheet_gives_the_rows_of_the_sheet_asked_for() {
        let bytes = include_bytes!("../tests/fixtures/scores.xlsx");
        let read = |part: &str| {
            let part = part.into();
            parse(
                bytes,
                &DataSource {
                    part,
                    ..DataSource::default()
                },
            )
        };
        let table = read("").unwrap();
        assert_eq!(table.columns, ["Team", "Points", "Kickoff"]);
        assert_eq!(table.rows, [["Lions", "0.3", "2026-12-24 18:00"]]);
        assert_eq!(read("players").unwrap().rows, [["Zoë"]]);
        assert_eq!(read("Nope"), Err(DataError::NoPart("Nope".into())));
    }

    #[test]
    fn a_file_is_read_again_only_after_a_change() {
        let folder = std::env::temp_dir().join(format!("mixora-data-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("scores.csv");
        std::fs::write(&path, "Team\nLions").unwrap();
        let mut reader = Reader::new(DataSource {
            from: path.to_str().unwrap().into(),
            ..DataSource::default()
        });
        let mut rows = || reader.read().map(|read| read.map(|table| table.rows));
        assert_eq!(rows(), Some(Ok(vec![vec!["Lions".into()]])));
        assert_eq!(rows(), None);
        std::fs::write(&path, "Team\nTigers").unwrap();
        assert_eq!(rows(), Some(Ok(vec![vec!["Tigers".into()]])));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(matches!(rows(), Some(Err(DataError::Read(_)))));
        assert!(matches!(rows(), Some(Err(DataError::Read(_)))));
    }
}
