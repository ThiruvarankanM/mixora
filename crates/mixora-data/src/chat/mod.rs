//! Comments of a live chat as a table that grows.

mod irc;
mod youtube;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use mixora_core::{DataSource, Table};

use crate::DataError;

const MAX_COMMENTS: usize = 1000;
const MAX_LETTERS: usize = 500;
const STEP: Duration = Duration::from_millis(500);
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
struct Comment {
    id: String,
    author: String,
    name: String,
    text: String,
}

#[derive(Debug)]
enum Change {
    Said(Comment),
    /// By the number of the comment.
    Deleted(String),
    /// Everything one author wrote, or everything there is.
    Cleared(Option<String>),
}

#[derive(Debug, Default)]
struct Log {
    comments: VecDeque<Comment>,
    error: Option<String>,
    changed: bool,
}

impl Log {
    fn take(&mut self, change: Change) {
        self.changed = true;
        match change {
            Change::Said(comment) => {
                if self.comments.iter().any(|old| old.id == comment.id) {
                    return;
                }
                if self.comments.len() == MAX_COMMENTS {
                    self.comments.pop_front();
                }
                let name = clean(&comment.name);
                let text = clean(&comment.text);
                self.comments.push_back(Comment {
                    name,
                    text,
                    ..comment
                });
            }
            Change::Deleted(id) => self.blank(|comment| comment.id == id),
            Change::Cleared(None) => self.blank(|_| true),
            Change::Cleared(Some(author)) => self.blank(|comment| comment.author == author),
        }
    }

    /// The row stays, so a title that shows it goes empty.
    fn blank(&mut self, which: impl Fn(&Comment) -> bool) {
        for comment in self.comments.iter_mut().filter(|c| which(c)) {
            comment.name.clear();
            comment.text.clear();
        }
    }

    /// The first row is empty: nothing is shown until someone picks a comment.
    fn table(&self) -> Table {
        let rows = self.comments.iter();
        let rows = rows.map(|c| vec![c.name.clone(), c.text.clone(), c.id.clone()]);
        Table {
            columns: ["Name", "Text", "Id"].map(String::from).to_vec(),
            rows: std::iter::once(vec![String::new(); 3])
                .chain(rows)
                .collect(),
        }
    }
}

fn clean(text: &str) -> String {
    let text = text.replace(char::is_control, " ");
    text.trim().chars().take(MAX_LETTERS).collect()
}

fn lock(log: &Mutex<Log>) -> MutexGuard<'_, Log> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the thread that listens holds. It ends once nobody reads the chat any more.
#[derive(Debug, Clone)]
struct Listener(Weak<Mutex<Log>>);

impl Listener {
    fn wanted(&self) -> bool {
        self.0.strong_count() > 0
    }

    fn joined(&self) {
        if let Some(log) = self.0.upgrade() {
            let mut log = lock(&log);
            log.changed = true;
            log.error = None;
        }
    }

    fn failed(&self, error: String) {
        if let Some(log) = self.0.upgrade() {
            let mut log = lock(&log);
            log.changed = true;
            log.error = Some(error);
        }
    }

    fn take(&self, change: Change) {
        if let Some(log) = self.0.upgrade() {
            lock(&log).take(change);
        }
    }

    fn wait(&self, time: Duration) {
        let mut waited = Duration::ZERO;
        while waited < time && self.wanted() {
            thread::sleep(STEP);
            waited += STEP;
        }
    }

    /// Listens again and again. `session` returns what ended it.
    fn run(&self, mut session: impl FnMut(&Self) -> String) {
        let mut wait = FIRST_WAIT;
        while self.wanted() {
            let error = session(self);
            let Some(log) = self.0.upgrade() else { return };
            if lock(&log).error.is_none() {
                wait = FIRST_WAIT;
            }
            drop(log);
            self.failed(error);
            self.wait(wait);
            wait = (wait * 2).min(LONGEST_WAIT);
        }
    }
}

#[derive(Debug)]
pub(crate) struct Chat(Arc<Mutex<Log>>);

impl Chat {
    pub(crate) fn open(source: &DataSource) -> Result<Self, DataError> {
        let log = Arc::new(Mutex::new(Log::default()));
        let listener = Listener(Arc::downgrade(&log));
        let from = source.from.trim();
        if let Some(video) = youtube::video(from) {
            let key = source.part.trim().to_owned();
            if key.is_empty() {
                return Err(DataError::NoKey);
            }
            let mut stream = youtube::Stream::new(youtube::API, video, key);
            thread::spawn(move || listener.run(|to| stream.listen(to)));
        } else {
            let room = irc::Room::parse(from).ok_or(DataError::NoChat)?;
            thread::spawn(move || listener.run(|to| room.listen(to)));
        }
        Ok(Self(log))
    }

    /// `None` when nothing happened since the last time.
    pub(crate) fn read(&self) -> Option<Result<Table, DataError>> {
        let mut log = lock(&self.0);
        if !std::mem::take(&mut log.changed) {
            return None;
        }
        Some(match &log.error {
            Some(error) => Err(DataError::Read(error.clone())),
            None => Ok(log.table()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(id: &str, author: &str, text: &str) -> Change {
        Change::Said(Comment {
            id: id.into(),
            author: author.into(),
            name: author.to_uppercase(),
            text: text.into(),
        })
    }

    #[test]
    fn removed_comments_go_empty_where_they_are() {
        let mut log = Log::default();
        for (id, author) in [("1", "ann"), ("2", "bob"), ("3", "ann"), ("4", "cy")] {
            log.take(said(id, author, " Hi\u{7}there\n"));
        }
        log.take(said("4", "cy", "the same one again"));
        let texts = |log: &Log| -> Vec<String> {
            let rows = log.table().rows.into_iter();
            rows.map(|row| row[1].clone()).collect()
        };
        assert_eq!(log.table().rows[0], ["", "", ""]);
        assert_eq!(log.table().rows[1], ["ANN", "Hi there", "1"]);
        assert_eq!(
            texts(&log),
            ["", "Hi there", "Hi there", "Hi there", "Hi there"]
        );
        log.take(Change::Deleted("2".into()));
        assert_eq!(texts(&log), ["", "Hi there", "", "Hi there", "Hi there"]);
        log.take(Change::Cleared(Some("ann".into())));
        assert_eq!(texts(&log), ["", "", "", "", "Hi there"]);
        assert_eq!(log.table().rows[1], ["", "", "1"]);
        log.take(Change::Cleared(None));
        assert_eq!(texts(&log), [""; 5]);
    }

    #[test]
    fn the_oldest_comments_make_room() {
        let mut log = Log::default();
        for id in 0..=MAX_COMMENTS {
            log.take(said(&id.to_string(), "ann", &"é".repeat(MAX_LETTERS + 1)));
        }
        let rows = log.table().rows;
        assert_eq!(rows.len(), MAX_COMMENTS + 1);
        assert_eq!(rows[1][2], "1");
        assert_eq!(rows[1][1].chars().count(), MAX_LETTERS);
    }
}
