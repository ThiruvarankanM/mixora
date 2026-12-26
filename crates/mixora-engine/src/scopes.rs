use mixora_render::{Output, PendingFrame, Renderer};

/// How many levels a scope tells apart.
pub const LEVELS: usize = 256;

// Rows of this width need no copy on their way from the GPU.
pub(crate) const SIZE: (u32, u32) = (512, 288);

/// What the colours of one picture are, as counts of its sampled pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scopes {
    /// How many pixels have each level: brightness, red, green and blue.
    pub histogram: [Vec<u32>; 4],
    /// For each column of the picture from the left, how many pixels have each brightness.
    pub waveform: Vec<Vec<u32>>,
    /// How many pixels have each colour, in rows of rising Cr with Cb rising to the right.
    /// Grey is in the middle, at 128.
    pub vectorscope: Vec<Vec<u32>>,
}

pub(crate) fn sample(renderer: &mut Renderer, output: Output) -> PendingFrame {
    renderer.submit_small(output, SIZE.0, SIZE.1)
}

impl Scopes {
    pub(crate) fn of_sample(rgba: &[u8]) -> Self {
        Self::new(rgba, SIZE.0 as usize)
    }

    /// Measures rows of `width` RGBA pixels by BT.709.
    fn new(rgba: &[u8], width: usize) -> Self {
        let empty = vec![0; LEVELS];
        let mut scopes = Self {
            histogram: std::array::from_fn(|_| empty.clone()),
            waveform: vec![empty.clone(); width],
            vectorscope: vec![empty; LEVELS],
        };
        for (at, &[red, green, blue, _]) in rgba.as_chunks::<4>().0.iter().enumerate() {
            let [r, g, b] = [red, green, blue].map(f32::from);
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let level = usize::from(nearest(luma));
            let cb = nearest((b - luma) / 1.8556 + 128.0);
            let cr = nearest((r - luma) / 1.5748 + 128.0);
            scopes.waveform[at % width][level] += 1;
            scopes.vectorscope[usize::from(cr)][usize::from(cb)] += 1;
            let levels = [level, red.into(), green.into(), blue.into()];
            for (counts, level) in scopes.histogram.iter_mut().zip(levels) {
                counts[level] += 1;
            }
        }
        scopes
    }

    /// The mean Cb and Cr, each from -0.5 to 0.5. Grey pictures are at zero.
    pub fn average_color(&self) -> [f64; 2] {
        let (mut pixels, mut sums) = (0.0, [0.0; 2]);
        for (cr, row) in (0_u32..).zip(&self.vectorscope) {
            for (cb, &count) in (0_u32..).zip(row) {
                let count = f64::from(count);
                pixels += count;
                for (sum, part) in sums.iter_mut().zip([cb, cr]) {
                    *sum += count * (f64::from(part) - 128.0) / 255.0;
                }
            }
        }
        sums.map(|sum| sum / f64::max(pixels, 1.0))
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn nearest(value: f32) -> u8 {
    value.round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(counts: &[u32]) -> Vec<(usize, u32)> {
        let counts = counts.iter().copied().enumerate();
        counts.filter(|&(_, count)| count > 0).collect()
    }

    #[test]
    fn every_pixel_lands_at_its_brightness_and_colour() {
        let (black, white, red) = ([0, 0, 0, 255], [255; 4], [255, 0, 0, 255]);
        let scopes = Scopes::new([black, white, black, red].as_flattened(), 2);
        assert_eq!(filled(&scopes.waveform[0]), [(0, 2)]);
        assert_eq!(filled(&scopes.waveform[1]), [(54, 1), (255, 1)]);
        let [luma, reds, greens, blues] = &scopes.histogram;
        assert_eq!(filled(luma), [(0, 2), (54, 1), (255, 1)]);
        assert_eq!(filled(reds), [(0, 2), (255, 2)]);
        assert_eq!(filled(greens), [(0, 3), (255, 1)]);
        assert_eq!(greens, blues);
        assert_eq!(
            scopes.vectorscope[128][128], 3,
            "black and white have no colour"
        );
        assert_eq!(
            filled(&scopes.vectorscope[255]),
            [(99, 1)],
            "red is at the top"
        );
        let [cb, cr] = scopes.average_color();
        assert!(
            (cb + 0.028).abs() < 0.001 && (cr - 0.125).abs() < 0.001,
            "{cb} {cr}"
        );
    }
}
