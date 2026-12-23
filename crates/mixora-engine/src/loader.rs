use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use mixora_core::{FrameRate, Graphic, InputId, Motion};
use mixora_media::{
    AudioFeed, BrowserSource, DesktopTarget, Frame, Guests, MediaError, PdfPainter, TitleItem,
    TitlePainter, VideoPlayer,
};
use mixora_render::Part;

#[derive(Debug)]
pub(crate) enum Request {
    Release(Box<Media>),
    Image(PathBuf),
    Video(PathBuf, Option<AudioFeed>),
    Sequence(PathBuf, FrameRate),
    Browser(String, u32, u32),
    Graphic(Graphic, u32, u32),
    Stream(String, Option<AudioFeed>),
    Camera(String),
    Desktop(DesktopTarget),
    AudioDevice(String, AudioFeed),
    Guest(Guests, String, Option<AudioFeed>),
}

#[derive(Debug)]
pub(crate) enum Media {
    Still(Frame),
    /// Also holds the number of pages.
    Page(Frame, usize),
    Title(Vec<Part>),
    Video(VideoPlayer),
    Browser(BrowserSource),
    Graphic(BrowserSource, Graphic),
}

pub(crate) type TitleParts = Vec<(Motion, Vec<TitleItem>)>;
/// Which input a job is for, and how often its source had changed by then.
type Job = (InputId, u32);
type TitleRequest = (Job, TitleParts, u32, u32);
type PageRequest = (Job, PathBuf, usize, u32, u32);
pub(crate) type Loaded = (InputId, Result<Media, MediaError>);
type Done = (Job, Result<Media, MediaError>);

/// Decodes media on a worker thread so the render loop never waits on disk.
#[derive(Debug)]
pub(crate) struct Loader {
    requests: Sender<(Job, Request)>,
    titles: Sender<TitleRequest>,
    pages: Sender<PageRequest>,
    results: Receiver<Done>,
    changes: HashMap<InputId, u32>,
    pending: usize,
}

impl Loader {
    pub(crate) fn new() -> Self {
        let (requests, jobs) = mpsc::channel::<(Job, Request)>();
        let (done, results) = mpsc::channel();
        let titles = title_thread(done.clone());
        let pages = page_thread(done.clone());
        thread::Builder::new()
            .name("mixora-loader".into())
            .spawn(move || {
                for (job, request) in jobs {
                    let media = match request {
                        Request::Release(media) => {
                            drop(media);
                            continue;
                        }
                        Request::Image(path) => mixora_media::load_image(&path).map(Media::Still),
                        Request::Video(path, audio) => {
                            VideoPlayer::open(&path, audio).map(Media::Video)
                        }
                        Request::Sequence(path, fps) => {
                            VideoPlayer::image_sequence(&path, fps.num, fps.den).map(Media::Video)
                        }
                        Request::Browser(url, width, height) => {
                            BrowserSource::open(&url, width, height).map(Media::Browser)
                        }
                        Request::Graphic(graphic, width, height) => {
                            BrowserSource::graphic(&graphic.page, &graphic.data, width, height)
                                .map(|browser| Media::Graphic(browser, graphic))
                        }
                        Request::Stream(url, audio) => {
                            // Connecting can take seconds, which other inputs must not wait for.
                            let done = done.clone();
                            thread::spawn(move || {
                                let media = VideoPlayer::stream(&url, audio).map(Media::Video);
                                let _ = done.send((job, media));
                            });
                            continue;
                        }
                        Request::Desktop(target) => {
                            // The system may first ask the user for permission.
                            let done = done.clone();
                            thread::spawn(move || {
                                let media = VideoPlayer::desktop(&target).map(Media::Video);
                                let _ = done.send((job, media));
                            });
                            continue;
                        }
                        Request::Camera(device) => VideoPlayer::camera(&device).map(Media::Video),
                        Request::AudioDevice(device, audio) => {
                            VideoPlayer::audio_device(&device, audio).map(Media::Video)
                        }
                        Request::Guest(guests, key, audio) => {
                            VideoPlayer::guest(&guests, &key, audio).map(Media::Video)
                        }
                    };
                    if done.send((job, media)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawning the loader thread");
        Self {
            requests,
            titles,
            pages,
            results,
            changes: HashMap::new(),
            pending: 0,
        }
    }

    pub(crate) fn release(&self, id: InputId, media: Media) {
        let _ = self
            .requests
            .send((self.job(id), Request::Release(Box::new(media))));
    }

    pub(crate) fn request(&mut self, id: InputId, request: Request) {
        self.requests
            .send((self.job(id), request))
            .expect("loader thread outlives the engine");
        self.pending += 1;
    }

    pub(crate) fn paint(&mut self, id: InputId, parts: TitleParts, width: u32, height: u32) {
        self.titles
            .send((self.job(id), parts, width, height))
            .expect("title thread outlives the engine");
        self.pending += 1;
    }

    pub(crate) fn page(&mut self, id: InputId, path: PathBuf, page: usize, size: (u32, u32)) {
        self.pages
            .send((self.job(id), path, page, size.0, size.1))
            .expect("page thread outlives the engine");
        self.pending += 1;
    }

    /// Throws away what is still being opened for `id`.
    pub(crate) fn forget(&mut self, id: InputId) {
        *self.changes.entry(id).or_default() += 1;
    }

    fn job(&self, id: InputId) -> Job {
        (id, self.changes.get(&id).copied().unwrap_or(0))
    }

    pub(crate) fn try_next(&mut self) -> Option<Loaded> {
        loop {
            let done = self.results.try_recv().ok()?;
            if let Some(loaded) = self.take(done) {
                return Some(loaded);
            }
        }
    }

    /// Blocks for the next result, or returns `None` when nothing is pending.
    pub(crate) fn next(&mut self) -> Option<Loaded> {
        while self.pending > 0 {
            let done = self
                .results
                .recv()
                .expect("loader thread outlives the engine");
            if let Some(loaded) = self.take(done) {
                return Some(loaded);
            }
        }
        None
    }

    fn take(&mut self, (job, result): Done) -> Option<Loaded> {
        self.pending -= 1;
        if job == self.job(job.0) {
            return Some((job.0, result));
        }
        if let Ok(media) = result {
            self.release(job.0, media);
        }
        None
    }
}

/// Titles have their own thread, so opening a slow file does not hold up a running clock.
fn title_thread(done: Sender<Done>) -> Sender<TitleRequest> {
    let (titles, jobs) = mpsc::channel::<TitleRequest>();
    thread::Builder::new()
        .name("mixora-titles".into())
        .spawn(move || {
            // Finding the installed fonts takes a moment, so only shows with titles do it.
            let mut painter = None;
            for (job, parts, width, height) in jobs {
                let painter = painter.get_or_insert_with(TitlePainter::new);
                let picture = paint(painter, parts, width, height);
                if done.send((job, picture)).is_err() {
                    break;
                }
            }
        })
        .expect("spawning the title thread");
    titles
}

/// Busy pages take a while to draw, which other inputs must not wait for.
fn page_thread(done: Sender<Done>) -> Sender<PageRequest> {
    let (pages, jobs) = mpsc::channel::<PageRequest>();
    thread::Builder::new()
        .name("mixora-pages".into())
        .spawn(move || {
            let mut painter = PdfPainter::default();
            for (job, path, page, width, height) in jobs {
                let page = painter.paint(&path, page, width, height);
                let page = page.map(|(frame, pages)| Media::Page(frame, pages));
                if done.send((job, page)).is_err() {
                    break;
                }
            }
        })
        .expect("spawning the page thread");
    pages
}

fn paint(
    painter: &mut TitlePainter,
    mut parts: TitleParts,
    width: u32,
    height: u32,
) -> Result<Media, MediaError> {
    if parts.iter().all(|(motion, _)| motion.is_default()) {
        let items = parts.pop().map_or_else(Vec::new, |(_, items)| items);
        return painter.paint(&items, width, height).map(Media::Still);
    }
    let mut pictures = Vec::new();
    for (motion, items) in parts {
        if let Some((frame, left, top)) = painter.paint(&items, width, height)?.trimmed() {
            pictures.push(Part {
                motion,
                left,
                top,
                width: frame.width,
                height: frame.height,
                rgba: frame.rgba,
            });
        }
    }
    Ok(Media::Title(pictures))
}
