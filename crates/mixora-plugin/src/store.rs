use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::{About, FILE, Plugin, PluginError, read_all};

const MAX_PACKAGE: u64 = 100 * 1024 * 1024;
const MAX_UNPACKED: u64 = 500 * 1024 * 1024;
const MAX_FILES: usize = 2000;
const TIMEOUT: Duration = Duration::from_mins(2);

/// Plugins are changed one at a time.
static TURN: Mutex<()> = Mutex::new(());

/// A folder that is gone in the end, whatever happens.
struct Scratch(PathBuf);

impl Scratch {
    fn new(folder: &Path, name: &str) -> std::io::Result<Self> {
        let scratch = folder.join(format!(".{name}-{}", std::process::id()));
        if scratch.exists() {
            std::fs::remove_dir_all(&scratch)?;
        }
        std::fs::create_dir_all(&scratch)?;
        Ok(Self(scratch))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn package(error: &str) -> PluginError {
    PluginError::Package(error.to_owned())
}

/// Installs the plugin in a zip file, from this computer or a web address. It takes the place of
/// one with the same id.
pub fn install(folder: &Path, from: &str) -> Result<About, PluginError> {
    let from = from.trim();
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let fresh = Scratch::new(folder, "new")?;
    let plugin = if from.contains("://") {
        unpack(Cursor::new(download(from)?), &fresh.0)?
    } else {
        unpack(std::fs::File::open(from)?, &fresh.0)?
    };
    put(folder, &plugin)?;
    Ok(plugin.about)
}

/// Gets the newest version of a plugin. `None` if it is there already.
pub fn update(folder: &Path, id: &str) -> Result<Option<About>, PluginError> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let now = find(folder, id).ok_or(PluginError::Unknown)?;
    let address = now.about.update.as_ref();
    let address = address.ok_or_else(|| package("it does not say where updates are"))?;
    let fresh = Scratch::new(folder, "new")?;
    let new = unpack(Cursor::new(download(address)?), &fresh.0)?;
    if new.about.id != now.about.id {
        return Err(package("there is another plugin at its address"));
    }
    if new.about.version == now.about.version {
        return Ok(None);
    }
    put(folder, &new)?;
    Ok(Some(new.about))
}

/// Deletes a plugin, named by its id, or by its folder if it cannot be used.
pub fn remove(folder: &Path, name: &str) -> Result<(), PluginError> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let (_, broken) = read_all(folder);
    let place = match find(folder, name) {
        Some(plugin) => plugin.folder,
        None if broken.iter().any(|(folder, _)| folder == name) => folder.join(name),
        None => return Err(PluginError::Unknown),
    };
    let old = Scratch::new(folder, "old")?;
    // All or nothing: a file in use would stop a deletion halfway.
    std::fs::rename(place, old.0.join("plugin"))?;
    Ok(())
}

fn find(folder: &Path, id: &str) -> Option<Plugin> {
    let (plugins, _) = read_all(folder);
    plugins.into_iter().find(|plugin| plugin.about.id == id)
}

fn put(folder: &Path, new: &Plugin) -> Result<(), PluginError> {
    let Some(now) = find(folder, &new.about.id) else {
        let place = folder.join(&new.about.id);
        if place.symlink_metadata().is_ok() {
            let id = &new.about.id;
            return Err(package(&format!("the folder {id} is in its way")));
        }
        return Ok(std::fs::rename(&new.folder, place)?);
    };
    let old = Scratch::new(folder, "old")?;
    let kept = old.0.join("plugin");
    std::fs::rename(&now.folder, &kept)?;
    if let Err(error) = std::fs::rename(&new.folder, &now.folder) {
        if std::fs::rename(&kept, &now.folder).is_err() {
            // Better a leftover folder than a lost plugin.
            std::mem::forget(old);
        }
        return Err(error.into());
    }
    Ok(())
}

/// Only addresses that nobody on the way can change, or on this computer.
pub(crate) fn is_safe(address: &str) -> bool {
    address.starts_with("https://") || is_local(address)
}

fn is_local(address: &str) -> bool {
    let host = address.strip_prefix("http://").unwrap_or_default();
    let host = host.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = host.split_once(':').unwrap_or((host, ""));
    ["127.0.0.1", "localhost"].contains(&host) && port.bytes().all(|b| b.is_ascii_digit())
}

fn download(address: &str) -> Result<Vec<u8>, PluginError> {
    if !is_safe(address) {
        return Err(package("its address has to start with https://"));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .https_only(!is_local(address))
        .user_agent("mixora")
        .build()
        .into();
    let fail = |error: ureq::Error| PluginError::Download(error.to_string());
    let mut answer = agent.get(address).call().map_err(fail)?;
    let body = answer.body_mut().with_config().limit(MAX_PACKAGE);
    body.read_to_vec().map_err(fail)
}

/// Unpacks and checks a plugin that is at the top of the zip file or in its only folder.
fn unpack(file: impl Read + Seek, to: &Path) -> Result<Plugin, PluginError> {
    let broken = |_| package("this is not a zip file, or it is damaged");
    let mut zip = zip::ZipArchive::new(file).map_err(broken)?;
    if zip.len() > MAX_FILES {
        return Err(package("it has too many files"));
    }
    let mut left = MAX_UNPACKED;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(broken)?;
        let name = file.enclosed_name();
        let name = name.filter(|_| !file.is_symlink());
        let name = name.ok_or_else(|| package("it has a file outside its folder"))?;
        // macOS adds this one.
        if file.is_dir() || name.starts_with("__MACOSX") {
            continue;
        }
        let path = to.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create_new(path)?;
        let size = std::io::copy(&mut (&mut file).take(left + 1), &mut out)?;
        left = left
            .checked_sub(size)
            .ok_or_else(|| package("it is too large"))?;
    }
    if to.join(FILE).is_file() {
        return Plugin::read(to);
    }
    let folders = std::fs::read_dir(to)?.flatten().map(|entry| entry.path());
    let mut plugins = folders.filter(|folder| folder.join(FILE).is_file());
    match (plugins.next(), plugins.next()) {
        (Some(folder), None) => Plugin::read(&folder),
        (Some(_), Some(_)) => Err(package("it has more than one plugin")),
        _ => Err(package("it has no plugin.json")),
    }
}
