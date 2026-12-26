//! Writes the stream as HLS files, which any web server can hand to viewers.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, io, thread};

const TARGET_SECONDS: u64 = 4;
// Key frames are at most two seconds apart, so no segment outgrows the target by half a second.
const SHORTEST: u64 = 24 * CLOCK / 10;
const LISTED: usize = 6;
// Slow viewers still fetch segments that just left the playlist.
const KEPT: usize = LISTED + 4;
const PACKET: usize = 188;
/// Ticks a second of the clock in MPEG-TS, which counts in 33 bits.
const CLOCK: u64 = 90_000;
const CLOCK_MASK: u64 = (1 << 33) - 1;

pub(crate) fn is_playlist(destination: &str) -> bool {
    !destination.contains("://")
        && Path::new(destination)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("m3u8"))
}

/// Cuts an MPEG-TS stream into files and keeps the playlist that names them.
pub(crate) struct Writer {
    playlist: PathBuf,
    name: String,
    cutter: Cutter,
    segments: VecDeque<(PathBuf, u64)>,
    count: usize,
    target: u64,
}

impl Writer {
    pub(crate) fn new(playlist: &str) -> Self {
        let playlist = PathBuf::from(playlist);
        let name = segment_name(&playlist);
        remove_earlier(&playlist, &name);
        // Browsers keep segments, so a new stream must not reuse the names of an earlier one.
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        Self {
            playlist,
            name: format!("{name}-{started}"),
            cutter: Cutter::default(),
            segments: VecDeque::new(),
            count: 0,
            target: TARGET_SECONDS,
        }
    }

    /// Takes whole packets; true once it has written a segment.
    pub(crate) fn push(&mut self, packets: &[u8]) -> io::Result<bool> {
        let mut written = false;
        for packet in packets.as_chunks::<PACKET>().0 {
            if let Some(segment) = self.cutter.push(packet) {
                self.save(&segment, false)?;
                written = true;
            }
        }
        Ok(written)
    }

    pub(crate) fn finish(&mut self) -> io::Result<()> {
        match self.cutter.cut() {
            Some(segment) => self.save(&segment, true),
            None => Ok(()),
        }
    }

    fn save(&mut self, segment: &Segment, last: bool) -> io::Result<()> {
        let path = self
            .playlist
            .with_file_name(format!("{}-{:05}.ts", self.name, self.count));
        fs::write(&path, &segment.data)?;
        self.count += 1;
        self.target = self.target.max((segment.millis + 500) / 1000);
        self.segments.push_back((path, segment.millis));
        // A reader must never see half a playlist.
        let draft = self.playlist.with_extension("m3u8.tmp");
        fs::write(&draft, self.text(last))?;
        replace(&draft, &self.playlist)?;
        if self.segments.len() > KEPT
            && let Some((old, _)) = self.segments.pop_front()
        {
            let _ = fs::remove_file(old);
        }
        Ok(())
    }

    fn text(&self, last: bool) -> String {
        let listed = self.segments.len().min(LISTED);
        let mut text = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:{}\n",
            self.target,
            self.count - listed
        );
        for (path, millis) in self.segments.iter().skip(self.segments.len() - listed) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let _ = write!(
                text,
                "#EXTINF:{}.{:03},\n{name}\n",
                millis / 1000,
                millis % 1000
            );
        }
        if last {
            text.push_str("#EXT-X-ENDLIST\n");
        }
        text
    }
}

/// On Windows a file cannot be replaced while a web server reads it.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..10 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    fs::rename(from, to)
}

struct Segment {
    data: Vec<u8>,
    millis: u64,
}

/// Starts a segment at a key frame, with the tables a player needs to read it.
#[derive(Default)]
struct Cutter {
    programs: Vec<u8>,
    tracks: Vec<u8>,
    tracks_id: Option<u16>,
    data: Vec<u8>,
    start: Option<u64>,
    /// How far the latest picture is into the segment.
    length: u64,
}

impl Cutter {
    fn push(&mut self, packet: &[u8]) -> Option<Segment> {
        let id = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
        if id == 0 {
            self.programs = packet.to_vec();
            let table = packet.get(body(packet)..).unwrap_or_default();
            self.tracks_id = table
                .get(11..13)
                .map(|id| u16::from_be_bytes([id[0] & 0x1f, id[1]]));
        } else if self.tracks_id == Some(id) {
            // The first picture can be ahead of the table that lists the video.
            let changed = self.tracks.get(body(packet)..) != packet.get(body(packet)..);
            if changed && self.start.is_some() {
                let at = self.programs.len();
                let old = at..at + self.tracks.len();
                self.data.splice(old, packet.iter().copied());
            }
            self.tracks = packet.to_vec();
        }
        let mut done = None;
        if let Some((time, key)) = picture(packet) {
            let length = self
                .start
                .map(|start| time.wrapping_sub(start) & CLOCK_MASK);
            // Pictures may be out of order, so a time can lie just before the start.
            let length = length.filter(|&length| length <= CLOCK_MASK / 2);
            self.length = self.length.max(length.unwrap_or(0));
            if key && (self.start.is_none() || length.is_some_and(|l| l >= SHORTEST)) {
                done = self.cut();
                self.start = Some(time);
                self.data = [&self.programs[..], &self.tracks].concat();
            }
        }
        if self.start.is_some() {
            self.data.extend_from_slice(packet);
        }
        done
    }

    fn cut(&mut self) -> Option<Segment> {
        self.start.take()?;
        Some(Segment {
            data: std::mem::take(&mut self.data),
            millis: std::mem::take(&mut self.length) * 1000 / CLOCK,
        })
    }
}

/// Where the content of `packet` starts, after the padding it may have in front.
fn body(packet: &[u8]) -> usize {
    if packet[3] & 0x20 == 0 {
        4
    } else {
        5 + usize::from(packet[4])
    }
}

/// The time of the picture that starts in `packet`, and whether players can start there.
fn picture(packet: &[u8]) -> Option<(u64, bool)> {
    let starts = packet[1] & 0x40 != 0;
    let extra = packet[3] & 0x20 != 0;
    let body = body(packet);
    let key = extra && packet[4] > 0 && packet[5] & 0x40 != 0;
    let header = packet.get(body..body + 14)?;
    let video = header.starts_with(&[0, 0, 1]) && header[3] & 0xf0 == 0xe0;
    if !starts || !video || header[7] & 0x80 == 0 {
        return None;
    }
    let part = |at: usize| u64::from(header[at]);
    let time = (part(9) >> 1 & 7) << 30
        | part(10) << 22
        | (part(11) >> 1) << 15
        | part(12) << 7
        | part(13) >> 1;
    Some((time, key))
}

/// The playlist's name with only characters that need no escaping in a web address.
fn segment_name(playlist: &Path) -> String {
    let stem = playlist.file_stem().unwrap_or_default().to_string_lossy();
    stem.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Removes the playlist and segments an earlier stream left behind.
fn remove_earlier(playlist: &Path, name: &str) {
    let _ = fs::remove_file(playlist);
    let folder = match playlist.parent() {
        Some(folder) if folder != Path::new("") => folder,
        _ => Path::new("."),
    };
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if is_segment(&entry.file_name().to_string_lossy(), name) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn is_segment(file: &str, name: &str) -> bool {
    let number = |text: &str| text.len() >= 5 && text.bytes().all(|b| b.is_ascii_digit());
    file.strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('-')?.strip_suffix(".ts")?.split_once('-'))
        .is_some_and(|(started, count)| number(started) && number(count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_segments_of_the_same_playlist_are_cleared() {
        let name = segment_name(Path::new("web/My show.m3u8"));
        assert_eq!(name, "My-show");
        assert!(is_segment("My-show-1798100000-00012.ts", &name));
        for other in [
            "My-show.ts",
            "My-show-00012.ts",
            "My-show-1798100000-00012.mp4",
            "My-show-2-1798100000-00012.ts",
            "My-show-holiday-00012.ts",
            "Other-1798100000-00012.ts",
        ] {
            assert!(!is_segment(other, &name), "{other}");
        }
    }

    #[test]
    fn a_playlist_is_a_file_and_not_a_web_address() {
        assert!(is_playlist("/var/www/live.m3u8") && is_playlist(r"C:\web\live.M3U8"));
        assert!(!is_playlist("https://a/live.m3u8") && !is_playlist("/var/www/live.mp4"));
    }

    /// A packet with a picture `at` this many milliseconds.
    fn packet(at: u64, key: bool) -> Vec<u8> {
        let time = (at * CLOCK / 1000) & CLOCK_MASK;
        let bits = |shift: u64| u8::try_from(time >> shift & 0xff).unwrap();
        let mut packet = vec![0x47, 0x41, 0, 0x30, 1, if key { 0x40 } else { 0 }];
        packet.extend([0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5]);
        packet.extend([0x21 | (bits(30) & 7) << 1, bits(22), bits(15) << 1 | 1]);
        packet.extend([bits(7), bits(0) << 1 | 1]);
        packet.resize(PACKET, 0xff);
        packet
    }

    #[test]
    fn segments_start_at_key_frames_with_their_tables() {
        let mut cutter = Cutter::default();
        let mut tables = [vec![0; PACKET], vec![0; PACKET]];
        // The muxer pads the first table in front.
        tables[0][3..5].copy_from_slice(&[0x30, 166]);
        tables[0][182..184].copy_from_slice(&[0xe0, 0x20]);
        tables[1][2] = 0x20;
        for table in &tables {
            assert!(cutter.push(table).is_none());
        }
        // The clock wraps during the first segment, and the first picture has no key.
        let base = CLOCK_MASK / 90 - 1000;
        let mut lengths = Vec::new();
        for step in 1..=20 {
            let at = step * 500;
            if let Some(segment) = cutter.push(&packet(base + at, at % 2000 == 0)) {
                assert_eq!(segment.data[..2 * PACKET], tables.concat());
                assert_eq!(
                    picture(&segment.data[2 * PACKET..]).map(|p| p.1),
                    Some(true)
                );
                lengths.push(segment.millis);
            }
        }
        assert_eq!(lengths, [4000, 4000]);
        assert!(cutter.cut().is_some() && cutter.cut().is_none());
    }

    #[test]
    fn a_table_that_lists_the_video_late_still_leads_the_segment() {
        let mut programs = vec![0; PACKET];
        programs[3..5].copy_from_slice(&[0x30, 166]);
        programs[182..184].copy_from_slice(&[0xe0, 0x20]);
        let table = |tracks: u8| {
            let mut table = vec![0; PACKET];
            table[2] = 0x20;
            table[PACKET - 1] = tracks;
            table
        };
        let mut cutter = Cutter::default();
        let key = packet(0, true);
        for packet in [&programs, &table(1), &key, &programs, &table(2)] {
            assert!(cutter.push(packet).is_none());
        }
        let expected = [&programs, &table(2), &key, &programs, &table(2)];
        assert_eq!(
            cutter.cut().unwrap().data,
            expected.map(|p| &p[..]).concat()
        );
    }
}
