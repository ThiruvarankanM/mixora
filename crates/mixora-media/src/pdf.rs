use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache};

use crate::{Frame, MediaError};

/// Draws PDF pages. Keeps the last file, so turning pages does not read it again.
#[derive(Default)]
pub struct PdfPainter {
    open: Option<Open>,
}

struct Open {
    path: PathBuf,
    modified: Option<SystemTime>,
    pdf: Pdf,
}

impl std::fmt::Debug for PdfPainter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfPainter")
            .field("path", &self.open.as_ref().map(|open| &open.path))
            .finish()
    }
}

impl PdfPainter {
    /// Draws `page`, counted from one, or the last one if there are fewer, as large as fits
    /// `width` x `height`. Also returns the number of pages.
    pub fn paint(
        &mut self,
        path: &Path,
        page: usize,
        width: u32,
        height: u32,
    ) -> Result<(Frame, usize), MediaError> {
        // A damaged file must not take the show down with it.
        catch_unwind(AssertUnwindSafe(|| self.draw(path, page, width, height))).unwrap_or_else(
            |_| {
                self.open = None;
                Err(error(path, "the page is damaged"))
            },
        )
    }

    fn draw(
        &mut self,
        path: &Path,
        page: usize,
        width: u32,
        height: u32,
    ) -> Result<(Frame, usize), MediaError> {
        let pdf = self.file(path)?;
        let pages = pdf.pages();
        let page = pages
            .get(page.clamp(1, pages.len().max(1)) - 1)
            .ok_or_else(|| error(path, "it has no pages"))?;
        let (from_width, from_height) = page.render_dimensions();
        let scale = (scale(width, from_width)).min(scale(height, from_height));
        let fitted = |from: f32| (from * scale).round().max(1.0);
        // The renderer rounds down.
        let exactly = |from: f32| (fitted(from) + 0.01) / from;
        let picture = hayro::render(
            page,
            &RenderCache::new(),
            &hayro::hayro_interpret::InterpreterSettings::default(),
            &hayro::RenderSettings::default(),
            &PixmapSettings {
                x_scale: exactly(from_width),
                y_scale: exactly(from_height),
                bg_color: WHITE,
            },
        );
        let frame = Frame {
            width: picture.width().into(),
            height: picture.height().into(),
            // White paper leaves nothing see-through, so the colours need no conversion.
            rgba: picture.data_as_u8_slice().to_vec(),
        };
        Ok((frame, pages.len()))
    }

    fn file(&mut self, path: &Path) -> Result<&Pdf, MediaError> {
        let io = |source| MediaError::Io {
            path: path.to_owned(),
            source,
        };
        let modified = std::fs::metadata(path).map_err(io)?.modified().ok();
        let same = |open: &Open| open.path == path && open.modified == modified;
        let open = match self.open.take().filter(same) {
            Some(open) => open,
            None => Open {
                path: path.to_owned(),
                modified,
                pdf: Pdf::new(std::fs::read(path).map_err(io)?).map_err(|e| {
                    let message = match e {
                        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
                            "it needs a password"
                        }
                        LoadPdfError::Decryption(_) => "its encryption is not supported",
                        LoadPdfError::Invalid => "it is not a PDF file or is damaged",
                    };
                    error(path, message)
                })?,
            },
        };
        Ok(&self.open.insert(open).pdf)
    }
}

#[expect(clippy::cast_precision_loss, reason = "pictures are far smaller")]
fn scale(to: u32, from: f32) -> f32 {
    to as f32 / from
}

fn error(path: &Path, message: &str) -> MediaError {
    MediaError::Pdf {
        path: path.to_owned(),
        message: message.to_owned(),
    }
}
