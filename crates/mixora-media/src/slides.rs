use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs, io, thread};

use crate::MediaError;
use crate::browser::find_program;

const EXTENSIONS: &[&str] = &["pptx", "ppsx", "ppt", "pps", "odp"];
const PATIENCE: Duration = Duration::from_mins(3);

/// Whether `path` holds slides that must become a PDF before they can be drawn.
pub fn is_presentation(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// A presentation as a PDF, which `LibreOffice` makes again only when the file has changed.
#[derive(Debug)]
pub struct Slides {
    path: PathBuf,
    folder: PathBuf,
    made: Option<(SystemTime, PathBuf)>,
}

impl Slides {
    pub fn new(path: PathBuf) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("mixora-slides-{}-{number}", std::process::id());
        Self {
            path,
            folder: env::temp_dir().join(name),
            made: None,
        }
    }

    /// Takes seconds the first time.
    pub fn pdf(&mut self) -> Result<PathBuf, MediaError> {
        let modified = fs::metadata(&self.path)
            .and_then(|file| file.modified())
            .map_err(|source| self.io(source))?;
        if let Some((_, pdf)) = self.made.as_ref().filter(|made| made.0 == modified) {
            return Ok(pdf.clone());
        }
        let office = find_program("MIXORA_OFFICE", INSTALLED, &["soffice", "libreoffice"])
            .ok_or_else(|| {
                self.fail("install LibreOffice, or save the slides as a PDF and add that")
            })?;
        let pdf = self.convert(&office)?;
        self.made = Some((modified, pdf.clone()));
        Ok(pdf)
    }

    fn convert(&self, office: &Path) -> Result<PathBuf, MediaError> {
        // Settings of its own, or a LibreOffice that the user has open would take over the work.
        let profile = self.folder.join("settings");
        fs::create_dir_all(&self.folder).map_err(|source| self.io(source))?;
        let mut child = Command::new(office)
            .arg(format!("-env:UserInstallation={}", address(&profile)))
            .args(["--headless", "--norestore", "--convert-to", "pdf"])
            .arg("--outdir")
            .arg(&self.folder)
            .arg(std::path::absolute(&self.path).map_err(|source| self.io(source))?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| self.fail(&format!("cannot start {}: {e}", office.display())))?;
        let end = Instant::now() + PATIENCE;
        while child
            .try_wait()
            .map_err(|source| self.io(source))?
            .is_none()
        {
            if Instant::now() > end {
                let _ = child.kill();
                let _ = child.wait();
                return Err(self.fail("LibreOffice takes too long"));
            }
            thread::sleep(Duration::from_millis(50));
        }
        let name = self.path.with_extension("pdf");
        let pdf = self.folder.join(name.file_name().unwrap_or_default());
        // Its exit code is 0 even when it could not read the file.
        if !pdf.is_file() {
            return Err(self.fail("LibreOffice cannot read it"));
        }
        Ok(pdf)
    }

    fn io(&self, source: io::Error) -> MediaError {
        MediaError::Io {
            path: self.path.clone(),
            source,
        }
    }

    fn fail(&self, message: &str) -> MediaError {
        MediaError::Pdf {
            path: self.path.clone(),
            message: message.to_owned(),
        }
    }
}

impl Drop for Slides {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn address(path: &Path) -> String {
    let path = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace(' ', "%20");
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!("file://{slash}{path}")
}

#[cfg(target_os = "macos")]
const INSTALLED: &[&str] = &["/Applications/LibreOffice.app/Contents/MacOS/soffice"];
#[cfg(windows)]
const INSTALLED: &[&str] = &[
    r"C:\Program Files\LibreOffice\program\soffice.exe",
    r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
];
#[cfg(not(any(target_os = "macos", windows)))]
const INSTALLED: &[&str] = &[];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentations_are_known_by_their_name() {
        for name in ["deck.pptx", "Deck.PPT", "show.ppsx", "deck.odp"] {
            assert!(is_presentation(Path::new(name)), "{name}");
        }
        for name in ["deck.pdf", "pptx", "deck.key"] {
            assert!(!is_presentation(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn settings_folders_are_given_as_addresses() {
        assert_eq!(address(Path::new("/tmp/a b")), "file:///tmp/a%20b");
        assert_eq!(address(Path::new(r"C:\Temp\x")), "file:///C:/Temp/x");
    }
}
