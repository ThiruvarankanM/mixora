use std::num::NonZeroUsize;

use crate::{ActionError, Event, InputId, InputSource, Show};

impl Show {
    /// The page shown and the number of pages, zero until the file has been opened.
    pub(crate) fn pdf(&self, id: InputId) -> Option<(usize, usize)> {
        match self.input(id)?.source {
            InputSource::Pdf { page, pages, .. } => Some((page.get(), pages)),
            _ => None,
        }
    }

    pub(crate) fn turn_to(&mut self, id: InputId, to: usize) -> Result<Vec<Event>, ActionError> {
        let InputSource::Pdf { page, pages, .. } = &mut self.input_mut(id)?.source else {
            return Err(ActionError::NotAPlaylist(id));
        };
        let to = NonZeroUsize::new(to)
            .filter(|to| *pages == 0 || to.get() <= *pages)
            .ok_or(ActionError::UnknownItem(to))?;
        if *page == to {
            return Ok(Vec::new());
        }
        *page = to;
        Ok(vec![Event::PageChanged {
            input: id,
            page: to.get(),
            pages: *pages,
        }])
    }

    /// Notes how many pages the opened file has. Called by the engine.
    pub fn count_pages(&mut self, input: InputId, count: NonZeroUsize) -> Vec<Event> {
        let Ok(InputSource::Pdf { page, pages, .. }) =
            self.input_mut(input).map(|input| &mut input.source)
        else {
            return Vec::new();
        };
        let before = (*page, *pages);
        *page = count.min(*page);
        *pages = count.get();
        if before == (*page, *pages) {
            return Vec::new();
        }
        vec![Event::PageChanged {
            input,
            page: page.get(),
            pages: *pages,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, VideoFormat};

    const PDF: InputId = InputId(1);

    fn show(source: &str) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let source = serde_json::from_str(source).unwrap();
        let name = "Slides".into();
        show.apply(Action::AddInput { name, source }).unwrap();
        show
    }

    fn turned(page: usize, pages: usize) -> Vec<Event> {
        vec![Event::PageChanged {
            input: PDF,
            page,
            pages,
        }]
    }

    #[test]
    fn pages_turn_and_stop_at_both_ends() {
        let mut show = show(r#"{"type":"pdf","path":"slides.pdf"}"#);
        let three = NonZeroUsize::new(3).unwrap();
        assert_eq!(show.count_pages(PDF, three), turned(1, 3));
        assert_eq!(show.count_pages(PDF, three), []);
        let next = Action::NextItem { input: PDF };
        let previous = Action::PreviousItem { input: PDF };
        assert_eq!(show.apply(previous.clone()).unwrap(), []);
        assert_eq!(show.apply(next.clone()).unwrap(), turned(2, 3));
        assert_eq!(show.apply(next.clone()).unwrap(), turned(3, 3));
        assert_eq!(show.apply(next).unwrap(), []);
        assert_eq!(show.apply(previous).unwrap(), turned(2, 3));
        let go = |item| Action::SetItem { input: PDF, item };
        assert_eq!(show.apply(go(1)).unwrap(), turned(1, 3));
        for item in [0, 4] {
            assert_eq!(show.apply(go(item)), Err(ActionError::UnknownItem(item)));
        }
    }

    #[test]
    fn a_file_that_got_shorter_shows_its_last_page() {
        let mut show = show(r#"{"type":"pdf","path":"slides.pdf","page":9}"#);
        let two = NonZeroUsize::new(2).unwrap();
        assert_eq!(show.count_pages(PDF, two), turned(2, 2));
    }

    #[test]
    fn a_saved_show_keeps_the_page() {
        let mut show = show(r#"{"type":"pdf","path":"slides.pdf"}"#);
        let item = 4;
        show.apply(Action::SetItem { input: PDF, item }).unwrap();
        let text = show.to_show_file();
        let loaded = Show::from_show_file(&text).unwrap();
        assert_eq!(loaded.inputs(), show.inputs());
        let broken = text.replace("\"page\": 4", "\"page\": 0");
        assert!(Show::from_show_file(&broken).is_err());
    }
}
