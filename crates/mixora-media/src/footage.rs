use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::{Frame, MediaError};

/// Where one picture is in the file of its camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    frame: u64,
    offset: u64,
    length: u32,
}

impl Entry {
    const SIZE: usize = 20;

    fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        bytes[..8].copy_from_slice(&self.frame.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.offset.to_le_bytes());
        bytes[16..].copy_from_slice(&self.length.to_le_bytes());
        bytes
    }
}

/// The recorded pictures of one camera, which can be read while more are added.
#[derive(Debug, Clone)]
pub struct Footage {
    path: Arc<PathBuf>,
    entries: Arc<Mutex<Vec<Entry>>>,
}

/// Adds pictures to the footage of one camera.
#[derive(Debug)]
pub struct FootageWriter {
    footage: Footage,
    pictures: File,
    index: File,
    end: u64,
}

impl Footage {
    /// Starts the files of a camera, counted from one. Refuses a folder that already has them.
    pub fn create(folder: &Path, camera: usize) -> Result<FootageWriter, MediaError> {
        let new = |path: &Path| {
            let file = OpenOptions::new().write(true).create_new(true).open(path);
            file.map_err(|source| MediaError::Io {
                path: path.to_owned(),
                source,
            })
        };
        fs::create_dir_all(folder).map_err(|source| MediaError::Io {
            path: folder.to_owned(),
            source,
        })?;
        let path = folder.join(format!("camera-{camera}.mjpeg"));
        Ok(FootageWriter {
            pictures: new(&path)?,
            index: new(&path.with_extension("index"))?,
            footage: Self {
                path: Arc::new(path),
                entries: Arc::default(),
            },
            end: 0,
        })
    }

    /// Whether the camera has come as far as `frame`.
    #[cfg(feature = "gstreamer")]
    fn reaches(&self, frame: u64) -> bool {
        let entries = lock(&self.entries);
        entries.last().is_some_and(|entry| entry.frame >= frame)
    }

    /// The last picture that was taken at or before `frame`.
    fn find(&self, frame: u64) -> Option<Entry> {
        let entries = lock(&self.entries);
        let after = entries.partition_point(|entry| entry.frame <= frame);
        entries.get(after.checked_sub(1)?).copied()
    }
}

impl FootageWriter {
    pub fn footage(&self) -> Footage {
        self.footage.clone()
    }

    pub fn add(&mut self, frame: u64, jpeg: &[u8]) -> io::Result<()> {
        let length = u32::try_from(jpeg.len()).map_err(io::Error::other)?;
        let entry = Entry {
            frame,
            offset: self.end,
            length,
        };
        self.pictures.write_all(jpeg)?;
        self.index.write_all(&entry.to_bytes())?;
        self.end += u64::from(length);
        lock(&self.footage.entries).push(entry);
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Wanted {
    /// One for each angle, in order; none is black.
    angles: Vec<Option<Footage>>,
    frame: u64,
    asked: bool,
    closed: bool,
}

#[derive(Debug, Default)]
struct Shared {
    wanted: Mutex<Wanted>,
    changed: Condvar,
    ready: Mutex<Option<Result<Frame, String>>>,
}

/// Shows any picture of the footage, with up to four cameras side by side.
#[derive(Debug)]
pub struct FootagePlayer {
    shared: Arc<Shared>,
}

impl FootagePlayer {
    /// `width` and `height` are of the whole picture.
    pub fn new(width: u32, height: u32) -> Self {
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        thread::spawn(move || work(&theirs, width, height));
        Self { shared }
    }

    /// Asks for a picture. An older request that was not answered yet is forgotten.
    pub fn show(&self, angles: Vec<Option<Footage>>, frame: u64) {
        let mut wanted = lock(&self.shared.wanted);
        wanted.angles = angles;
        wanted.frame = frame;
        wanted.asked = true;
        self.shared.changed.notify_one();
    }

    /// The newest picture, once, or why it could not be read.
    pub fn picture(&self) -> Option<Result<Frame, String>> {
        lock(&self.shared.ready).take()
    }
}

impl Drop for FootagePlayer {
    fn drop(&mut self) {
        lock(&self.shared.wanted).closed = true;
        self.shared.changed.notify_one();
    }
}

pub(crate) type Shot = Option<(Arc<PathBuf>, Entry)>;

pub(crate) fn find(angles: &[Option<Footage>], frame: u64) -> Vec<Shot> {
    let find = |angle: &Option<Footage>| {
        let footage = angle.as_ref()?;
        Some((footage.path.clone(), footage.find(frame)?))
    };
    angles.iter().map(find).collect()
}

/// Whether every camera has come as far as `frame`.
#[cfg(feature = "gstreamer")]
pub(crate) fn have(angles: &[Option<Footage>], frame: u64) -> bool {
    angles
        .iter()
        .flatten()
        .all(|footage| footage.reaches(frame))
}

fn work(shared: &Shared, width: u32, height: u32) {
    let mut shown: Option<Vec<Shot>> = None;
    loop {
        let shots: Vec<Shot> = {
            let wanted = lock(&shared.wanted);
            let mut wanted = shared
                .changed
                .wait_while(wanted, |wanted| !wanted.asked && !wanted.closed)
                .unwrap_or_else(PoisonError::into_inner);
            if wanted.closed {
                return;
            }
            wanted.asked = false;
            find(&wanted.angles, wanted.frame)
        };
        if shown.as_ref() != Some(&shots) {
            let picture = compose(&shots, width, height);
            shown = picture.is_ok().then_some(shots);
            *lock(&shared.ready) = Some(picture);
        }
    }
}

pub(crate) fn compose(shots: &[Shot], width: u32, height: u32) -> Result<Frame, String> {
    let pictures: Vec<Result<Option<Frame>, String>> = thread::scope(|scope| {
        let read = |shot| scope.spawn(move || Option::as_ref(shot).map(read).transpose());
        let readers: Vec<_> = shots.iter().map(read).collect();
        let done = readers.into_iter().map(|reader| {
            let failed = |_| Err("a picture could not be decoded".to_owned());
            reader.join().unwrap_or_else(failed)
        });
        done.collect()
    });
    let mut pictures = pictures.into_iter().collect::<Result<Vec<_>, _>>()?;
    if let [only] = pictures.as_mut_slice()
        && let Some(picture) = only.take()
    {
        return Ok(picture);
    }
    let mut whole = Frame {
        width,
        height,
        rgba: [0, 0, 0, 255].repeat(width as usize * height as usize),
    };
    let (half_width, half_height) = (width / 2, height / 2);
    // Two cameras sit in the middle, more of them in two rows.
    let top = if pictures.len() > 2 {
        0
    } else {
        half_height / 2
    };
    for (place, picture) in (0..).zip(&pictures) {
        if let Some(picture) = picture {
            let x = place % 2 * half_width;
            let y = top + place / 2 * half_height;
            draw(&mut whole, picture, (x, y), (half_width, half_height));
        }
    }
    Ok(whole)
}

fn read((path, entry): &(Arc<PathBuf>, Entry)) -> Result<Frame, String> {
    let bytes = || -> io::Result<Vec<u8>> {
        let mut file = File::open(path.as_path())?;
        file.seek(SeekFrom::Start(entry.offset))?;
        let mut bytes = vec![0; entry.length as usize];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = bytes().map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
        .map_err(|e| format!("cannot decode {}: {e}", path.display()))?
        .into_rgba8();
    Ok(Frame {
        width: picture.width(),
        height: picture.height(),
        rgba: picture.into_raw(),
    })
}

/// Scales a picture into a part of another. Each pixel is the average of the four under it.
fn draw(whole: &mut Frame, picture: &Frame, (left, top): (u32, u32), (width, height): (u32, u32)) {
    let near = |at: u32, from: u32, to: u32| {
        let first = (at * from / to) as usize;
        (first * 4, (first + 1).min(from as usize - 1) * 4)
    };
    let columns: Vec<_> = (0..width).map(|x| near(x, picture.width, width)).collect();
    let row = picture.width as usize * 4;
    for y in 0..height {
        let (first, second) = near(y, picture.height, height);
        let first = &picture.rgba[first / 4 * row..][..row];
        let second = &picture.rgba[second / 4 * row..][..row];
        let start = ((top + y) as usize * whole.width as usize + left as usize) * 4;
        let line = &mut whole.rgba[start..][..width as usize * 4];
        for (pixel, &(a, b)) in line.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            for channel in 0..4 {
                let sum = [
                    first[a + channel],
                    first[b + channel],
                    second[a + channel],
                    second[b + channel],
                ];
                let sum: u16 = sum.into_iter().map(u16::from).sum();
                pixel[channel] = u8::try_from(sum / 4).unwrap_or(u8::MAX);
            }
        }
    }
}

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
