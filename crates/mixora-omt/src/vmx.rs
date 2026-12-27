// The VMX codec of Open Media Transport, written after libvmx (see THIRD_PARTY_NOTICES.md).

use std::cell::RefCell;

use rayon::prelude::*;

use crate::{
    bits::{Reader, Symbol, Writer},
    dct::{self, Block},
};

/// The height of a slice, the part of a picture that is coded by itself.
const SLICE: usize = 16;

const MATRIX: [u8; 64] = [
    16, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

const SCALES: [u8; 25] = [
    1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64,
];

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VmxError {
    #[error("a picture of {0}x{1} is not possible")]
    Size(usize, usize),
    #[error("the picture is damaged")]
    Damaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Bt601,
    Bt709,
}

impl Space {
    /// What a sender means that does not name its colour space.
    #[must_use]
    pub fn usual(height: usize) -> Self {
        if height >= 720 {
            Self::Bt709
        } else {
            Self::Bt601
        }
    }
}

/// What has to be known about a picture besides its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub width: usize,
    pub height: usize,
    pub space: Space,
    pub alpha: bool,
}

impl Look {
    fn check(&self) -> Result<(), VmxError> {
        let Self { width, height, .. } = *self;
        let fits = (16..=7680).contains(&width) && (16..=4320).contains(&height);
        if fits && width.is_multiple_of(2) {
            Ok(())
        } else {
            Err(VmxError::Size(width, height))
        }
    }

    fn slices(&self) -> usize {
        self.height.div_ceil(SLICE)
    }

    fn strides(&self) -> [usize; 4] {
        let luma = self.width.next_multiple_of(8);
        let chroma = (self.width / 2).next_multiple_of(8);
        [luma, chroma, chroma, if self.alpha { luma } else { 0 }]
    }
}

fn scale(quality: u8) -> u8 {
    let wanted = 100_u8.saturating_sub(quality);
    SCALES.into_iter().find(|s| *s >= wanted).unwrap_or(64)
}

// In the order in which the coefficients are coded.
fn matrix(scale: u8) -> [f32; 64] {
    ZIGZAG.map(|at| f32::from(MATRIX[usize::from(at)]) * f32::from(scale) / 16.0)
}

// Brightness and alpha are coded around zero, the two colour planes are not.
fn offset(plane: usize) -> f32 {
    if plane == 1 || plane == 2 { 0.0 } else { 128.0 }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float is held within the limits of a byte"
)]
fn byte(value: f32) -> u8 {
    (value + 0.5) as u8
}

struct Parts<'a> {
    shift: u8,
    interlaced: bool,
    matrix: [f32; 64],
    averages: Vec<&'a [u8]>,
    details: Vec<&'a [u8]>,
}

fn split<'a>(data: &'a [u8], look: &Look) -> Option<Parts<'a>> {
    let (shift, rest) = match data {
        [3, shift, rest @ ..] => (*shift, rest),
        _ => (0, data),
    };
    let [format, quality, count, rest @ ..] = rest else {
        return None;
    };
    let mut rest = rest;
    let slices = look.slices();
    // 270 slices do not fit into the byte and are stored cut off.
    if shift > 7 || !matches!(format, 1 | 2) || usize::from(*count) != slices % 256 {
        return None;
    }
    let mut part = || {
        let (length, after) = rest.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        let (part, after) = after.split_at_checked(length)?;
        rest = after;
        Some(part)
    };
    let averages = (0..slices).map(|_| part()).collect::<Option<Vec<_>>>()?;
    // A preview has only the averages.
    let details = (0..slices).map(|_| part().unwrap_or(&[])).collect();
    Some(Parts {
        shift,
        interlaced: *format == 2,
        matrix: matrix(scale(*quality)),
        averages,
        details,
    })
}

fn decode_plane(
    averages: &mut Reader<'_>,
    details: &mut Reader<'_>,
    parts: &Parts<'_>,
    offset: f32,
    stride: usize,
    out: &mut [u8],
) -> Option<()> {
    let mut average = 0_i16;
    let mut zeros = 0;
    for start in (0..out.len()).step_by(8 * stride) {
        for x in (0..stride).step_by(8) {
            let step = i32::from(averages.difference()?) << parts.shift;
            average = i16::try_from(i32::from(average) + step).ok()?;
            let mut block: Block = [[0.0; 8]; 8];
            let mut flat = true;
            let mut at = zeros;
            while at < 64 {
                match details.symbol()? {
                    Symbol::Zeros(run) => at += run as usize,
                    Symbol::Value(value) => {
                        let place = usize::from(ZIGZAG[at]);
                        block[place / 8][place % 8] = f32::from(value) * parts.matrix[at];
                        flat = false;
                        at += 1;
                    }
                }
            }
            zeros = at - 64;
            let rows = out[start..].chunks_mut(stride).take(8);
            if flat {
                let value = byte(f32::from(average) / 8.0 + offset);
                rows.for_each(|row| row[x..x + 8].fill(value));
                continue;
            }
            block[0][0] = f32::from(average);
            for (row, samples) in rows.zip(dct::inverse(&block)) {
                for (out, sample) in row[x..x + 8].iter_mut().zip(samples) {
                    *out = byte(sample + offset);
                }
            }
        }
    }
    averages.align();
    details.align();
    Some(())
}

#[expect(clippy::cast_sign_loss, reason = "held within the limits of a byte")]
fn color_row(space: Space, planes: [&[u8]; 4], out: &mut [u8]) {
    let [luma, blue, red, alpha] = planes;
    let (rv, gu, gv, bu) = match space {
        Space::Bt709 => (29_372, 3_494, 8_731, 34_610),
        Space::Bt601 => (26_149, 6_419, 13_320, 33_050),
    };
    let pairs = out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(luma.as_chunks::<2>().0.iter());
    for ((pixels, luma), (blue, red)) in pairs.zip(blue.iter().zip(red)) {
        let (u, v) = (i32::from(*blue) - 128, i32::from(*red) - 128);
        let tint = [rv * v, -gu * u - gv * v, bu * u];
        for (pixel, luma) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(luma) {
            let light = 19_077 * (i32::from(*luma) - 16) + 8_192;
            for (out, tint) in pixel.iter_mut().zip(tint) {
                *out = ((light + tint) >> 14).clamp(0, 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    for (pixel, alpha) in out.as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
        pixel[3] = *alpha;
    }
}

thread_local! {
    static PLANES: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

// Calls `work` with this thread's memory for the planes of one slice.
fn with_planes<T>(strides: [usize; 4], work: impl FnOnce([&mut [u8]; 4]) -> T) -> T {
    PLANES.with_borrow_mut(|memory| {
        memory.resize(strides.iter().sum::<usize>() * SLICE, 0);
        let (luma, rest) = memory.split_at_mut(strides[0] * SLICE);
        let (blue, rest) = rest.split_at_mut(strides[1] * SLICE);
        let (red, alpha) = rest.split_at_mut(strides[2] * SLICE);
        work([luma, blue, red, alpha])
    })
}

/// Turns a coded picture into RGBA.
pub fn decode(data: &[u8], look: &Look, rgba: &mut Vec<u8>) -> Result<(), VmxError> {
    look.check()?;
    let parts = split(data, look).ok_or(VmxError::Damaged)?;
    let fields = if parts.interlaced { 2 } else { 1 };
    let slices = look.slices();
    if !slices.is_multiple_of(fields) {
        return Err(VmxError::Damaged);
    }
    let strides = look.strides();
    let line = look.width * 4;
    rgba.resize(line * look.height, 0);
    rgba.par_chunks_mut(line * SLICE * fields)
        .enumerate()
        .try_for_each(|(group, rows)| {
            for field in 0..fields {
                let slice = group + field * slices / fields;
                let mut averages = Reader::new(parts.averages[slice]);
                let mut details = Reader::new(parts.details[slice]);
                with_planes(strides, |mut planes| {
                    for (index, plane) in planes.iter_mut().enumerate() {
                        let stride = strides[index];
                        if stride > 0 {
                            let (a, d) = (&mut averages, &mut details);
                            decode_plane(a, d, &parts, offset(index), stride, plane)?;
                        }
                    }
                    let lines = rows.chunks_mut(line).skip(field).step_by(fields);
                    for (y, out) in lines.enumerate() {
                        let row = |index: usize| {
                            &planes[index][y * strides[index]..(y + 1) * strides[index]]
                        };
                        color_row(look.space, [row(0), row(1), row(2), row(3)], out);
                    }
                    Some(())
                })
                .ok_or(VmxError::Damaged)?;
            }
            Ok(())
        })
}

/// How much of the network a sender may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Quality {
    Low,
    #[default]
    Medium,
    High,
}

impl Quality {
    // Megabits per second at 60 pictures, and how coarse the averages are.
    fn limits(self, height: usize) -> (usize, u8) {
        let class = [4320, 2160, 1440, 1080, 720]
            .iter()
            .position(|least| height >= *least)
            .unwrap_or(5);
        match self {
            Self::High => ([1200, 600, 450, 260, 136, 72][class], 0),
            Self::Medium => (
                [600, 300, 300, 200, 68, 36][class],
                [3, 3, 0, 0, 3, 3][class],
            ),
            Self::Low => ([400, 200, 120, 86, 45, 24][class], 3),
        }
    }
}

const WORST: u8 = 52;
const BEST: u8 = 98;

#[derive(Debug, Default)]
struct Slice {
    averages: Writer,
    details: Writer,
}

#[derive(Debug)]
pub struct Encoder {
    look: Look,
    shift: u8,
    /// Fewest and most bytes of a picture.
    range: (usize, usize),
    quality: u8,
    slices: Vec<Slice>,
}

impl Encoder {
    pub fn new(look: Look, quality: Quality) -> Result<Self, VmxError> {
        look.check()?;
        let (rate, shift) = quality.limits(look.height);
        let bytes = rate * 1_048_576 / 480;
        Ok(Self {
            look,
            shift,
            range: (bytes * 95 / 100, bytes * 105 / 100),
            quality: 80,
            slices: (0..look.slices()).map(|_| Slice::default()).collect(),
        })
    }

    #[must_use]
    pub fn look(&self) -> Look {
        self.look
    }

    /// How much of the last picture is enough for a small, coarse one.
    #[must_use]
    pub fn preview(&self) -> usize {
        let head = if self.shift > 0 { 5 } else { 3 };
        let averages = self.slices.iter().map(|s| 4 + s.averages.bytes.len());
        head + averages.sum::<usize>()
    }

    /// Codes a picture given as RGBA of the encoder's size.
    pub fn encode(&mut self, rgba: &[u8], out: &mut Vec<u8>) -> Result<(), VmxError> {
        let look = self.look;
        let line = look.width * 4;
        if rgba.len() != line * look.height {
            return Err(VmxError::Damaged);
        }
        let (scale, shift) = (scale(self.quality), self.shift);
        let factors = matrix(scale).map(|m| 1.0 / m);
        let strides = look.strides();
        self.slices
            .par_iter_mut()
            .zip(rgba.par_chunks(line * SLICE))
            .for_each(|(slice, rows)| {
                slice.averages.bytes.clear();
                slice.details.bytes.clear();
                with_planes(strides, |planes| {
                    fill_planes(&look, rows, strides, planes, |index, plane| {
                        if strides[index] > 0 {
                            encode_plane(
                                slice,
                                &factors,
                                shift,
                                offset(index),
                                strides[index],
                                plane,
                            );
                        }
                    });
                });
            });
        self.write(100 - scale, out);
        self.adjust(out.len());
        Ok(())
    }

    fn write(&self, quality: u8, out: &mut Vec<u8>) {
        out.clear();
        if self.shift > 0 {
            out.extend([3, self.shift]);
        }
        #[expect(clippy::cast_possible_truncation, reason = "stored cut off")]
        out.extend([1, quality, self.slices.len() as u8]);
        let averages = self.slices.iter().map(|s| &s.averages.bytes);
        for part in averages.chain(self.slices.iter().map(|s| &s.details.bytes)) {
            let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
            out.extend(length.to_le_bytes());
            out.extend(part);
        }
    }

    fn adjust(&mut self, bytes: usize) {
        let quality = self.quality;
        self.quality = if bytes < self.range.0 {
            let step = match quality {
                ..76 => 4,
                76..92 => 2,
                _ => 1,
            };
            (quality + step).min(BEST)
        } else if bytes > self.range.1 {
            let step = if quality > 92 { 1 } else { 2 };
            (quality - step).max(WORST)
        } else {
            quality
        };
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the weights keep the results within a byte"
)]
fn fill_planes(
    look: &Look,
    rows: &[u8],
    strides: [usize; 4],
    mut planes: [&mut [u8]; 4],
    mut done: impl FnMut(usize, &[u8]),
) {
    let (kl, kb, kr) = match look.space {
        Space::Bt709 => ([47, 157, 16], [-26, -86, 112], [112, -102, -10]),
        Space::Bt601 => ([66, 129, 25], [-38, -74, 112], [112, -94, -18]),
    };
    let dot = |k: [i32; 3], p: [i32; 3]| k[0] * p[0] + k[1] * p[1] + k[2] * p[2];
    let line = look.width * 4;
    let used = rows.len() / line;
    for (y, row) in rows.chunks_exact(line).enumerate() {
        let [luma, blue, red, alpha] = &mut planes;
        let luma = &mut luma[y * strides[0]..][..strides[0]];
        let blue = &mut blue[y * strides[1]..][..strides[1]];
        let red = &mut red[y * strides[2]..][..strides[2]];
        let colors = blue.iter_mut().zip(red.iter_mut());
        for ((pair, luma), (blue, red)) in row
            .as_chunks::<8>()
            .0
            .iter()
            .zip(luma.as_chunks_mut::<2>().0.iter_mut())
            .zip(colors)
        {
            let left = [pair[0], pair[1], pair[2]].map(i32::from);
            let right = [pair[4], pair[5], pair[6]].map(i32::from);
            luma[0] = ((dot(kl, left) + 4_224) >> 8) as u8;
            luma[1] = ((dot(kl, right) + 4_224) >> 8) as u8;
            let both = [left[0] + right[0], left[1] + right[1], left[2] + right[2]];
            *blue = ((dot(kb, both) + 65_792) >> 9) as u8;
            *red = ((dot(kr, both) + 65_792) >> 9) as u8;
        }
        repeat_last(luma, look.width);
        repeat_last(blue, look.width / 2);
        repeat_last(red, look.width / 2);
        if look.alpha {
            let alpha = &mut alpha[y * strides[3]..][..strides[3]];
            for (out, pixel) in alpha.iter_mut().zip(row.as_chunks::<4>().0.iter()) {
                *out = pixel[3];
            }
            repeat_last(alpha, look.width);
        }
    }
    for (index, plane) in planes.into_iter().enumerate() {
        let stride = strides[index];
        for y in used..SLICE {
            plane.copy_within((used - 1) * stride..used * stride, y * stride);
        }
        done(index, plane);
    }
}

fn repeat_last(row: &mut [u8], used: usize) {
    let last = row[used - 1];
    row[used..].fill(last);
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "coefficients of bytes fit well into 16 bits"
)]
fn encode_plane(
    slice: &mut Slice,
    factors: &[f32; 64],
    shift: u8,
    offset: f32,
    stride: usize,
    plane: &[u8],
) {
    let half = if shift > 0 { 1 << (shift - 1) } else { 0 };
    let mut before = 0_i16;
    let mut zeros = 0;
    for rows in plane.chunks_exact(8 * stride) {
        for x in (0..stride).step_by(8) {
            let mut block: Block = [[0.0; 8]; 8];
            for (out, row) in block.iter_mut().zip(rows.chunks_exact(stride)) {
                for (out, sample) in out.iter_mut().zip(&row[x..x + 8]) {
                    *out = f32::from(*sample) - offset;
                }
            }
            let block = dct::forward(&block);
            let average = (block[0][0].round() as i16 + half) >> shift;
            slice.averages.difference(average - before);
            before = average;
            let flat = block.as_flattened();
            let mut levels = [0_i16; 64];
            for ((level, at), factor) in levels.iter_mut().zip(ZIGZAG).zip(factors) {
                let value = flat[usize::from(at)] * factor;
                *level = (value + 0.5_f32.copysign(value)) as i16;
            }
            levels[0] = 0;
            for level in levels {
                if level == 0 {
                    zeros += 1;
                } else {
                    slice.details.zeros(zeros);
                    slice.details.value(level);
                    zeros = 0;
                }
            }
        }
    }
    slice.details.zeros(zeros);
    slice.averages.align();
    slice.details.align();
}
