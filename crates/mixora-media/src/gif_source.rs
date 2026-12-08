use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gif::DisposalMethod;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

/// A source that decodes `path` one frame at a time as RGBA.
// GStreamer's GIF elements are unreliable: gifdec never emits frames, and libav 1.24 spins at the end of file.
pub(crate) fn source(path: &Path) -> Result<gst_app::AppSrc, String> {
    let gif = Gif::open(path)?;
    let caps = gst_video::VideoCapsBuilder::new()
        .format(gst_video::VideoFormat::Rgba)
        .width(i32::from(gif.width))
        .height(i32::from(gif.height))
        .framerate(gst::Fraction::new(0, 1))
        .build();
    let src = gst_app::AppSrc::builder()
        .caps(&caps)
        .format(gst::Format::Time)
        .stream_type(gst_app::AppStreamType::Seekable)
        .build();
    let gif = Arc::new(Mutex::new(gif));
    let seeking = gif.clone();
    src.set_callbacks(
        gst_app::AppSrcCallbacks::builder()
            .need_data(move |src, _| match lock(&gif).next() {
                Ok(Some(buffer)) => {
                    let _ = src.push_buffer(buffer);
                }
                Ok(None) => {
                    let _ = src.end_of_stream();
                }
                Err(e) => gst::element_error!(src, gst::StreamError::Decode, ("{}", e)),
            })
            .seek_data(move |_, time| {
                lock(&seeking)
                    .seek(gst::ClockTime::from_nseconds(time))
                    .is_ok()
            })
            .build(),
    );
    Ok(src)
}

struct Gif {
    path: PathBuf,
    decoder: gif::Decoder<BufReader<File>>,
    width: u16,
    height: u16,
    canvas: Vec<u8>,
    // How to clear the last frame's area before drawing the next one.
    dispose: Option<(DisposalMethod, [u16; 4], Option<Vec<u8>>)>,
    pts: gst::ClockTime,
    ready: Option<gst::Buffer>,
}

impl Gif {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let decoder = options
            .read_info(BufReader::new(file))
            .map_err(|e| e.to_string())?;
        let (width, height) = (decoder.width(), decoder.height());
        Ok(Self {
            path: path.to_owned(),
            decoder,
            width,
            height,
            canvas: vec![0; usize::from(width) * usize::from(height) * 4],
            dispose: None,
            pts: gst::ClockTime::ZERO,
            ready: None,
        })
    }

    fn next(&mut self) -> Result<Option<gst::Buffer>, String> {
        if let Some(buffer) = self.ready.take() {
            return Ok(Some(buffer));
        }
        let Some(duration) = self.draw_next()? else {
            return Ok(None);
        };
        let mut buffer = gst::Buffer::from_mut_slice(self.canvas.clone());
        let meta = buffer.get_mut().expect("a new buffer is writable");
        meta.set_pts(self.pts);
        meta.set_duration(duration);
        self.pts += duration;
        Ok(Some(buffer))
    }

    /// Restarts and skips to the frame showing at `time`.
    fn seek(&mut self, time: gst::ClockTime) -> Result<(), String> {
        *self = Self::open(&self.path)?;
        while let Some(buffer) = self.next()? {
            if self.pts > time {
                self.ready = Some(buffer);
                break;
            }
        }
        Ok(())
    }

    /// Composites the next frame onto the canvas and returns how long it shows.
    fn draw_next(&mut self) -> Result<Option<gst::ClockTime>, String> {
        let canvas_width = usize::from(self.width);
        match self.dispose.take() {
            Some((DisposalMethod::Background, [left, top, width, height], _)) => {
                for y in top..top.saturating_add(height).min(self.height) {
                    let row = usize::from(y) * canvas_width;
                    let start = (row + usize::from(left)) * 4;
                    let end = (row + usize::from(left.saturating_add(width).min(self.width))) * 4;
                    self.canvas[start..end].fill(0);
                }
            }
            Some((DisposalMethod::Previous, _, Some(previous))) => self.canvas = previous,
            _ => {}
        }
        let Some(frame) = self.decoder.read_next_frame().map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let previous = (frame.dispose == DisposalMethod::Previous).then(|| self.canvas.clone());
        let frame_width = usize::from(frame.width);
        for (y, line) in frame.buffer.chunks(frame_width * 4).enumerate() {
            let canvas_y = usize::from(frame.top) + y;
            if canvas_y >= usize::from(self.height) {
                break;
            }
            for (x, pixel) in line.chunks(4).enumerate() {
                let canvas_x = usize::from(frame.left) + x;
                if canvas_x < canvas_width && pixel[3] != 0 {
                    let at = (canvas_y * canvas_width + canvas_x) * 4;
                    self.canvas[at..at + 4].copy_from_slice(pixel);
                }
            }
        }
        self.dispose = Some((
            frame.dispose,
            [frame.left, frame.top, frame.width, frame.height],
            previous,
        ));
        // Browsers show frames with almost no delay for 100 ms, and GIFs are made to match.
        let delay = if frame.delay < 2 { 10 } else { frame.delay };
        Ok(Some(gst::ClockTime::from_mseconds(u64::from(delay) * 10)))
    }
}

fn lock(gif: &Mutex<Gif>) -> std::sync::MutexGuard<'_, Gif> {
    gif.lock().unwrap_or_else(PoisonError::into_inner)
}
