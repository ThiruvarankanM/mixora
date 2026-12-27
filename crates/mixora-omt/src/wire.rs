// The frames in which everything travels, after the published protocol:
// https://github.com/openmediatransport/libomtnet/blob/master/PROTOCOL.md

use std::time::Duration;

use crate::vmx::{Look, Quality, Space};

pub(crate) const HEADER: usize = 16;
const VIDEO_HEADER: usize = 32;
const AUDIO_HEADER: usize = 24;
pub(crate) const METADATA: u8 = 1;
pub(crate) const VIDEO: u8 = 2;
pub(crate) const AUDIO: u8 = 4;

const LARGEST_VIDEO: usize = 10_485_760;
const LARGEST_AUDIO: usize = 1_048_576;
const LARGEST_METADATA: usize = 65_536;

const ALPHA: u32 = 2;
const PREMULTIPLIED: u32 = 4;
const PREVIEW: u32 = 8;

pub(crate) const WANT_VIDEO: &str = r#"<OMTSubscribe Video="true" />"#;
pub(crate) const WANT_AUDIO: &str = r#"<OMTSubscribe Audio="true" />"#;
pub(crate) const WANT_METADATA: &str = r#"<OMTSubscribe Metadata="true" />"#;
const PREVIEW_ON: &str = r#"<OMTSettings Preview="true" />"#;
const PREVIEW_OFF: &str = r#"<OMTSettings Preview="false" />"#;

/// Where a source is being shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub preview: bool,
    pub program: bool,
}

impl Tally {
    // The doubled sign is what every other program sends and compares with.
    pub(crate) fn text(self) -> &'static str {
        match (self.preview, self.program) {
            (false, false) => r#"<OMTTally Preview="false" Program=="false" />"#,
            (true, false) => r#"<OMTTally Preview="true" Program=="false" />"#,
            (false, true) => r#"<OMTTally Preview="false" Program=="true" />"#,
            (true, true) => r#"<OMTTally Preview="true" Program=="true" />"#,
        }
    }

    fn from_text(text: &str) -> Option<Self> {
        [(false, false), (true, false), (false, true), (true, true)]
            .map(|(preview, program)| Self { preview, program })
            .into_iter()
            .find(|tally| tally.text() == text)
    }
}

/// What a receiver asks of a sender.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Wish {
    Video,
    Audio,
    Metadata,
    Preview(bool),
    Quality(Quality),
    Tally(Tally),
}

impl Wish {
    pub(crate) fn from_text(text: &str) -> Option<Self> {
        match text {
            WANT_VIDEO => return Some(Self::Video),
            WANT_AUDIO => return Some(Self::Audio),
            WANT_METADATA => return Some(Self::Metadata),
            PREVIEW_ON => return Some(Self::Preview(true)),
            PREVIEW_OFF => return Some(Self::Preview(false)),
            _ => {}
        }
        if let Some(rest) = text.strip_prefix(r#"<OMTSettings Quality=""#) {
            return match rest.split('"').next()? {
                "Low" => Some(Self::Quality(Quality::Low)),
                "High" => Some(Self::Quality(Quality::High)),
                "Medium" | "Default" => Some(Self::Quality(Quality::Medium)),
                _ => None,
            };
        }
        Tally::from_text(text).map(Self::Tally)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub kind: u8,
    pub stamp: Duration,
    pub metadata: usize,
    /// Everything that follows this header.
    pub length: usize,
}

impl Header {
    /// `None` when this is no frame of the protocol.
    pub(crate) fn read(bytes: &[u8; HEADER]) -> Option<Self> {
        let [version, kind, rest @ ..] = bytes;
        let (stamp, rest) = rest.split_first_chunk::<8>()?;
        let (metadata, length) = rest.split_first_chunk::<2>()?;
        let ticks = u64::try_from(i64::from_le_bytes(*stamp)).unwrap_or(0);
        let length = i32::from_le_bytes(length.try_into().ok()?);
        let length = usize::try_from(length).ok()?;
        let largest = match *kind {
            METADATA => LARGEST_METADATA,
            VIDEO => LARGEST_VIDEO,
            AUDIO => LARGEST_AUDIO,
            _ => return None,
        };
        (*version == 1 && length <= largest).then_some(Self {
            kind: *kind,
            stamp: Duration::from_nanos(ticks.saturating_mul(100)),
            metadata: usize::from(u16::from_le_bytes(*metadata)),
            length,
        })
    }
}

// Starts a frame whose length `finish` fills in.
fn begin(kind: u8, stamp: Duration) -> Vec<u8> {
    let ticks = i64::try_from(stamp.as_nanos() / 100).unwrap_or(i64::MAX);
    let mut frame = vec![1, kind];
    frame.extend(ticks.to_le_bytes());
    frame.extend([0; 6]);
    frame
}

fn finish(mut frame: Vec<u8>) -> Vec<u8> {
    let length = u32::try_from(frame.len() - HEADER).unwrap_or(u32::MAX);
    frame[12..HEADER].copy_from_slice(&length.to_le_bytes());
    frame
}

pub(crate) fn metadata(text: &str) -> Vec<u8> {
    let mut frame = begin(METADATA, Duration::ZERO);
    frame.extend(text.as_bytes());
    frame.push(0);
    finish(frame)
}

pub(crate) fn read_metadata(data: &[u8]) -> Option<&str> {
    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
    std::str::from_utf8(&data[..end]).ok()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VideoHeader {
    pub look: Look,
    pub rate: (u32, u32),
    pub premultiplied: bool,
}

pub(crate) fn video(stamp: Duration, header: &VideoHeader, preview: bool, coded: &[u8]) -> Vec<u8> {
    let look = header.look;
    let number = |n: usize| u32::try_from(n).unwrap_or(0);
    #[expect(clippy::cast_precision_loss, reason = "sizes of pictures")]
    let aspect = look.width as f32 / look.height as f32;
    let flags = [
        (look.alpha, ALPHA),
        (header.premultiplied, PREMULTIPLIED),
        (preview, PREVIEW),
    ];
    let flags = flags.iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum();
    let space = match look.space {
        Space::Bt601 => 601,
        Space::Bt709 => 709,
    };
    let mut frame = begin(VIDEO, stamp);
    frame.reserve(VIDEO_HEADER + coded.len());
    frame.extend(b"VMX1");
    for word in [
        number(look.width),
        number(look.height),
        header.rate.0,
        header.rate.1,
        aspect.to_bits(),
        flags,
        space,
    ] {
        frame.extend(word.to_le_bytes());
    }
    frame.extend(coded);
    finish(frame)
}

fn words<const N: usize>(bytes: &[u8]) -> Option<([u32; N], &[u8])> {
    let (head, rest) = bytes.split_at_checked(N * 4)?;
    let mut words = [0; N];
    for (word, bytes) in words.iter_mut().zip(head.as_chunks().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    Some((words, rest))
}

/// Splits what follows a frame's header. `Err` names a codec that is not known.
pub(crate) fn read_video(body: &[u8]) -> Option<Result<(VideoHeader, &[u8]), String>> {
    let ([codec, width, height, n, d, _, flags, space], picture) = words::<8>(body)?;
    if &codec.to_le_bytes() != b"VMX1" {
        let name = codec.to_le_bytes();
        return Some(Err(name.escape_ascii().to_string()));
    }
    let (width, height) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    let header = VideoHeader {
        look: Look {
            width,
            height,
            space: match space {
                601 => Space::Bt601,
                709 => Space::Bt709,
                _ => Space::usual(height),
            },
            alpha: flags & ALPHA != 0,
        },
        rate: (n, d),
        premultiplied: flags & PREMULTIPLIED != 0,
    };
    Some(Ok((header, picture)))
}

/// `samples` holds one value of each channel in turn.
pub(crate) fn audio(stamp: Duration, rate: u32, channels: usize, samples: &[f32]) -> Vec<u8> {
    let mut frame = begin(AUDIO, stamp);
    frame.reserve(AUDIO_HEADER + samples.len() * 4);
    frame.extend(b"FPA1");
    let number = |n: usize| u32::try_from(n).unwrap_or(0);
    for word in [
        rate,
        number(samples.len() / channels),
        number(channels),
        u32::MAX >> (32 - channels),
        0,
    ] {
        frame.extend(word.to_le_bytes());
    }
    for channel in 0..channels {
        for sample in samples.iter().skip(channel).step_by(channels) {
            frame.extend(sample.to_le_bytes());
        }
    }
    finish(frame)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub rate: u32,
    pub channels: usize,
    /// One value of each channel in turn.
    pub samples: Vec<f32>,
}

pub(crate) fn read_audio(body: &[u8]) -> Option<Sound> {
    let ([codec, rate, length, channels, active, _], data) = words::<6>(body)?;
    if &codec.to_le_bytes() != b"FPA1" {
        return None;
    }
    let length = usize::try_from(length).ok()?;
    let channels = usize::try_from(channels).ok()?;
    if !(1..=32).contains(&channels) || !(1..=384_000).contains(&rate) {
        return None;
    }
    let total = length.checked_mul(channels)?;
    if total > LARGEST_AUDIO {
        return None;
    }
    let mut samples = vec![0.0; total];
    // Silent channels are left out.
    let mut parts = data.chunks_exact(length.max(1) * 4);
    for channel in (0..channels).filter(|c| active >> c & 1 == 1) {
        let plane = parts.next()?.as_chunks::<4>().0;
        let places = samples.iter_mut().skip(channel).step_by(channels);
        for (sample, bytes) in places.zip(plane) {
            *sample = f32::from_le_bytes(*bytes);
        }
    }
    Some(Sound {
        rate,
        channels,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        HEADER, Header, Sound, Tally, VIDEO, VideoHeader, Wish, audio, metadata, read_audio,
        read_metadata, read_video, video,
    };
    use crate::vmx::{Look, Quality, Space};

    fn split(frame: &[u8]) -> (Header, &[u8]) {
        let (head, body) = frame.split_first_chunk::<HEADER>().unwrap();
        let header = Header::read(head).unwrap();
        assert_eq!(header.length, body.len());
        (header, body)
    }

    #[test]
    fn a_picture_travels_with_what_describes_it() {
        let header = VideoHeader {
            look: Look {
                width: 1920,
                height: 1080,
                space: Space::Bt709,
                alpha: true,
            },
            rate: (60_000, 1001),
            premultiplied: true,
        };
        let frame = video(Duration::from_millis(1500), &header, false, &[1, 2, 3]);
        assert_eq!(frame[..2], [1, VIDEO]);
        assert_eq!(frame[2..10], 15_000_000_i64.to_le_bytes());
        assert_eq!(frame.len(), 16 + 32 + 3);
        let (head, body) = split(&frame);
        assert_eq!(head.stamp, Duration::from_millis(1500));
        assert_eq!(read_video(body), Some(Ok((header, &[1, 2, 3][..]))));
        let mut other = body.to_vec();
        other[..4].copy_from_slice(b"ABC1");
        assert_eq!(read_video(&other), Some(Err("ABC1".into())));
        assert_eq!(read_video(&body[..31]), None);
    }

    #[test]
    fn sound_travels_channel_by_channel() {
        let frame = audio(Duration::ZERO, 48_000, 2, &[0.1, 0.2, 0.3, 0.4]);
        let (_, body) = split(&frame);
        assert_eq!(body[24..28], 0.1_f32.to_le_bytes());
        assert_eq!(body[28..32], 0.3_f32.to_le_bytes());
        let sound = Sound {
            rate: 48_000,
            channels: 2,
            samples: vec![0.1, 0.2, 0.3, 0.4],
        };
        assert_eq!(read_audio(body), Some(sound));
    }

    #[test]
    fn channels_that_are_left_out_are_silent() {
        let mut frame = audio(Duration::ZERO, 48_000, 1, &[0.1, 0.2]);
        frame[16 + 12] = 3;
        frame[16 + 16] = 0b010;
        let sound = read_audio(&frame[16..]).unwrap();
        assert_eq!(sound.samples, [0.0, 0.1, 0.0, 0.0, 0.2, 0.0]);
        frame[16 + 16] = 0b110;
        assert_eq!(read_audio(&frame[16..]), None);
    }

    #[test]
    fn words_are_understood_as_other_programs_write_them() {
        let frame = metadata(r#"<OMTSettings Quality="High" />"#);
        let (_, body) = split(&frame);
        let text = read_metadata(body).unwrap();
        assert_eq!(Wish::from_text(text), Some(Wish::Quality(Quality::High)));
        let tally = Tally {
            preview: true,
            program: false,
        };
        assert_eq!(
            Wish::from_text(r#"<OMTTally Preview="true" Program=="false" />"#),
            Some(Wish::Tally(tally))
        );
        assert_eq!(Wish::from_text("<Other />"), None);
    }

    #[test]
    fn anything_else_is_no_frame() {
        let good = metadata("x");
        let head = |change: fn(&mut [u8; HEADER])| {
            let mut head: [u8; HEADER] = *good.first_chunk().unwrap();
            change(&mut head);
            Header::read(&head)
        };
        assert!(head(|_| {}).is_some());
        assert_eq!(head(|h| h[0] = 2), None);
        assert_eq!(head(|h| h[1] = 3), None);
        assert_eq!(head(|h| h[14] = 2), None);
        assert_eq!(head(|h| h[15] = 0xFF), None);
    }
}
