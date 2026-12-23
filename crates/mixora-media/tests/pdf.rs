use std::fmt::Write;
use std::path::PathBuf;

use mixora_media::{MediaError, PdfPainter};

fn file(name: &str, contents: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, contents).unwrap();
    path
}

/// A file of 200 x 100 pages, each with its left half filled with a colour.
fn pdf(colors: &[&str]) -> String {
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned()];
    let kids: Vec<_> = (0..colors.len())
        .map(|i| format!("{} 0 R", 3 + 2 * i))
        .collect();
    objects.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {} /MediaBox [0 0 200 100] >>",
        kids.join(" "),
        colors.len()
    ));
    for (i, color) in colors.iter().enumerate() {
        let contents = 4 + 2 * i;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /Contents {contents} 0 R >>"
        ));
        let drawing = format!("{color} rg 0 0 100 100 re f");
        objects.push(format!(
            "<< /Length {} >>\nstream\n{drawing}\nendstream",
            drawing.len()
        ));
    }
    let mut text = "%PDF-1.4\n".to_owned();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (number, object) in (1..).zip(&objects) {
        writeln!(table, "{:010} 00000 n ", text.len()).unwrap();
        writeln!(text, "{number} 0 obj\n{object}\nendobj").unwrap();
    }
    let start = text.len();
    let size = objects.len() + 1;
    text + &table + &format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n")
}

#[test]
fn pages_fill_the_frame_on_white_paper() {
    let path = file("pages.pdf", &pdf(&["1 0 0", "0 0 1"]));
    let mut painter = PdfPainter::default();
    // Past the end shows the last page.
    for (page, color) in [
        (1, [255, 0, 0, 255]),
        (2, [0, 0, 255, 255]),
        (9, [0, 0, 255, 255]),
    ] {
        let (frame, pages) = painter.paint(&path, page, 640, 360).unwrap();
        assert_eq!((frame.width, frame.height, pages), (640, 320, 2));
        assert_eq!(frame.rgba.len(), 640 * 320 * 4);
        assert_eq!(frame.rgba[..4], color);
        assert_eq!(frame.rgba[frame.rgba.len() - 4..], [255; 4]);
    }
}

#[test]
fn a_file_that_changed_is_read_again() {
    let path = file("changes.pdf", &pdf(&["1 0 0"]));
    let mut painter = PdfPainter::default();
    assert_eq!(painter.paint(&path, 1, 64, 36).unwrap().1, 1);
    file("changes.pdf", &pdf(&["1 0 0", "0 0 1"]));
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    let handle = std::fs::File::options().write(true).open(&path).unwrap();
    handle.set_modified(later).unwrap();
    assert_eq!(painter.paint(&path, 1, 64, 36).unwrap().1, 2);
}

#[test]
fn files_that_cannot_be_shown_say_why() {
    let mut painter = PdfPainter::default();
    let missing = PathBuf::from("no such file.pdf");
    assert!(matches!(
        painter.paint(&missing, 1, 64, 36),
        Err(MediaError::Io { .. })
    ));
    for (name, contents) in [
        ("text.pdf", "Not a PDF".to_owned()),
        ("empty.pdf", pdf(&[])),
    ] {
        let error = painter.paint(&file(name, &contents), 1, 64, 36);
        assert!(matches!(error, Err(MediaError::Pdf { .. })), "{error:?}");
    }
}
