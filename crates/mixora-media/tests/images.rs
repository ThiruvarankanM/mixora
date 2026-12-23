use std::path::PathBuf;

use image::{ImageFormat, RgbaImage};
use mixora_media::{MediaError, load_image, save_image};

const PIXELS: [[u8; 4]; 4] = [
    [255, 0, 0, 255],
    [0, 255, 0, 255],
    [0, 0, 255, 255],
    [255, 255, 255, 255],
];

fn write(name: &str, format: ImageFormat) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let image = RgbaImage::from_raw(2, 2, PIXELS.concat()).unwrap();
    image.save_with_format(&path, format).unwrap();
    path
}

#[test]
fn lossless_formats_decode_exactly() {
    for (name, format) in [
        ("exact.png", ImageFormat::Png),
        ("exact.gif", ImageFormat::Gif),
        ("exact.webp", ImageFormat::WebP),
    ] {
        let frame = load_image(&write(name, format)).unwrap();
        assert_eq!((frame.width, frame.height), (2, 2), "{name}");
        assert_eq!(frame.rgba, PIXELS.concat(), "{name}");
    }
}

#[test]
fn jpeg_decodes_to_rgba() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("photo.jpg");
    let image = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 100, 50]));
    image.save_with_format(&path, ImageFormat::Jpeg).unwrap();
    let frame = load_image(&path).unwrap();
    assert_eq!(frame.rgba.len(), 8 * 8 * 4);
    let [r, g, b, a] = frame.rgba[..4] else {
        unreachable!()
    };
    assert!(r.abs_diff(200) < 8 && g.abs_diff(100) < 8 && b.abs_diff(50) < 8);
    assert_eq!(a, 255);
}

#[test]
fn format_comes_from_contents_not_extension() {
    let path = write("really-a-png.jpg", ImageFormat::Png);
    assert_eq!(load_image(&path).unwrap().rgba, PIXELS.concat());
}

#[test]
fn missing_and_corrupt_files_are_errors() {
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("nope.png");
    assert!(matches!(load_image(&missing), Err(MediaError::Io { .. })));

    let corrupt = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("corrupt.png");
    std::fs::write(&corrupt, b"\x89PNG\r\n\x1a\nnot really").unwrap();
    assert!(matches!(
        load_image(&corrupt),
        Err(MediaError::Decode { .. })
    ));
}

#[test]
fn a_saved_image_replaces_the_old_one_and_leaves_nothing_else() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("saved");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let png = dir.join("still.png");
    std::fs::write(&png, b"old").unwrap();
    save_image(&png, 2, 2, &PIXELS.concat()).unwrap();
    assert_eq!(load_image(&png).unwrap().rgba, PIXELS.concat());

    let jpeg = dir.join("still.JPG");
    save_image(&jpeg, 8, 8, &[200, 100, 50, 255].repeat(64)).unwrap();
    assert_eq!(
        image::guess_format(&std::fs::read(&jpeg).unwrap()).unwrap(),
        ImageFormat::Jpeg
    );

    let folder = dir.join("folder.png");
    std::fs::create_dir(&folder).unwrap();
    for path in [folder, dir.join("missing/still.png")] {
        let result = save_image(&path, 2, 2, &PIXELS.concat());
        assert!(matches!(result, Err(MediaError::Save { .. })), "{result:?}");
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
}
