use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use mixora_core::{Graphic, InputId};
use mixora_media::{BrowserSource, Frame};

/// How long a page that comes on over another one may stay empty.
const EMPTY_TIME: Duration = Duration::from_secs(2);

/// The open pages of graphic inputs.
#[derive(Debug, Default)]
pub(crate) struct Graphics(HashMap<InputId, Slot>);

#[derive(Debug, Default)]
struct Slot {
    wanted: String,
    shown: Option<Page>,
    // Takes over from the page that is shown once it has something to show itself.
    next: Option<Page>,
}

#[derive(Debug)]
struct Page {
    browser: BrowserSource,
    address: String,
    data: BTreeMap<String, String>,
    on: bool,
    // When the first frame came, and the latest frame while waiting to be shown.
    ready: Option<(Instant, Frame)>,
}

#[derive(Debug)]
pub(crate) enum Change {
    None,
    Open,
    /// The page that is still shown is wanted again.
    Back,
}

#[derive(Debug, Default)]
pub(crate) struct Update {
    pub(crate) frame: Option<Frame>,
    pub(crate) error: Option<String>,
    pub(crate) replaced: bool,
    pub(crate) unused: Vec<BrowserSource>,
}

impl Page {
    fn follow(&mut self, graphic: &Graphic, on: bool) {
        if self.address != graphic.page {
            return;
        }
        if self.data != graphic.data {
            self.data.clone_from(&graphic.data);
            self.browser.update(&self.data);
        }
        self.turn(on);
    }

    fn turn(&mut self, on: bool) {
        if self.on != on {
            self.on = on;
            if on {
                self.browser.play();
            } else {
                self.browser.stop();
            }
        }
    }
}

fn is_empty(frame: &Frame) -> bool {
    frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 0)
}

impl Graphics {
    /// Notes which page is wanted from now on, and returns one that no longer is.
    pub(crate) fn want(
        &mut self,
        id: InputId,
        graphic: &Graphic,
    ) -> (Change, Option<BrowserSource>) {
        let slot = self.0.entry(id).or_default();
        if slot.wanted == graphic.page {
            return (Change::None, None);
        }
        slot.wanted.clone_from(&graphic.page);
        let is_shown = slot
            .shown
            .as_ref()
            .is_some_and(|p| p.address == graphic.page);
        let change = if is_shown { Change::Back } else { Change::Open };
        (change, slot.next.take().map(|page| page.browser))
    }

    /// Takes in a page that has been opened, and returns one there is no use for.
    pub(crate) fn opened(
        &mut self,
        id: InputId,
        browser: BrowserSource,
        graphic: Graphic,
    ) -> Option<BrowserSource> {
        let Some(slot) = self.0.get_mut(&id).filter(|s| s.wanted == graphic.page) else {
            return Some(browser);
        };
        let page = Page {
            browser,
            address: graphic.page,
            data: graphic.data,
            on: false,
            ready: None,
        };
        slot.next.replace(page).map(|page| page.browser)
    }

    pub(crate) fn step(&self, id: InputId) {
        if let Some(page) = self.0.get(&id).and_then(|slot| slot.shown.as_ref()) {
            page.browser.next();
        }
    }

    pub(crate) fn remove(&mut self, id: InputId) -> impl Iterator<Item = BrowserSource> + use<> {
        let slot = self.0.remove(&id).unwrap_or_default();
        slot.shown.into_iter().chain(slot.next).map(|p| p.browser)
    }

    /// Tells the pages what the show wants from them, and collects what they drew.
    pub(crate) fn advance(&mut self, id: InputId, graphic: &Graphic, on: bool) -> Update {
        let mut update = Update::default();
        let Some(slot) = self.0.get_mut(&id) else {
            return update;
        };
        if let Some(page) = &mut slot.shown {
            page.follow(graphic, on);
            update.error = page.browser.error();
            update.frame = page.browser.take_frame();
        }
        let Some(mut page) = slot.next.take() else {
            return update;
        };
        page.follow(graphic, on);
        if let Some(error) = page.browser.error() {
            update.error = Some(error);
            update.unused.push(page.browser);
            return update;
        }
        if let Some(frame) = page.browser.take_frame() {
            let since = page.ready.map_or_else(Instant::now, |(since, _)| since);
            page.ready = Some((since, frame));
        }
        let covers = |(since, frame): &(Instant, Frame)| {
            slot.shown.is_none() || !on || !is_empty(frame) || since.elapsed() > EMPTY_TIME
        };
        if let Some((_, frame)) = page.ready.take_if(|ready| covers(ready)) {
            update.frame = Some(frame);
            update.error = None;
            update.replaced = true;
            let old = slot.shown.replace(page);
            update.unused.extend(old.map(|old| old.browser));
        } else {
            slot.next = Some(page);
        }
        update
    }
}
