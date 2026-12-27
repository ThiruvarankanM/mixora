use std::{fmt::Write as _, fs, process::Command};

use mixora_omt::{Encoder, Look, Quality, Space, VmxError, decode};

fn look(width: usize, height: usize) -> Look {
    Look {
        width,
        height,
        space: Space::usual(height),
        alpha: false,
    }
}

// Slow colour changes with a box of sharp edges in the middle.
#[expect(clippy::cast_possible_truncation, reason = "kept below 256")]
fn picture(look: &Look) -> Vec<u8> {
    let (w, h) = (look.width, look.height);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let inside = (w / 3..w / 2).contains(&x) && (h / 3..h / 2).contains(&y);
            let alpha = if look.alpha { (x * 255 / w) as u8 } else { 255 };
            let color = if inside {
                [235, 200, 20]
            } else {
                [(x * 255 / w) as u8, (y * 255 / h) as u8, 90]
            };
            rgba.extend(color);
            rgba.push(alpha);
        }
    }
    rgba
}

fn mean_error(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "small numbers")]
    let mean = sum as f64 / a.len() as f64;
    mean
}

fn there_and_back(look: Look, quality: Quality) -> f64 {
    let sent = picture(&look);
    let (mut coded, mut back) = (Vec::new(), Vec::new());
    let mut encoder = Encoder::new(look, quality).unwrap();
    encoder.encode(&sent, &mut coded).unwrap();
    decode(&coded, &look, &mut back).unwrap();
    mean_error(&sent, &back)
}

#[test]
fn a_picture_comes_back_nearly_the_same() {
    for quality in [Quality::Low, Quality::Medium, Quality::High] {
        for (width, height) in [(64, 48), (322, 182), (1280, 720)] {
            let error = there_and_back(look(width, height), quality);
            assert!(error < 2.5, "{width}x{height} {quality:?}: {error}");
        }
    }
}

#[test]
fn the_smallest_picture_keeps_its_color() {
    let look = look(16, 16);
    let sent = [200, 40, 90, 255].repeat(16 * 16);
    let (mut coded, mut back) = (Vec::new(), Vec::new());
    let mut encoder = Encoder::new(look, Quality::Low).unwrap();
    encoder.encode(&sent, &mut coded).unwrap();
    decode(&coded, &look, &mut back).unwrap();
    let error = mean_error(&sent, &back);
    assert!(error < 2.5, "{error}");
}

#[test]
fn transparency_comes_back() {
    let look = Look {
        alpha: true,
        ..look(320, 180)
    };
    let error = there_and_back(look, Quality::High);
    assert!(error < 2.5, "{error}");
}

#[test]
fn a_picture_without_details_still_shows() {
    let look = look(320, 180);
    let sent = picture(&look);
    let (mut coded, mut back) = (Vec::new(), Vec::new());
    let mut encoder = Encoder::new(look, Quality::High).unwrap();
    encoder.encode(&sent, &mut coded).unwrap();
    let mut end = 3;
    for _ in 0..12 {
        let length = u32::from_le_bytes(coded[end..end + 4].try_into().unwrap());
        end += 4 + usize::try_from(length).unwrap();
    }
    decode(&coded[..end], &look, &mut back).unwrap();
    let error = mean_error(&sent, &back);
    assert!(error < 6.0, "{error}");
}

#[test]
fn damaged_pictures_are_refused_or_shown_but_never_crash() {
    let look = look(64, 48);
    let mut coded = Vec::new();
    let mut encoder = Encoder::new(look, Quality::High).unwrap();
    encoder.encode(&picture(&look), &mut coded).unwrap();
    let mut back = Vec::new();
    assert_eq!(decode(&[], &look, &mut back), Err(VmxError::Damaged));
    assert_eq!(
        decode(&coded[..9], &look, &mut back),
        Err(VmxError::Damaged)
    );
    let other = self::look(64, 64);
    assert_eq!(decode(&coded, &other, &mut back), Err(VmxError::Damaged));
    let odd = self::look(63, 48);
    assert_eq!(decode(&coded, &odd, &mut back), Err(VmxError::Size(63, 48)));
    for at in 0..coded.len() {
        for bits in [0x01, 0x80, 0xFF] {
            let mut damaged = coded.clone();
            damaged[at] ^= bits;
            let _ = decode(&damaged, &look, &mut back);
        }
        let _ = decode(&coded[..at], &look, &mut back);
    }
}

#[test]
fn the_data_rate_settles_within_its_limits() {
    let look = look(1280, 720);
    let mut seed = 1_u32;
    let noise: Vec<u8> = (0..1280 * 720 * 4)
        .map(|_| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            seed.to_be_bytes()[0] >> 2
        })
        .collect();
    let mut encoder = Encoder::new(look, Quality::High).unwrap();
    let mut coded = Vec::new();
    let mut sizes = String::new();
    for _ in 0..40 {
        encoder.encode(&noise, &mut coded).unwrap();
        write!(sizes, "{} ", coded.len()).unwrap();
    }
    let most = 136 * 1_048_576 / 480 * 110 / 100;
    assert!(coded.len() < most, "{sizes}");
}

// A picture in the simplest AVI file there is.
fn avi(look: &Look, coded: &[u8]) -> Vec<u8> {
    fn chunk(name: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = name.to_vec();
        out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        out.extend(body);
        out.resize(out.len().next_multiple_of(2), 0);
        out
    }
    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    let code = u32::from_le_bytes(*b"VMX1");
    let (w, h) = (
        u32::try_from(look.width).unwrap(),
        u32::try_from(look.height).unwrap(),
    );
    let size = u32::try_from(coded.len()).unwrap();
    let main = words(&[40_000, 0, 0, 16, 1, 0, 1, size, w, h, 0, 0, 0, 0]);
    let mut stream = b"vids".to_vec();
    stream.extend(words(&[
        code,
        0,
        0,
        0,
        1,
        25,
        0,
        1,
        size,
        u32::MAX,
        0,
        0,
        0,
    ]));
    let format = words(&[40, w, h, 1 | 24 << 16, code, w * h * 3, 0, 0, 0, 0]);
    let list = [
        &b"strl"[..],
        &chunk(*b"strh", &stream),
        &chunk(*b"strf", &format),
    ]
    .concat();
    let header = [
        &b"hdrl"[..],
        &chunk(*b"avih", &main),
        &chunk(*b"LIST", &list),
    ]
    .concat();
    let movie = [&b"movi"[..], &chunk(*b"00dc", coded)].concat();
    let all = [
        &b"AVI "[..],
        &chunk(*b"LIST", &header),
        &chunk(*b"LIST", &movie),
    ]
    .concat();
    chunk(*b"RIFF", &all)
}

// Compares with FFmpeg's own decoder where that is installed.
#[test]
fn ffmpeg_reads_the_same_picture() {
    let known = Command::new("ffmpeg")
        .args(["-hide_banner", "-decoders"])
        .output();
    if !known.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(" vmix ")) {
        eprintln!("skipped: no ffmpeg with this decoder");
        return;
    }
    for quality in [Quality::Low, Quality::High] {
        let look = look(1280, 720);
        let sent = picture(&look);
        let (mut coded, mut ours) = (Vec::new(), Vec::new());
        let mut encoder = Encoder::new(look, quality).unwrap();
        encoder.encode(&sent, &mut coded).unwrap();
        decode(&coded, &look, &mut ours).unwrap();
        let file = std::env::temp_dir().join(format!("mixora-omt-{}.avi", std::process::id()));
        fs::write(&file, avi(&look, &coded)).unwrap();
        let theirs = Command::new("ffmpeg")
            .args(["-v", "error", "-vcodec", "vmix", "-i"])
            .arg(&file)
            .args(["-vf", "scale=in_color_matrix=bt709:in_range=tv"])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .output()
            .unwrap();
        fs::remove_file(&file).unwrap();
        let problem = String::from_utf8_lossy(&theirs.stderr);
        assert_eq!(theirs.stdout.len(), ours.len(), "{problem}");
        let error = mean_error(&ours, &theirs.stdout);
        assert!(error < 1.5, "{quality:?}: {error}");
    }
}

#[test]
#[ignore = "a measurement, for release builds"]
fn speed() {
    for (width, height) in [(1920, 1080), (3840, 2160)] {
        let look = look(width, height);
        let sent = picture(&look);
        let (mut coded, mut back) = (Vec::new(), Vec::new());
        let mut encoder = Encoder::new(look, Quality::High).unwrap();
        let mut times = [std::time::Duration::ZERO; 2];
        for _ in 0..100 {
            let start = std::time::Instant::now();
            encoder.encode(&sent, &mut coded).unwrap();
            times[0] += start.elapsed();
            let start = std::time::Instant::now();
            decode(&coded, &look, &mut back).unwrap();
            times[1] += start.elapsed();
        }
        let [encode, decode] = times.map(|t| t / 100);
        println!(
            "{width}x{height}: encode {encode:?}, decode {decode:?}, {} bytes",
            coded.len()
        );
    }
}
