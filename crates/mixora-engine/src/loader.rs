use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use mixora_core::{FrameRate, InputId};
use mixora_media::{
    AudioFeed, BrowserSource, Frame, MediaError, TitleItem, TitlePainter, VideoPlayer,
};

#[derive(Debug)]
pub(crate) enum Request {
    Release(Box<Media>),
    Image(PathBuf),
    Video(PathBuf, Option<AudioFeed>),
    Sequence(PathBuf, FrameRate),
    Browser(String, u32, u32),
    Stream(String, Option<AudioFeed>),
    Camera(String),
    AudioDevice(String, AudioFeed),
}

#[derive(Debug)]
pub(crate) enum Media {
    Still(Frame),
    Video(VideoPlayer),
    Browser(BrowserSource),
}

type TitleRequest = (InputId, Vec<TitleItem>, u32, u32);
pub(crate) type Loaded = (InputId, Result<Media, MediaError>);

/// Decodes media on a worker thread so the render loop never waits on disk.
#[derive(Debug)]
pub(crate) struct Loader {
    requests: Sender<(InputId, Request)>,
    titles: Sender<TitleRequest>,
    results: Receiver<Loaded>,
    pending: usize,
}

impl Loader {
    pub(crate) fn new() -> Self {
        let (requests, jobs) = mpsc::channel::<(InputId, Request)>();
        let (done, results) = mpsc::channel();
        let titles = title_thread(done.clone());
        thread::Builder::new()
            .name("mixora-loader".into())
            .spawn(move || {
                for (id, request) in jobs {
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
                        Request::Stream(url, audio) => {
                            // Connecting can take seconds, which other inputs must not wait for.
                            let done = done.clone();
                            thread::spawn(move || {
                                let media = VideoPlayer::stream(&url, audio).map(Media::Video);
                                let _ = done.send((id, media));
                            });
                            continue;
                        }
                        Request::Camera(device) => VideoPlayer::camera(&device).map(Media::Video),
                        Request::AudioDevice(device, audio) => {
                            VideoPlayer::audio_device(&device, audio).map(Media::Video)
                        }
                    };
                    if done.send((id, media)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawning the loader thread");
        Self {
            requests,
            titles,
            results,
            pending: 0,
        }
    }

    pub(crate) fn release(&self, id: InputId, media: Media) {
        let _ = self.requests.send((id, Request::Release(Box::new(media))));
    }

    pub(crate) fn request(&mut self, id: InputId, request: Request) {
        self.requests
            .send((id, request))
            .expect("loader thread outlives the engine");
        self.pending += 1;
    }

    pub(crate) fn paint(&mut self, id: InputId, items: Vec<TitleItem>, width: u32, height: u32) {
        self.titles
            .send((id, items, width, height))
            .expect("title thread outlives the engine");
        self.pending += 1;
    }

    pub(crate) fn try_next(&mut self) -> Option<Loaded> {
        let loaded = self.results.try_recv().ok()?;
        self.pending -= 1;
        Some(loaded)
    }

    /// Blocks for the next result, or returns `None` when nothing is pending.
    pub(crate) fn next(&mut self) -> Option<Loaded> {
        if self.pending == 0 {
            return None;
        }
        let loaded = self
            .results
            .recv()
            .expect("loader thread outlives the engine");
        self.pending -= 1;
        Some(loaded)
    }
}

/// Titles have their own thread, so opening a slow file does not hold up a running clock.
fn title_thread(done: Sender<Loaded>) -> Sender<TitleRequest> {
    let (titles, jobs) = mpsc::channel::<TitleRequest>();
    thread::Builder::new()
        .name("mixora-titles".into())
        .spawn(move || {
            // Finding the installed fonts takes a moment, so only shows with titles do it.
            let mut painter = None;
            for (id, items, width, height) in jobs {
                let painter = painter.get_or_insert_with(TitlePainter::new);
                let picture = Media::Still(painter.paint(&items, width, height));
                if done.send((id, Ok(picture))).is_err() {
                    break;
                }
            }
        })
        .expect("spawning the title thread");
    titles
}
