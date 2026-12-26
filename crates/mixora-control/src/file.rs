//! Reading and writing show files.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use mixora_core::Show;

pub fn read(path: &Path) -> Result<Show, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut show = Show::from_show_file(&text).map_err(|e| e.to_string())?;
    show.use_folder(&folder(path).map_err(|e| e.to_string())?);
    Ok(show)
}

pub fn write(path: &Path, show: &Show) -> io::Result<()> {
    let show = show.for_folder(&folder(path)?);
    replace(path, show.to_show_file().as_bytes())
}

fn folder(file: &Path) -> io::Result<PathBuf> {
    let file = std::path::absolute(file)?;
    Ok(file.parent().unwrap_or(&file).to_path_buf())
}

/// Replaces the file in one step, so a crash or a full disk leaves the previous save intact.
pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    // Save through a symlink instead of replacing it.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let written = File::create(&temporary)
        .and_then(|mut file| {
            if let Ok(existing) = fs::metadata(&path) {
                file.set_permissions(existing.permissions())?;
            }
            file.write_all(content)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, &path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use mixora_core::{Action, InputSource, VideoFormat};

    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("mixora-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        folder
    }

    #[test]
    fn saving_twice_gives_the_same_file_and_leaves_nothing_else() {
        let folder = folder("save");
        let path = folder.join("show.json");
        let show = Show::new(VideoFormat::default()).unwrap();
        write(&path, &show).unwrap();
        let first = fs::read(&path).unwrap();
        write(&path, &read(&path).unwrap()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), first);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_show_and_its_media_can_move_together() {
        let old = folder("together");
        let new = folder("moved-together");
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for path in [old.join("clips/a.png"), new.join("b.png")] {
            let source = InputSource::Image { path };
            let name = "Still".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        write(&old.join("show.json"), &show).unwrap();
        assert_eq!(read(&old.join("show.json")).unwrap(), show);
        fs::rename(old.join("show.json"), new.join("show.json")).unwrap();
        let files = read(&new.join("show.json")).unwrap().files();
        assert_eq!(files, [new.join("clips/a.png"), new.join("b.png")]);
        for folder in [old, new] {
            fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn a_failed_save_keeps_the_previous_show() {
        let folder = folder("failed-save");
        let path = folder.join("show.json");
        let show = Show::new(VideoFormat::default()).unwrap();
        write(&path, &show).unwrap();
        fs::create_dir(folder.join(".show.json.tmp")).unwrap();
        assert!(write(&path, &show).is_err());
        assert_eq!(read(&path).unwrap(), show);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn broken_references_are_refused() {
        let folder = folder("broken");
        let path = folder.join("show.json");
        let text = Show::new(VideoFormat::default()).unwrap().to_show_file();
        fs::write(&path, text.replace("\"program\": null", "\"program\": 7")).unwrap();
        assert!(read(&path).unwrap_err().contains("not defined"));
        fs::remove_dir_all(folder).unwrap();
    }
}
