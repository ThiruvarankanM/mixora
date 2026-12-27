use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::thread::JoinHandle;

use mixora_core::{Event, InputId, InputSource, Show, Title, file_name};

use crate::title_file;

/// A search stops after this many files, such as when someone picks a whole disk.
const MAX_SEARCHED: usize = 200_000;
pub(crate) const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
/// Files of a web page that can name other files.
const TEXTS: [&str; 7] = ["html", "htm", "css", "js", "mjs", "json", "svg"];
const MAX_TEXT: u64 = 8 * 1024 * 1024;

type Links = BTreeMap<PathBuf, PathBuf>;

#[derive(Debug)]
pub(crate) enum Done {
    Searched {
        links: Links,
        event: Event,
    },
    /// Nothing more to do than to tell.
    Told(Event),
    Opened {
        name: String,
        title: Title,
        path: PathBuf,
    },
}

/// Searches and copies media in the background.
#[derive(Debug, Default)]
pub(crate) struct Files {
    reads: Vec<JoinHandle<Done>>,
    saves: Vec<JoinHandle<Done>>,
}

impl Files {
    pub fn search(&mut self, show: Show, folder: Option<PathBuf>) {
        let worker = std::thread::spawn(move || search(&show, folder.as_deref()));
        self.reads.push(worker);
    }

    pub fn bundle(&mut self, show: Show, folder: PathBuf) {
        let worker = std::thread::spawn(move || {
            Done::Told(match bundle(&show, &folder) {
                Ok(missing) => Event::BundleSaved { folder, missing },
                Err(e) => Event::BundleFailed {
                    folder,
                    error: e.to_string(),
                },
            })
        });
        self.saves.push(worker);
    }

    pub fn save_title(&mut self, input: InputId, name: String, title: Title, path: PathBuf) {
        let worker = std::thread::spawn(move || {
            Done::Told(match title_file::save(name, title, &path) {
                Ok(missing) => Event::TitleSaved {
                    input,
                    path,
                    missing,
                },
                Err(e) => Event::TitleFileFailed {
                    path,
                    error: e.to_string(),
                },
            })
        });
        self.saves.push(worker);
    }

    pub fn open_title(&mut self, path: PathBuf) {
        let worker = std::thread::spawn(move || match title_file::open(&path) {
            Ok((name, title)) => Done::Opened { name, title, path },
            Err(e) => Done::Told(Event::TitleFileFailed {
                path,
                error: e.to_string(),
            }),
        });
        self.reads.push(worker);
    }

    /// `wait` waits for what is being saved, not for what is being read.
    pub fn finished(&mut self, wait: bool) -> Vec<Done> {
        let reads = self.reads.extract_if(.., |worker| worker.is_finished());
        let saves = self
            .saves
            .extract_if(.., |worker| wait || worker.is_finished());
        reads
            .chain(saves)
            .filter_map(|worker| worker.join().ok())
            .collect()
    }
}

pub(crate) fn has_field(path: &Path) -> bool {
    path.to_string_lossy().contains('{')
}

pub(crate) fn has_extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| allowed.contains(&e.to_lowercase().as_str()))
}

fn search(show: &Show, folder: Option<&Path>) -> Done {
    let mut missing = show.files();
    missing.retain(|file| !has_field(file) && !file.exists());
    let (mut links, mut error) = (Links::new(), None);
    if let Some(folder) = folder.filter(|_| !missing.is_empty()) {
        match look(folder, &missing) {
            Ok(found) => links = found,
            Err(e) => error = Some(e.to_string()),
        }
        missing.retain(|file| !links.contains_key(file));
    }
    let found = links.len();
    let event = Event::FilesSearched {
        found,
        missing,
        error,
    };
    Done::Searched { links, event }
}

/// How many folders above two files with the same name are called the same.
fn alike(a: &Path, b: &Path) -> usize {
    let parts = |path: &Path| {
        let text = path.to_string_lossy().to_lowercase();
        let parts = text.split(['/', '\\']).map(str::to_owned);
        parts.collect::<Vec<_>>()
    };
    let (a, b) = (parts(a), parts(b));
    let pairs = a.iter().rev().zip(b.iter().rev());
    pairs.take_while(|(a, b)| a == b).count()
}

fn look(folder: &Path, missing: &[PathBuf]) -> io::Result<Links> {
    let mut wanted: HashMap<String, Vec<&PathBuf>> = HashMap::new();
    for file in missing {
        let name = file_name(file).to_lowercase();
        wanted.entry(name).or_default().push(file);
    }
    let mut links = Links::new();
    // Nearest folders first, so of two files that fit as well the one less deep is used.
    let mut folders = VecDeque::from([std::path::absolute(folder)?]);
    let mut seen = 0;
    let mut first = true;
    while let Some(folder) = folders.pop_front() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if first => return Err(e),
            Err(_) => continue,
        };
        first = false;
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_SEARCHED {
                return Ok(links);
            }
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push_back(path);
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            for file in wanted.get(&name).into_iter().flatten() {
                let better = links
                    .get(*file)
                    .is_none_or(|other| alike(file, &path) > alike(file, other));
                if better && path.is_file() {
                    links.insert((*file).clone(), path.clone());
                }
            }
        }
    }
    Ok(links)
}

/// Copies files into the media folder of a bundle.
struct Media {
    folder: PathBuf,
    /// In small letters, because some systems see no difference.
    names: HashSet<String>,
    links: Links,
    missing: Vec<PathBuf>,
}

/// Saves the show and its media in a new folder. Returns the files that could not be included.
fn bundle(show: &Show, folder: &Path) -> io::Result<Vec<PathBuf>> {
    let folder = std::path::absolute(folder)?;
    match std::fs::create_dir(&folder) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if std::fs::read_dir(&folder)?.next().is_some() {
                let error = "there is already something in this folder";
                return Err(io::Error::new(e.kind(), error));
            }
        }
        result => result?,
    }
    let mut media = Media {
        folder: folder.join("media"),
        names: HashSet::new(),
        links: Links::new(),
        missing: Vec::new(),
    };
    std::fs::create_dir(&media.folder)?;
    let (mut pages, mut sequences) = (HashSet::new(), HashSet::new());
    for input in show.inputs() {
        match &input.source {
            InputSource::Graphic { graphic } => {
                pages.insert(PathBuf::from(&graphic.page));
            }
            InputSource::ImageSequence { path, .. } => {
                sequences.insert(path.clone());
            }
            _ => {}
        }
    }
    for file in show.files() {
        if has_field(&file) {
            media.pictures(file)?;
        } else if !file.is_file() {
            media.missing.push(file);
        } else if sequences.contains(&file) {
            media.sequence(file)?;
        } else if pages.contains(&file) || has_extension(&file, &["html", "htm"]) {
            media.page(file)?;
        } else {
            let to = media.free(&file_name(&file));
            std::fs::copy(&file, &to)?;
            media.links.insert(file, to);
        }
    }
    // Last, so a folder with a show in it is complete.
    let show = show.with_files(&media.links).for_folder(&folder);
    let text = show.to_show_file();
    std::fs::write(folder.join("show.json"), text)?;
    Ok(media.missing)
}

impl Media {
    /// A path in the media folder that is not used yet.
    fn free(&mut self, name: &str) -> PathBuf {
        let path = Path::new(name);
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let end = path
            .extension()
            .map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        let mut free = name.to_owned();
        let mut number = 2;
        while !self.names.insert(free.to_lowercase()) {
            free = format!("{stem} {number}{end}");
            number += 1;
        }
        self.folder.join(free)
    }

    /// A new folder for the files that belong to `file`.
    fn folder_for(&mut self, file: &Path) -> io::Result<PathBuf> {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let folder = self.free(&name);
        std::fs::create_dir(&folder)?;
        Ok(folder)
    }

    /// Every still with the same name but for its number.
    fn sequence(&mut self, first: PathBuf) -> io::Result<()> {
        let split = |path: &Path| {
            let name = file_name(path);
            let stem = Path::new(&name).file_stem()?.to_str()?.to_owned();
            let start = stem
                .trim_end_matches(|c: char| c.is_ascii_digit())
                .to_owned();
            let end = name[stem.len()..].to_owned();
            (start.len() < stem.len()).then_some((start, end))
        };
        let (Some(from), wanted) = (first.parent(), split(&first)) else {
            return Ok(());
        };
        let folder = self.folder_for(&first)?;
        for entry in std::fs::read_dir(from)? {
            let path = entry?.path();
            if path == first || (wanted.is_some() && split(&path) == wanted && path.is_file()) {
                std::fs::copy(&path, folder.join(path.file_name().unwrap_or_default()))?;
            }
        }
        let to = folder.join(first.file_name().unwrap_or_default());
        self.links.insert(first, to);
        Ok(())
    }

    /// A web page with the files in its folder that it names, and the ones those name.
    fn page(&mut self, page: PathBuf) -> io::Result<()> {
        let Some(from) = page.parent() else {
            return Ok(());
        };
        let folder = self.folder_for(&page)?;
        let name = PathBuf::from(page.file_name().unwrap_or_default());
        let mut waiting = vec![name.clone()];
        let mut seen = HashSet::from([name.clone()]);
        while let Some(file) = waiting.pop() {
            let source = from.join(&file);
            let to = folder.join(&file);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&source, to)?;
            if !has_extension(&file, &TEXTS) || source.metadata()?.len() > MAX_TEXT {
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&source)?).into_owned();
            for named in names_in(&text) {
                let named = named.replace("%20", " ");
                // Styles name files from their own folder, scripts from the page's.
                for base in [file.parent().unwrap_or(Path::new("")), Path::new("")] {
                    if let Some(next) = inside(&base.join(&named))
                        && from.join(&next).is_file()
                        && seen.insert(next.clone())
                    {
                        waiting.push(next);
                    }
                }
            }
        }
        self.links.insert(page, folder.join(name));
        Ok(())
    }

    /// The pictures a title picks from by a data field, such as `logos/{Team}.png`.
    fn pictures(&mut self, file: PathBuf) -> io::Result<()> {
        let folder = file.parent().filter(|folder| !has_field(folder));
        let entries = folder.map(std::fs::read_dir).and_then(Result::ok);
        let (Some(folder), Some(entries)) = (folder, entries) else {
            self.missing.push(file);
            return Ok(());
        };
        let to = self.folder_for(folder)?;
        for entry in entries {
            let path = entry?.path();
            if has_extension(&path, &PICTURES) && path.is_file() {
                std::fs::copy(&path, to.join(path.file_name().unwrap_or_default()))?;
            }
        }
        let to = to.join(file.file_name().unwrap_or_default());
        self.links.insert(file, to);
        Ok(())
    }
}

/// Everything in a page, style or script that could be the name of a file.
fn names_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(['"', '\'', '`', '(', ')', '\n'])
        .map(|part| part.split(['?', '#']).next().unwrap_or("").trim())
        .filter(|part| !part.is_empty() && part.len() < 256 && !part.contains("://"))
}

/// The path without `.` and `..`, or none if it leaves the folder.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => plain.push(name),
            Component::CurDir => {}
            Component::ParentDir if plain.pop() => {}
            _ => return None,
        }
    }
    Some(plain)
}
