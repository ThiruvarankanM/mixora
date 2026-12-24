use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};

use image::imageops::{self, FilterType};

use crate::{Frame, MediaError, load_image};

/// The first one installed is the standard font.
const STANDARD_FONTS: [&str; 5] = [
    "Helvetica Neue",
    "Segoe UI",
    "Noto Sans",
    "DejaVu Sans",
    "Arial",
];
const BUILT_IN_FONT: &str = "Ubuntu";
const LINE_HEIGHT: f32 = 1.2;
/// Height of a line's picture, with room for deep letters.
const ROOM: f32 = 1.4;
const KEPT_IMAGES: usize = 16;

/// One thing on a title. Positions and sizes are fractions of the picture.
#[derive(Debug, Clone, PartialEq)]
pub enum TitleItem {
    Text {
        text: String,
        x: f32,
        y: f32,
        size: f32,
        color: [u8; 4],
        bold: bool,
        /// Which part of each line sits at `x`: 0 is its left end, 1 its right end.
        align: f32,
        font: String,
    },
    Box {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: [u8; 4],
    },
    /// As large as fits in the area, in its middle.
    Image {
        path: PathBuf,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

/// A file, and the area it was made to fit.
type ImageKey = (PathBuf, u32, u32);

/// Draws titles with the installed fonts, and a standard one that is always there.
#[derive(Debug)]
pub struct TitlePainter {
    fonts: FontSystem,
    glyphs: SwashCache,
    images: HashMap<ImageKey, (Option<SystemTime>, Frame)>,
}

impl Default for TitlePainter {
    fn default() -> Self {
        Self::new()
    }
}

impl TitlePainter {
    pub fn new() -> Self {
        let mut fonts = FontSystem::new();
        fonts
            .db_mut()
            .load_font_data(epaint_default_fonts::UBUNTU_LIGHT.to_vec());
        let installed = |name: &&&str| {
            let mut faces = fonts.db().faces();
            faces.any(|face| face.families.iter().any(|(family, _)| family == **name))
        };
        let standard = STANDARD_FONTS.iter().find(installed);
        let standard = *standard.unwrap_or(&BUILT_IN_FONT);
        fonts.db_mut().set_sans_serif_family(standard);
        Self {
            fonts,
            glyphs: SwashCache::new(),
            images: HashMap::new(),
        }
    }

    /// Fails if an image cannot be read.
    #[allow(clippy::cast_precision_loss)]
    pub fn paint(
        &mut self,
        items: &[TitleItem],
        width: u32,
        height: u32,
    ) -> Result<Frame, MediaError> {
        let mut frame = Frame {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        };
        let (w, h) = (width as f32, height as f32);
        for item in items {
            match item {
                TitleItem::Box {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => fill(
                    &mut frame,
                    [x * w, y * h, (x + width) * w, (y + height) * h],
                    *color,
                ),
                TitleItem::Text {
                    text,
                    x,
                    y,
                    size,
                    color,
                    bold,
                    align,
                    font,
                } => {
                    let lines = self.shape(text, size * h, *bold, font);
                    self.write(&mut frame, &lines, [x * w, y * h], *align, *color);
                }
                TitleItem::Image {
                    path,
                    x,
                    y,
                    width,
                    height,
                } => {
                    let area = [x * w, y * h, (x + width) * w, (y + height) * h];
                    let [left, top, right, bottom] = pixels(area);
                    let size = (right.abs_diff(left), bottom.abs_diff(top));
                    if size.0 > 0 && size.1 > 0 {
                        let image = self.image(path, size)?;
                        let left = left + (size.0 - image.width).cast_signed() / 2;
                        let top = top + (size.1 - image.height).cast_signed() / 2;
                        place(&mut frame, image, left, top);
                    }
                }
            }
        }
        Ok(frame)
    }

    /// One line of text in a picture just large enough for it.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn line(&mut self, text: &str, size: f32, color: [u8; 4], bold: bool, font: &str) -> Frame {
        let line = self.shape(text, size, bold, font);
        let length = line.layout_runs().map(|run| run.line_w).fold(0.0, f32::max);
        let (width, height) = (length.ceil() as u32 + 2, (size * ROOM).ceil() as u32);
        let mut frame = Frame {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        };
        self.write(&mut frame, &line, [1.0, 0.0], 0.0, color);
        frame
    }

    fn shape(&mut self, text: &str, size: f32, bold: bool, font: &str) -> Buffer {
        let family = if font.is_empty() {
            Family::SansSerif
        } else {
            Family::Name(font)
        };
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let attrs = Attrs::new().family(family).weight(weight);
        let mut lines = Buffer::new_empty(Metrics::relative(size, LINE_HEIGHT));
        lines.set_text(text, &attrs, Shaping::Advanced, None);
        lines.shape_until_scroll(&mut self.fonts, false);
        lines
    }

    /// The image made to fit, read again only when its file changed.
    fn image(&mut self, path: &Path, (width, height): (u32, u32)) -> Result<&Frame, MediaError> {
        let key = (path.to_owned(), width, height);
        let changed = path.metadata().and_then(|file| file.modified()).ok();
        let kept = self.images.get(&key);
        // A file that has gone missing keeps showing what was read before.
        if !kept.is_some_and(|(read, _)| changed.is_none() || *read == changed) {
            let image = fit(load_image(path)?, width, height);
            if self.images.len() >= KEPT_IMAGES {
                self.images.clear();
            }
            self.images.insert(key.clone(), (changed, image));
        }
        Ok(&self.images[&key].1)
    }

    fn write(
        &mut self,
        frame: &mut Frame,
        lines: &Buffer,
        [x, y]: [f32; 2],
        align: f32,
        [red, green, blue, alpha]: [u8; 4],
    ) {
        for run in lines.layout_runs() {
            let start = (x - run.line_w * align, y + run.line_y);
            for glyph in run.glyphs {
                let glyph = glyph.physical(start, 1.0);
                self.glyphs.with_pixels(
                    &mut self.fonts,
                    glyph.cache_key,
                    Color::rgba(red, green, blue, alpha),
                    |dx, dy, color| {
                        blend(frame, glyph.x + dx, glyph.y + dy, color.as_rgba());
                    },
                );
            }
        }
    }
}

impl Frame {
    /// The part that is not see-through with a clear edge around it, and where its top-left
    /// corner was. `None` if there is nothing to see.
    pub fn trimmed(&self) -> Option<(Self, i32, i32)> {
        let row = self.width as usize * 4;
        let inked = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0);
        let rows: Vec<&[u8]> = self.rgba.chunks(row).collect();
        let top = rows.iter().position(|row| inked(row))?;
        let bottom = rows.iter().rposition(|row| inked(row))?;
        let ink = &rows[top..=bottom];
        let column = |x: &usize| ink.iter().any(|row| row[x * 4 + 3] > 0);
        let left = (0..row / 4).find(column)?;
        let right = (0..row / 4).rfind(column)?;
        let mut rgba = vec![0; (right - left + 3) * (bottom - top + 3) * 4];
        let lines = rgba.chunks_mut((right - left + 3) * 4).skip(1);
        for (line, row) in lines.zip(ink) {
            line[4..][..(right - left + 1) * 4].copy_from_slice(&row[left * 4..=right * 4 + 3]);
        }
        let pixels = |v: usize| u32::try_from(v).expect("no larger than the picture");
        let frame = Self {
            width: pixels(right - left + 3),
            height: pixels(bottom - top + 3),
            rgba,
        };
        Some((
            frame,
            pixels(left).cast_signed() - 1,
            pixels(top).cast_signed() - 1,
        ))
    }
}

#[allow(clippy::cast_possible_truncation)]
fn pixels(edges: [f32; 4]) -> [i32; 4] {
    edges.map(|edge| edge.round() as i32)
}

/// Resizes to the largest size within the area that keeps the shape.
#[allow(clippy::cast_possible_truncation)]
fn fit(mut frame: Frame, width: u32, height: u32) -> Frame {
    let (w, h) = (u64::from(frame.width), u64::from(frame.height));
    let (width, height) = if w * u64::from(height) > h * u64::from(width) {
        (width, (h * u64::from(width) / w).max(1) as u32)
    } else {
        ((w * u64::from(height) / h).max(1) as u32, height)
    };
    // Transparent pixels must not bleed their hidden colour into the edges.
    for pixel in frame.rgba.chunks_mut(4) {
        let alpha = u32::from(pixel[3]);
        for color in &mut pixel[..3] {
            *color = ((u32::from(*color) * alpha + 127) / 255) as u8;
        }
    }
    let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
        .expect("a frame has four bytes for each pixel");
    let mut rgba = imageops::resize(&image, width, height, FilterType::Triangle).into_raw();
    for pixel in rgba.chunks_mut(4) {
        let alpha = u32::from(pixel[3]).max(1);
        for color in &mut pixel[..3] {
            *color = ((u32::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    Frame {
        width,
        height,
        rgba,
    }
}

fn place(frame: &mut Frame, image: &Frame, left: i32, top: i32) {
    let rows = image.rgba.chunks(image.width as usize * 4);
    for (y, row) in (top..).zip(rows) {
        for (x, color) in (left..).zip(row.as_chunks().0) {
            blend(frame, x, y, *color);
        }
    }
}

fn fill(frame: &mut Frame, edges: [f32; 4], color: [u8; 4]) {
    let [left, top, right, bottom] = pixels(edges);
    let (width, height) = (frame.width.cast_signed(), frame.height.cast_signed());
    for y in top.max(0)..bottom.min(height) {
        for x in left.max(0)..right.min(width) {
            blend(frame, x, y, color);
        }
    }
}

/// Puts a colour over what is there. Both have straight alpha.
#[allow(clippy::cast_possible_truncation)]
fn blend(frame: &mut Frame, x: i32, y: i32, color: [u8; 4]) {
    let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
        return;
    };
    if x >= frame.width || y >= frame.height || color[3] == 0 {
        return;
    }
    let at = (y as usize * frame.width as usize + x as usize) * 4;
    let below = &mut frame.rgba[at..at + 4];
    let over = u32::from(color[3]) * 255;
    let under = u32::from(below[3]) * (255 - u32::from(color[3]));
    let alpha = over + under;
    for (below, color) in below.iter_mut().zip(&color[..3]) {
        let mixed = u32::from(*color) * over + u32::from(*below) * under;
        *below = ((mixed + alpha / 2) / alpha) as u8;
    }
    below[3] = ((alpha + 127) / 255) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: u32 = 200;

    fn text(text: &str, x: f32, align: f32, bold: bool) -> TitleItem {
        TitleItem::Text {
            text: text.into(),
            x,
            y: 0.25,
            size: 0.2,
            color: [255, 200, 0, 255],
            bold,
            align,
            font: String::new(),
        }
    }

    fn cover(color: [u8; 4]) -> TitleItem {
        TitleItem::Box {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 1.0,
            color,
        }
    }

    /// Left, top, right and bottom of everything drawn, and how much there is of it.
    fn ink(frame: &Frame) -> ([u32; 4], u32) {
        let mut edges = [SIZE, SIZE, 0, 0];
        let mut amount = 0;
        for (at, pixel) in (0..).zip(frame.rgba.chunks(4)) {
            if pixel[3] > 40 {
                let (x, y) = (at % SIZE, at / SIZE);
                edges = [
                    edges[0].min(x),
                    edges[1].min(y),
                    edges[2].max(x),
                    edges[3].max(y),
                ];
            }
            amount += u32::from(pixel[3]);
        }
        (edges, amount)
    }

    fn paint(items: &[TitleItem]) -> Frame {
        TitlePainter::new().paint(items, SIZE, SIZE).unwrap()
    }

    #[test]
    fn boxes_blend_over_a_transparent_picture() {
        let frame = paint(&[cover([255, 0, 0, 255]), cover([0, 0, 255, 128])]);
        assert_eq!(frame.rgba[..4], [127, 0, 128, 255]);
        assert_eq!(frame.rgba[99 * 4 + 3], 255);
        assert_eq!(frame.rgba[100 * 4 + 3], 0);
        assert_eq!(paint(&[cover([9, 8, 7, 100])]).rgba[..4], [9, 8, 7, 100]);
    }

    #[test]
    fn trimming_keeps_what_shows_and_a_clear_edge() {
        let mut item = cover([1, 2, 3, 255]);
        if let TitleItem::Box { x, y, height, .. } = &mut item {
            (*x, *y, *height) = (0.25, 0.1, 0.05);
        }
        let (frame, left, top) = paint(&[item]).trimmed().unwrap();
        assert_eq!((frame.width, frame.height, left, top), (102, 12, 49, 19));
        let shown = frame.rgba.chunks(4).filter(|p| **p == [1, 2, 3, 255]);
        assert_eq!(shown.count(), 100 * 10);
        assert_eq!(frame.rgba[..103 * 4], [0; 103 * 4]);
        let (whole, left, top) = paint(&[cover([9; 4]), text("A", 0.9, 0.0, true)])
            .trimmed()
            .unwrap();
        assert_eq!((whole.height, left, top), (SIZE + 2, -1, -1));
        assert!(paint(&[]).trimmed().is_none());
    }

    #[test]
    fn text_sits_where_it_was_put() {
        let mut painter = TitlePainter::new();
        for (align, x) in [(0.0, 0.1), (0.5, 0.5), (1.0, 0.9)] {
            let frame = painter
                .paint(&[text("Hill", x, align, false)], SIZE, SIZE)
                .unwrap();
            let ([left, top, right, bottom], _) = ink(&frame);
            assert!(top >= 50 && bottom <= 50 + 48, "{top} to {bottom}");
            let off = match align {
                0.0 => left.abs_diff(20),
                1.0 => right.abs_diff(180),
                _ => (left + right).abs_diff(200),
            };
            assert!(off <= 6, "align {align}: {left} to {right}");
        }
    }

    #[test]
    fn a_line_is_as_long_as_its_text() {
        let mut painter = TitlePainter::new();
        let mut line = |text: &str| painter.line(text, 40.0, [255; 4], false, "");
        let (short, long) = (line("Hill"), line(&"Hill".repeat(500)));
        assert_eq!((short.height, long.height), (56, 56));
        let wanted = (short.width - 2) * 500;
        assert!(long.width.abs_diff(wanted) < wanted / 50, "{}", long.width);
        let (seen, left, _) = long.trimmed().unwrap();
        assert!(left < 6 && long.width - seen.width < 8);
        assert_eq!(line("").width, 2);
    }

    #[test]
    fn bold_accents_and_new_lines_are_drawn() {
        let amount = |item| ink(&paint(&[item])).1;
        let plain = amount(text("Name", 0.0, 0.0, false));
        assert!(plain > 0);
        assert!(amount(text("Name", 0.0, 0.0, true)) > plain);
        assert!(amount(text("É", 0.0, 0.0, false)) > amount(text("E", 0.0, 0.0, false)));
        let one = ink(&paint(&[text("A", 0.0, 0.0, false)])).0[3];
        let two = ink(&paint(&[text("A\nA", 0.0, 0.0, false)])).0[3];
        assert!((46..=50).contains(&(two - one)), "{one} then {two}");
    }

    #[test]
    fn images_fit_their_area_and_follow_their_file() {
        let folder = std::env::temp_dir().join(format!("mixora-title-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("logo.png");
        // The right half is see-through, with a colour that must never show.
        let save = |color| {
            image::RgbaImage::from_fn(40, 20, |x, _| {
                image::Rgba(if x < 20 { color } else { [0, 255, 0, 0] })
            })
            .save(&path)
            .unwrap();
        };
        let logo = TitleItem::Image {
            path: path.clone(),
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 0.5,
        };
        let mut painter = TitlePainter::new();
        let mut paint = || painter.paint(std::slice::from_ref(&logo), SIZE, SIZE);
        assert!(paint().is_err());
        save([255, 0, 0, 255]);
        let frame = paint().unwrap();
        // 100 wide and 50 high, in the middle of a 100 by 100 area.
        let ([left, top, _, bottom], _) = ink(&frame);
        assert_eq!([left, top, bottom], [0, 25, 74]);
        assert!(frame.rgba.chunks(4).all(|pixel| pixel[1] == 0));

        save([0, 0, 255, 255]);
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(later).unwrap();
        drop(file);
        let blue = [0, 0, 255, 255];
        let at = 50 * SIZE as usize * 4;
        assert_eq!(paint().unwrap().rgba[at..at + 4], blue);

        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(paint().unwrap().rgba[at..at + 4], blue);
    }

    #[test]
    fn unknown_fonts_and_offscreen_text_are_harmless() {
        let mut item = text("Name", 0.0, 0.0, false);
        if let TitleItem::Text { font, .. } = &mut item {
            *font = "No Such Font".into();
        }
        assert!(ink(&paint(&[item])).1 > 0);
        paint(&[text("Name", -1.0, 1.0, false), text("", 2.0, 0.0, true)]);
    }
}
