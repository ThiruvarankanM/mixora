use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, Show, Title, TitleItem};

/// A table that is read again and again. Titles show its cells as `{name.Column}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataSource {
    pub name: String,
    /// A file or a web address.
    pub from: String,
    #[serde(default)]
    pub kind: DataKind,
    /// The sheet of a spreadsheet, or where JSON or XML holds its rows, such as `league.teams`.
    /// For a `YouTube` chat, the API key.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    /// The first row of a spreadsheet names its columns. Without it they are A, B, C.
    #[serde(default = "yes")]
    pub header: bool,
    /// How often it is read again. Zero reads it once.
    #[serde(default = "DataSource::usual_check")]
    pub check_seconds: u32,
    /// How long each row stays before the next one. Zero stays on the row.
    #[serde(default)]
    pub auto_next_ms: u32,
    /// Goes on with the first row after the last.
    #[serde(default)]
    pub looping: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataKind {
    /// Decided by looking at the contents.
    #[default]
    Auto,
    Csv,
    Excel,
    Json,
    /// Also RSS and Atom feeds.
    Xml,
    /// Each line is a row with the one column `Text`.
    Text,
    /// The comments of a live chat, the newest last. The first row is empty.
    Chat,
}

impl Default for DataSource {
    fn default() -> Self {
        Self {
            name: String::new(),
            from: String::new(),
            kind: DataKind::Auto,
            part: String::new(),
            header: true,
            check_seconds: Self::usual_check(),
            auto_next_ms: 0,
            looping: false,
        }
    }
}

fn yes() -> bool {
    true
}

impl DataSource {
    pub const MAX_SOURCES: usize = 32;
    pub const MAX_NAME: usize = 64;
    pub const MAX_CHECK_SECONDS: u32 = 24 * 60 * 60;
    pub const MAX_AUTO_NEXT_MS: u32 = 60 * 60 * 1000;

    fn usual_check() -> u32 {
        5
    }

    pub fn is_valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.trim() == self.name
            && self.name.chars().count() <= Self::MAX_NAME
            && !self.name.contains(['{', '}', '.', ':'])
            && !self.from.trim().is_empty()
            && self.check_seconds <= Self::MAX_CHECK_SECONDS
            && self.auto_next_ms <= Self::MAX_AUTO_NEXT_MS
    }

    pub fn is_chat(&self) -> bool {
        const CHATS: [&str; 6] = [
            "twitch.tv/",
            "youtube.com/watch",
            "youtube.com/live/",
            "youtu.be/",
            "irc://",
            "ircs://",
        ];
        let from = self.from.trim().to_lowercase();
        let page = from
            .strip_prefix("https://")
            .or_else(|| from.strip_prefix("http://"));
        let page = page.unwrap_or(&from);
        let page = page.strip_prefix("www.").unwrap_or(page);
        let page = page.strip_prefix("m.").unwrap_or(page);
        self.kind == DataKind::Chat
            || self.kind == DataKind::Auto && CHATS.iter().any(|chat| page.starts_with(chat))
    }

    /// Whether both read the same rows in the same way.
    pub fn reads_like(&self, other: &Self) -> bool {
        self.same_rows(other) && self.check_seconds == other.check_seconds
    }

    fn same_rows(&self, other: &Self) -> bool {
        (&self.from, self.kind, &self.part, self.header)
            == (&other.from, other.kind, &other.part, other.header)
    }

    fn is_called(&self, name: &str) -> bool {
        self.name.to_lowercase() == name.to_lowercase()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<String>,
    /// A row may be shorter than the columns.
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub const MAX_ROWS: usize = 10_000;
    pub const MAX_COLUMNS: usize = 200;

    fn column(&self, name: &str) -> Option<usize> {
        let name = name.trim().to_lowercase();
        let mut columns = self.columns.iter();
        columns.position(|column| column.trim().to_lowercase() == name)
    }

    /// Empty when there is no such cell. The row counts from zero.
    pub fn cell(&self, row: usize, column: usize) -> &str {
        let cell = self.rows.get(row).and_then(|cells| cells.get(column));
        cell.map_or("", String::as_str)
    }
}

/// A data source with what was last read from it, which is not saved with the show.
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    pub source: DataSource,
    pub table: Arc<Table>,
    pub error: Option<String>,
    row: usize,
    /// The source now points elsewhere; the old rows stay until the new ones are here.
    moved: bool,
    frames: u64,
}

impl Data {
    pub(crate) fn new(source: DataSource) -> Self {
        Self {
            source,
            table: Arc::default(),
            error: None,
            row: 0,
            moved: true,
            frames: 0,
        }
    }

    pub(crate) fn set_source(&mut self, source: DataSource) {
        self.moved |= !self.source.same_rows(&source);
        self.frames = 0;
        self.source = source;
    }

    /// The current row, counted from one, or zero without rows.
    pub fn row(&self) -> usize {
        (self.row + 1).min(self.table.rows.len())
    }

    /// What `Column`, `Column:3` or `Column:all` reads.
    fn read(&self, wanted: &str) -> String {
        if let Some(column) = self.table.column(wanted) {
            return self.table.cell(self.row, column).to_owned();
        }
        let Some((name, rows)) = wanted.rsplit_once(':') else {
            return String::new();
        };
        let Some(column) = self.table.column(name) else {
            return String::new();
        };
        if rows == "all" {
            return self.all(column);
        }
        let row = rows.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        row.map_or_default(|row| self.table.cell(row, column).to_owned())
    }

    /// Every cell of a column on its own line, up to what a title can hold.
    fn all(&self, column: usize) -> String {
        let mut text = String::new();
        for row in 0..self.table.rows.len() {
            let cell = self.table.cell(row, column).trim();
            if cell.is_empty() {
                continue;
            }
            if text.len() + cell.len() >= Title::MAX_TEXT {
                break;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            // One row stays one message of a ticker.
            text.push_str(&cell.replace(['\r', '\n'], " "));
        }
        text
    }

    /// New comments push the old ones out, but the one that was picked stays.
    fn keep_comment(&mut self, table: &mut Table) {
        let Some(picked) = self.table.rows.get(self.row) else {
            return;
        };
        let place = table
            .rows
            .iter()
            .position(|row| row.last() == picked.last());
        self.row = place.unwrap_or_else(|| {
            let end = table.rows.len().min(1);
            table.rows.insert(end, picked.clone());
            end
        });
    }

    fn go_to(&mut self, row: usize) -> Vec<Event> {
        self.frames = 0;
        if self.row == row {
            return Vec::new();
        }
        self.row = row;
        vec![self.at_row()]
    }

    fn next(&mut self) -> Vec<Event> {
        let next = self.row + 1;
        if next < self.table.rows.len() {
            self.go_to(next)
        } else if self.source.looping {
            self.go_to(0)
        } else {
            self.go_to(self.row)
        }
    }

    fn at_row(&self) -> Event {
        Event::DataRowChanged {
            name: self.source.name.clone(),
            row: self.row(),
        }
    }
}

pub(crate) fn valid_sources(sources: &[DataSource]) -> bool {
    sources.len() <= DataSource::MAX_SOURCES
        && sources.iter().enumerate().all(|(index, source)| {
            source.is_valid() && !sources[..index].iter().any(|s| s.is_called(&source.name))
        })
}

impl Title {
    /// Whether a text or an image asks for something in braces.
    fn has_braces(&self) -> bool {
        self.items.iter().any(|item| match item {
            TitleItem::Image { path, .. } => path.to_string_lossy().contains('{'),
            item => item.text().is_some_and(|text| text.contains('{')),
        })
    }
}

impl Show {
    pub fn data(&self) -> &[Data] {
        &self.data
    }

    fn data_named(&mut self, name: &str) -> Result<&mut Data, ActionError> {
        self.data
            .iter_mut()
            .find(|data| data.source.is_called(name))
            .ok_or_else(|| ActionError::UnknownData(name.to_owned()))
    }

    pub(crate) fn shows_data(&self, title: &Title) -> bool {
        !self.data.is_empty() && title.has_braces()
    }

    /// Puts the current cells in place of `{name.Column}`.
    pub(crate) fn fill_data(&self, title: &mut Title) {
        if !self.shows_data(title) {
            return;
        }
        for item in &mut title.items {
            if let TitleItem::Image { path, .. } = item {
                let filled = self.with_cells(&path.to_string_lossy());
                if let Some(filled) = filled {
                    *path = filled.trim().into();
                }
            } else if let Some(text) = item.text_mut()
                && let Some(filled) = self.with_cells(text)
            {
                *text = filled.chars().take(Title::MAX_TEXT).collect();
            }
        }
        // A cell without a file name shows no image.
        title.items.retain(
            |item| !matches!(item, TitleItem::Image { path, .. } if path.as_os_str().is_empty()),
        );
    }

    /// `None` when nothing in the text names a data source. What a cell holds is not filled again.
    fn with_cells(&self, text: &str) -> Option<String> {
        let mut filled = String::new();
        let mut rest = text;
        let mut found = false;
        while let Some(start) = rest.find('{') {
            let (before, inside) = rest.split_at(start);
            filled.push_str(before);
            let cell = inside.find('}').and_then(|end| {
                let (name, column) = inside[1..end].split_once('.')?;
                let data = self.data.iter().find(|d| d.source.is_called(name.trim()))?;
                Some((data.read(column), end + 1))
            });
            if let Some((cell, end)) = cell {
                filled.push_str(&cell);
                rest = &inside[end..];
                found = true;
            } else {
                filled.push('{');
                rest = &inside[1..];
            }
        }
        filled.push_str(rest);
        found.then_some(filled)
    }

    pub(crate) fn set_data_source(
        &mut self,
        source: DataSource,
    ) -> Result<Vec<Event>, ActionError> {
        if !source.is_valid() {
            return Err(ActionError::InvalidData);
        }
        let name = source.name.clone();
        if let Ok(data) = self.data_named(&name) {
            if data.source == source {
                return Ok(Vec::new());
            }
            data.set_source(source);
        } else {
            if self.data.len() >= DataSource::MAX_SOURCES {
                return Err(ActionError::InvalidData);
            }
            self.data.push(Data::new(source));
        }
        Ok(vec![Event::DataSourceSaved { name }])
    }

    pub(crate) fn remove_data_source(&mut self, name: &str) -> Result<Vec<Event>, ActionError> {
        let name = self.data_named(name)?.source.name.clone();
        self.data.retain(|data| data.source.name != name);
        Ok(vec![Event::DataSourceRemoved { name }])
    }

    pub(crate) fn reload_data(&mut self, name: &str) -> Result<Vec<Event>, ActionError> {
        let name = self.data_named(name)?.source.name.clone();
        Ok(vec![Event::DataReloadRequested { name }])
    }

    pub(crate) fn set_data_row(
        &mut self,
        name: &str,
        row: usize,
    ) -> Result<Vec<Event>, ActionError> {
        let data = self.data_named(name)?;
        if row == 0 || row > data.table.rows.len() {
            return Err(ActionError::UnknownRow(row));
        }
        Ok(data.go_to(row - 1))
    }

    pub(crate) fn next_data_row(&mut self, name: &str) -> Result<Vec<Event>, ActionError> {
        Ok(self.data_named(name)?.next())
    }

    pub(crate) fn previous_data_row(&mut self, name: &str) -> Result<Vec<Event>, ActionError> {
        let data = self.data_named(name)?;
        let last = data.table.rows.len().saturating_sub(1);
        let row = match data.row.checked_sub(1) {
            Some(row) => row,
            None if data.source.looping => last,
            None => 0,
        };
        Ok(data.go_to(row))
    }

    /// Takes what was read from a source. After a failure the last good rows stay.
    pub fn data_read(&mut self, name: &str, read: Result<Table, String>) -> Vec<Event> {
        let Ok(data) = self.data_named(name) else {
            return Vec::new();
        };
        let name = data.source.name.clone();
        let mut table = match read {
            Ok(table) => table,
            Err(error) => {
                let known = data.error.replace(error.clone()).is_some();
                return if known {
                    Vec::new()
                } else {
                    vec![Event::DataFailed { name, error }]
                };
            }
        };
        let mut events = Vec::new();
        if data.error.take().is_some() {
            events.push(Event::DataRecovered { name: name.clone() });
        }
        let moved = std::mem::take(&mut data.moved);
        if data.source.is_chat() && !moved {
            data.keep_comment(&mut table);
        }
        if *data.table == table && !moved {
            return events;
        }
        let rows = table.rows.len();
        data.table = Arc::new(table);
        events.push(Event::DataChanged { name, rows });
        let row = if moved { 0 } else { data.row };
        if row != data.row || row >= rows.max(1) {
            events.extend(data.go_to(row.min(rows.saturating_sub(1))));
        }
        events
    }

    pub(crate) fn advance_data(&mut self) -> Vec<Event> {
        let rate = self.format.frame_rate;
        let mut events = Vec::new();
        for data in &mut self.data {
            if data.source.auto_next_ms == 0 || data.table.rows.len() < 2 {
                continue;
            }
            data.frames += 1;
            let ms = data.frames * 1000 * u64::from(rate.den) / u64::from(rate.num);
            if ms >= u64::from(data.source.auto_next_ms) {
                events.extend(data.next());
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputId, InputSource, TimeOfDay, VideoFormat};

    fn scores() -> DataSource {
        DataSource {
            name: "scores".into(),
            from: "scores.csv".into(),
            ..DataSource::default()
        }
    }

    fn table(rows: &[[&str; 2]]) -> Table {
        Table {
            columns: vec!["Team".into(), "Points".into()],
            rows: rows
                .iter()
                .map(|row| row.map(String::from).to_vec())
                .collect(),
        }
    }

    const ROWS: [[&str; 2]; 3] = [["Lions", "12"], ["Tigers", "7"], ["Bears", ""]];

    fn show(text: &str) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let name = "Score".into();
        let title = Title::lower_third(text, "");
        let source = InputSource::Title { title };
        show.apply(Action::AddInput { name, source }).unwrap();
        show.apply(Action::SetDataSource { source: scores() })
            .unwrap();
        show.data_read("scores", Ok(table(&ROWS)));
        show
    }

    fn text(show: &Show) -> String {
        let title = show.title_at(InputId(1), TimeOfDay::default()).unwrap();
        title.items[2].text().unwrap().to_owned()
    }

    fn row(name: &str, row: usize) -> Event {
        let name = name.into();
        Event::DataRowChanged { name, row }
    }

    fn next(show: &mut Show) -> Vec<Event> {
        let name = "scores".into();
        show.apply(Action::NextDataRow { name }).unwrap()
    }

    #[test]
    fn a_title_reads_the_current_row() {
        let mut show = show("{scores.Team}: {Scores.points} at {time}");
        assert_eq!(show.live_titles().count(), 1);
        assert_eq!(text(&show), "Lions: 12 at 00:00");
        assert_eq!(next(&mut show), [row("scores", 2)]);
        assert_eq!(text(&show), "Tigers: 7 at 00:00");
        next(&mut show);
        assert_eq!(next(&mut show), []);
        assert_eq!(text(&show), "Bears:  at 00:00");
        let name = String::from("scores");
        let set = |row| Action::SetDataRow {
            name: name.clone(),
            row,
        };
        assert_eq!(show.apply(set(1)).unwrap(), [row("scores", 1)]);
        assert_eq!(show.apply(set(4)), Err(ActionError::UnknownRow(4)));
        assert_eq!(show.apply(set(0)), Err(ActionError::UnknownRow(0)));
        let back = Action::PreviousDataRow { name };
        assert_eq!(show.apply(back).unwrap(), []);
    }

    #[test]
    fn a_title_reads_one_row_or_all_of_them() {
        assert_eq!(text(&show("{scores.Team:2}")), "Tigers");
        assert_eq!(text(&show("{scores.Team:all}")), "Lions\nTigers\nBears");
        assert_eq!(text(&show("{scores.Points:9}{scores.Nothing}")), "");
        assert_eq!(text(&show("{other.Team} {")), "{other.Team} {");
    }

    #[test]
    fn cells_are_shown_as_they_are_and_cut_to_what_a_title_holds() {
        let mut show = show("{scores.Team}");
        let read = |show: &mut Show, cell: &str| {
            show.data_read("scores", Ok(table(&[[cell, ""]])));
            text(show)
        };
        assert_eq!(
            read(&mut show, "{scores.Team}{time}"),
            "{scores.Team}{time}"
        );
        let long = "é".repeat(5000);
        assert_eq!(read(&mut show, &long).chars().count(), Title::MAX_TEXT);
    }

    #[test]
    fn an_image_follows_its_cell_and_is_left_out_without_one() {
        let show = show("");
        let mut title = Title::default();
        title.items.push(TitleItem::Image {
            path: "/logos/{scores.Points}".into(),
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            motion: crate::Motion::default(),
        });
        show.fill_data(&mut title);
        assert!(
            matches!(&title.items[0], TitleItem::Image { path, .. } if path.ends_with("logos/12"))
        );
        let TitleItem::Image { path, .. } = &mut title.items[0] else {
            unreachable!()
        };
        *path = "{scores.Points:3}".into();
        show.fill_data(&mut title);
        assert_eq!(title.items, []);
    }

    #[test]
    fn rows_go_on_by_themselves() {
        let mut show = show("");
        let run = |show: &mut Show| -> Vec<Event> {
            (0..60).flat_map(|_| show.advance_frame()).collect()
        };
        assert_eq!(run(&mut show), []);
        let mut source = scores();
        source.auto_next_ms = 500;
        show.apply(Action::SetDataSource {
            source: source.clone(),
        })
        .unwrap();
        assert_eq!(run(&mut show), [row("scores", 2), row("scores", 3)]);
        assert_eq!(run(&mut show), []);
        source.looping = true;
        show.apply(Action::SetDataSource { source }).unwrap();
        assert_eq!(run(&mut show), [row("scores", 1), row("scores", 2)]);
    }

    #[test]
    fn a_failure_keeps_the_last_rows_and_is_told_once() {
        let mut show = show("{scores.Team}");
        next(&mut show);
        let name = || String::from("scores");
        let failed = Event::DataFailed {
            name: name(),
            error: "gone".into(),
        };
        assert_eq!(show.data_read("scores", Err("gone".into())), [failed]);
        assert_eq!(show.data_read("scores", Err("gone".into())), []);
        assert_eq!(text(&show), "Tigers");
        let back = [Event::DataRecovered { name: name() }];
        assert_eq!(show.data_read("scores", Ok(table(&ROWS))), back);
        assert_eq!(show.data_read("scores", Ok(table(&ROWS))), []);
        let changed = Event::DataChanged {
            name: name(),
            rows: 1,
        };
        let shorter = show.data_read("scores", Ok(table(&ROWS[..1])));
        assert_eq!(shorter, [changed, row("scores", 1)]);
        let emptied = show.data_read("scores", Ok(table(&[])));
        assert_eq!(emptied.len(), 1);
        assert_eq!(show.data()[0].row(), 0);
        assert_eq!(text(&show), "");
    }

    #[test]
    fn another_file_starts_at_its_first_row() {
        let mut show = show("{scores.Team}");
        next(&mut show);
        let mut source = scores();
        source.from = "other.csv".into();
        show.apply(Action::SetDataSource { source }).unwrap();
        assert_eq!(text(&show), "Tigers");
        show.data_read("scores", Ok(table(&ROWS)));
        assert_eq!(text(&show), "Lions");
    }

    #[test]
    fn a_picked_comment_stays_while_the_chat_goes_on() {
        let mut show = show("{scores.Text}");
        let mut source = scores();
        source.from = "https://www.twitch.tv/name".into();
        show.apply(Action::SetDataSource { source }).unwrap();
        let chat = |show: &mut Show, comments: &[[&str; 2]]| {
            let rows = [["", ""]].iter().chain(comments);
            let table = Table {
                columns: vec!["Text".into(), "Id".into()],
                rows: rows.map(|row| row.map(String::from).to_vec()).collect(),
            };
            show.data_read("scores", Ok(table));
            (show.data()[0].row(), text(show))
        };
        let (one, two, three) = (["One", "1"], ["Two", "2"], ["Three", "3"]);
        assert_eq!(chat(&mut show, &[one, two]), (1, String::new()));
        assert_eq!(chat(&mut show, &[one, two, three]), (1, String::new()));
        let name = String::from("scores");
        show.apply(Action::SetDataRow { name, row: 3 }).unwrap();
        assert_eq!(chat(&mut show, &[two, three]), (2, "Two".into()));
        for _ in 0..2 {
            assert_eq!(chat(&mut show, &[three]), (2, "Two".into()));
            assert_eq!(show.data()[0].table.rows.len(), 3);
        }
        assert_eq!(chat(&mut show, &[["", "2"], three]), (2, String::new()));
    }

    #[test]
    fn a_chat_is_known_by_its_address() {
        let is_chat = |from: &str, kind| {
            let from = from.into();
            let source = DataSource {
                from,
                kind,
                ..scores()
            };
            source.is_chat()
        };
        for from in [
            "twitch.tv/name",
            " https://www.Twitch.tv/name",
            "https://m.youtube.com/watch?v=a",
            "https://youtu.be/a",
            "ircs://host/room",
        ] {
            assert!(is_chat(from, DataKind::Auto), "{from}");
        }
        let feed = "https://www.youtube.com/feeds/videos.xml?channel_id=a";
        assert!(!is_chat(feed, DataKind::Auto));
        assert!(!is_chat("twitch.tv/name", DataKind::Csv));
        assert!(is_chat("anything", DataKind::Chat));
    }

    #[test]
    fn sources_are_checked_saved_and_removed() {
        let mut show = show("");
        for name in ["", " a", "a.b", "a:b", "{a", "a}"] {
            let mut source = scores();
            source.name = name.into();
            let set = show.apply(Action::SetDataSource { source });
            assert_eq!(set, Err(ActionError::InvalidData), "{name:?}");
        }
        let file = show.to_show_file();
        let loaded = Show::from_show_file(&file).unwrap();
        assert_eq!(loaded.data()[0].source, scores());
        assert_eq!(loaded.to_show_file(), file);
        let mut twice: serde_json::Value = serde_json::from_str(&file).unwrap();
        let first = twice["data"][0].clone();
        twice["data"].as_array_mut().unwrap().push(first);
        assert!(Show::from_show_file(&twice.to_string()).is_err());

        let name = String::from("Scores");
        show.apply(Action::RemoveDataSource { name: name.clone() })
            .unwrap();
        assert_eq!(show.data(), []);
        let gone = show.apply(Action::NextDataRow { name: name.clone() });
        assert_eq!(gone, Err(ActionError::UnknownData(name)));
    }
}
