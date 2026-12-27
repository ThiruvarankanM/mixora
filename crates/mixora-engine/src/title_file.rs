use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mixora_core::{Title, TitleItem, file_name};
use serde::{Deserialize, Serialize};

use crate::files::{PICTURES, has_extension, has_field};

const FORMAT: &str = "mixora-title";
const VERSION: u32 = 1;
/// Refused in file names by at least one system.
const RESERVED: &str = r#"<>:"/\|?*"#;
const MAX_SIZE: u64 = 64 * 1024 * 1024;

/// What every version of the file starts with.
#[derive(Debug, Serialize, Deserialize)]
struct Header {
    format: String,
    version: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct TitleFile {
    #[serde(flatten)]
    header: Header,
    name: String,
    title: Title,
    /// Base64 by file name.
    #[serde(default)]
    pictures: BTreeMap<String, String>,
}

fn error(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

fn pictures_of(title: &mut Title) -> impl Iterator<Item = &mut PathBuf> {
    let paths = title.items.iter_mut().filter_map(|item| match item {
        TitleItem::Image { path, .. } => Some(path),
        _ => None,
    });
    paths.filter(|path| !path.as_os_str().is_empty())
}

/// Returns the pictures that could not be included.
pub(crate) fn save(name: String, mut title: Title, path: &Path) -> io::Result<Vec<PathBuf>> {
    let (mut names, mut missing) = (BTreeMap::<PathBuf, String>::new(), Vec::new());
    let mut pictures = BTreeMap::new();
    let mut size = 0;
    for picture in pictures_of(&mut title) {
        if !names.contains_key(picture) {
            let plain = file_name(picture)
                .trim_start_matches('.')
                .replace(|c: char| c.is_control() || RESERVED.contains(c), "_");
            let (mut name, mut number) = (plain.clone(), 2);
            while names.values().any(|n| n.eq_ignore_ascii_case(&name)) {
                name = format!("{number} {plain}");
                number += 1;
            }
            if !has_field(picture) && has_extension(picture, &PICTURES) && picture.is_file() {
                size += picture.metadata()?.len();
                if size > MAX_SIZE / 2 {
                    return Err(error("its pictures are too large"));
                }
                pictures.insert(name.clone(), STANDARD.encode(std::fs::read(&*picture)?));
            } else {
                missing.push(picture.clone());
            }
            names.insert(picture.clone(), name);
        }
        *picture = names[picture].clone().into();
    }
    let header = Header {
        format: FORMAT.into(),
        version: VERSION,
    };
    let file = TitleFile {
        header,
        name,
        title,
        pictures,
    };
    let text = serde_json::to_string_pretty(&file)?;
    // The old file stays whole if the disk is full.
    let part = path.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::rename(&part, path)?;
    Ok(missing)
}

/// Reads a title and puts its pictures in a folder beside the file.
pub(crate) fn open(path: &Path) -> io::Result<(String, Title)> {
    let path = std::path::absolute(path)?;
    if path.metadata()?.len() > MAX_SIZE {
        return Err(error("the file is too large"));
    }
    let text = std::fs::read_to_string(&path)?;
    let header = serde_json::from_str::<Header>(&text).ok();
    let header = header.filter(|h| h.format == FORMAT);
    let header = header.ok_or_else(|| error("this is not a Mixora title"))?;
    if header.version > VERSION {
        return Err(error("it was made with a newer Mixora"));
    }
    let file: TitleFile = serde_json::from_str(&text)?;
    let mut pictures = BTreeMap::new();
    for (name, data) in &file.pictures {
        // Someone else made the file: it may only add pictures to its own folder.
        let plain = !name.starts_with('.')
            && !name.contains(|c: char| c.is_control() || RESERVED.contains(c));
        if !plain || !has_extension(Path::new(name), &PICTURES) {
            return Err(error("it holds a file that is not a picture"));
        }
        let data = STANDARD.decode(data).map_err(io::Error::other)?;
        pictures.insert(name.as_str(), data);
    }
    let folder = unpack(&path, &pictures)?;
    let mut title = file.title;
    for picture in pictures_of(&mut title) {
        // Never a path of the computer it came from, or one it made up.
        let name = file_name(picture);
        *picture = if pictures.contains_key(name.as_str()) {
            folder.join(name)
        } else {
            name.into()
        };
    }
    Ok((file.name, title))
}

/// The folder with exactly these pictures; one that is there already is used again.
fn unpack(path: &Path, pictures: &BTreeMap<&str, Vec<u8>>) -> io::Result<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut number = 1;
    let folder = loop {
        let end = if number == 1 {
            String::new()
        } else {
            format!(" {number}")
        };
        let folder = path.with_file_name(format!("{stem} pictures{end}"));
        let fits = pictures.iter().all(|(name, data)| {
            let there = folder.join(name);
            !there.exists() || std::fs::read(there).is_ok_and(|old| old == *data)
        });
        if fits {
            break folder;
        }
        number += 1;
    };
    if !pictures.is_empty() {
        std::fs::create_dir_all(&folder)?;
    }
    for (name, data) in pictures {
        let to = folder.join(name);
        if !to.exists() {
            std::fs::write(to, data)?;
        }
    }
    Ok(folder)
}
