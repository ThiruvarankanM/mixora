//! Single channels of a sound device through the `PulseAudio` or `PipeWire` server, which
//! otherwise matches channels by speaker and leaves out those it finds no speaker for.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use libpulse_binding::callbacks::ListResult;
use libpulse_binding::channelmap::Map;
use libpulse_binding::context::{self, Context};
use libpulse_binding::def::BufferAttr;
use libpulse_binding::error::PAErr;
use libpulse_binding::mainloop::standard::{IterateResult, Mainloop};
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::{self, PeekResult, SeekMode, Stream};

use crate::SoundDevice;
use crate::audio::lock;

const RATE: u32 = 48_000;
const SAMPLE: usize = size_of::<f32>();
const PATIENCE: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(5);
/// How much sound the server keeps ahead, and how much may wait for it, in frames.
const AHEAD: usize = RATE as usize / 20;
const MAX_WAITING: usize = RATE as usize / 5;

/// Sound on its way to the server, only the picked channels.
type Waiting = Arc<Mutex<VecDeque<u8>>>;

enum Way {
    Play(Waiting),
    Capture,
}

/// An element that plays mono or stereo sound on the picked channels of a device.
pub(crate) fn sink(device: &SoundDevice) -> Result<Vec<gst::Element>, String> {
    let waiting = Waiting::default();
    let filled = waiting.clone();
    let frame = device.channels.len() * SAMPLE;
    let callbacks = gst_app::AppSinkCallbacks::builder()
        .new_sample(move |sink| {
            let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
            let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
            let data = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
            let mut waiting = lock(&filled);
            waiting.extend(data.iter());
            // A device slower than the show has to skip a little now and then.
            if waiting.len() > MAX_WAITING * frame {
                let extra = waiting.len() - AHEAD * frame;
                waiting.drain(..extra);
            }
            Ok(gst::FlowSuccess::Ok)
        })
        .build();
    let sink = gst_app::AppSink::builder()
        .caps(&caps(device))
        .callbacks(callbacks)
        .build();
    let sink = sink.upcast::<gst::Element>();
    start(device, &sink, Way::Play(waiting))?;
    Ok(vec![sink])
}

/// An element that gives the picked channels of a device.
pub(crate) fn source(device: &SoundDevice) -> Result<Vec<gst::Element>, String> {
    let source = gst_app::AppSrc::builder()
        .caps(&caps(device))
        .is_live(true)
        .do_timestamp(true)
        .format(gst::Format::Time)
        .build();
    source.set_property_from_str("leaky-type", "downstream");
    let source = source.upcast::<gst::Element>();
    start(device, &source, Way::Capture)?;
    Ok(vec![source])
}

fn caps(device: &SoundDevice) -> gst::Caps {
    gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("layout", "interleaved")
        .field("rate", RATE.cast_signed())
        .field("channels", i32::from(device.channels.len() > 1) + 1)
        .build()
}

/// Serves `element` on a thread of its own until it is gone.
fn start(device: &SoundDevice, element: &gst::Element, way: Way) -> Result<(), String> {
    let (reply, opened) = mpsc::channel();
    let (device, element) = (device.clone(), element.downgrade());
    thread::Builder::new()
        .name("mixora-pulse".into())
        .spawn(move || {
            let mut line = match Line::open(&device, &way) {
                Ok(line) => line,
                Err(error) => {
                    let _ = reply.send(Err(error));
                    return;
                }
            };
            let _ = reply.send(Ok(()));
            while let Some(element) = element.upgrade() {
                if let Err(error) = line.serve(&way, &element) {
                    gst::element_error!(element, gst::ResourceError::Failed, ["{error}"]);
                    return;
                }
                drop(element);
                thread::sleep(PAUSE);
            }
        })
        .map_err(|e| e.to_string())?;
    // Finding the device and opening the stream each have their own patience.
    opened
        .recv_timeout(4 * PATIENCE)
        .map_err(|_| "the sound server does not answer".to_owned())?
}

/// A stream with all channels of a device. The fields are in the order they have to close.
struct Line {
    stream: Stream,
    _context: Context,
    mainloop: Mainloop,
    picked: Vec<usize>,
    /// Bytes for one sample of every channel.
    frame: usize,
}

impl Line {
    fn open(device: &SoundDevice, way: &Way) -> Result<Self, String> {
        let mut mainloop = Mainloop::new().ok_or("no memory for the sound server")?;
        let mut context =
            Context::new(&mainloop, "Mixora").ok_or("no memory for the sound server")?;
        context
            .connect(None, context::FlagSet::NOFLAGS, None)
            .map_err(|e| format!("no sound server: {e}"))?;
        wait(&mut mainloop, || match context.get_state() {
            context::State::Ready => Some(Ok(())),
            context::State::Failed | context::State::Terminated => {
                Some(Err(format!("no sound server: {}", context.errno())))
            }
            _ => None,
        })?;
        let (name, map) = find(&mut mainloop, &context, &device.name, way)?;
        let count = u8::try_from(map.get().len()).unwrap_or(u8::MAX);
        crate::within(&device.channels, count)?;
        let spec = Spec {
            format: Format::F32le,
            rate: RATE,
            channels: count,
        };
        let frame = usize::from(count) * SAMPLE;
        let size = |frames| u32::try_from(frames * frame).unwrap_or(u32::MAX);
        let buffer = BufferAttr {
            maxlength: u32::MAX,
            tlength: size(AHEAD),
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: size(RATE as usize / 100),
        };
        // Channel 3 stays channel 3, and an unplugged device is an error instead of another one.
        let flags = stream::FlagSet::NO_REMAP_CHANNELS
            | stream::FlagSet::NO_REMIX_CHANNELS
            | stream::FlagSet::DONT_MOVE
            | stream::FlagSet::ADJUST_LATENCY;
        let mut stream = Stream::new(&mut context, "Mixora", &spec, Some(&map))
            .ok_or_else(|| text(context.errno()))?;
        match way {
            Way::Play(_) => stream.connect_playback(Some(&name), Some(&buffer), flags, None, None),
            Way::Capture => stream.connect_record(Some(&name), Some(&buffer), flags),
        }
        .map_err(text)?;
        wait(&mut mainloop, || match stream.get_state() {
            stream::State::Ready => Some(Ok(())),
            stream::State::Failed | stream::State::Terminated => Some(Err(text(context.errno()))),
            _ => None,
        })?;
        Ok(Self {
            stream,
            _context: context,
            mainloop,
            picked: device.channels.iter().map(|c| usize::from(c - 1)).collect(),
            frame,
        })
    }

    fn serve(&mut self, way: &Way, element: &gst::Element) -> Result<(), String> {
        turn(&mut self.mainloop)?;
        if self.stream.get_state() != stream::State::Ready {
            return Err("the device was disconnected".into());
        }
        match way {
            Way::Play(waiting) => self.play(waiting),
            Way::Capture => self.capture(element),
        }
    }

    fn play(&mut self, waiting: &Waiting) -> Result<(), String> {
        let room = self.stream.writable_size().unwrap_or(0) / self.frame;
        let sound = {
            let mut waiting = lock(waiting);
            let small = self.picked.len() * SAMPLE;
            let frames = room.min(waiting.len() / small);
            waiting.drain(..frames * small).collect::<Vec<_>>()
        };
        if sound.is_empty() {
            return Ok(());
        }
        let all = spread(&sound, &self.picked, self.frame);
        self.stream
            .write_copy(&all, 0, SeekMode::Relative)
            .map_err(text)
    }

    fn capture(&mut self, element: &gst::Element) -> Result<(), String> {
        let source = element.downcast_ref::<gst_app::AppSrc>();
        loop {
            let sound = match self.stream.peek().map_err(text)? {
                PeekResult::Empty => return Ok(()),
                PeekResult::Hole(size) => vec![0; size / self.frame * self.picked.len() * SAMPLE],
                PeekResult::Data(all) => gather(all, &self.picked, self.frame),
            };
            self.stream.discard().map_err(text)?;
            // Refused until the pipeline runs.
            if let Some(source) = source {
                let _ = source.push_buffer(gst::Buffer::from_slice(sound));
            }
        }
    }
}

/// Name and channels of the device described as `wanted`, or the default one if that is empty.
fn find(
    mainloop: &mut Mainloop,
    context: &Context,
    wanted: &str,
    way: &Way,
) -> Result<(String, Map), String> {
    let found = Rc::new(RefCell::new(None));
    let (noted, described) = (found.clone(), wanted.to_owned());
    // Called with every device, and with nothing at the end of the list.
    let note = move |device: Option<(String, String, Map)>| {
        let mut found = noted.borrow_mut();
        if found.is_some() {
            return;
        }
        match device {
            Some((name, description, map)) => {
                if described.is_empty() || described == description {
                    *found = Some(Ok((name, map)));
                }
            }
            None => *found = Some(Err("no such device".to_owned())),
        }
    };
    let name = |name: &Option<std::borrow::Cow<str>>| name.as_deref().unwrap_or("").to_owned();
    let devices = context.introspect();
    match way {
        Way::Play(_) => {
            let note = move |item: ListResult<&context::introspect::SinkInfo>| {
                note(match item {
                    ListResult::Item(i) => {
                        Some((name(&i.name), name(&i.description), i.channel_map))
                    }
                    ListResult::End | ListResult::Error => None,
                });
            };
            if wanted.is_empty() {
                devices.get_sink_info_by_name("@DEFAULT_SINK@", note);
            } else {
                devices.get_sink_info_list(note);
            }
        }
        Way::Capture => {
            let note = move |item: ListResult<&context::introspect::SourceInfo>| {
                note(match item {
                    ListResult::Item(i) => {
                        Some((name(&i.name), name(&i.description), i.channel_map))
                    }
                    ListResult::End | ListResult::Error => None,
                });
            };
            if wanted.is_empty() {
                devices.get_source_info_by_name("@DEFAULT_SOURCE@", note);
            } else {
                devices.get_source_info_list(note);
            }
        }
    }
    wait(mainloop, || found.borrow_mut().take())
}

/// Lets the sound server work until `done` has an answer.
fn wait<T>(
    mainloop: &mut Mainloop,
    mut done: impl FnMut() -> Option<Result<T, String>>,
) -> Result<T, String> {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        turn(mainloop)?;
        if let Some(answer) = done() {
            return answer;
        }
        thread::sleep(PAUSE);
    }
    Err("the sound server does not answer".into())
}

/// Handles everything that has arrived.
fn turn(mainloop: &mut Mainloop) -> Result<(), String> {
    loop {
        match mainloop.iterate(false) {
            IterateResult::Success(0) => return Ok(()),
            IterateResult::Success(_) => {}
            IterateResult::Quit(_) => return Err("the sound server is gone".into()),
            IterateResult::Err(e) => return Err(text(e)),
        }
    }
}

/// Its own `to_string` gives an `Option`.
fn text(error: PAErr) -> String {
    format!("{error}")
}

/// Puts sound with only the picked channels into frames of `frame` bytes with all of them.
fn spread(sound: &[u8], picked: &[usize], frame: usize) -> Vec<u8> {
    let small = picked.len() * SAMPLE;
    let mut all = vec![0; sound.len() / small * frame];
    for (from, to) in sound.chunks_exact(small).zip(all.chunks_exact_mut(frame)) {
        for (sample, channel) in from.as_chunks::<SAMPLE>().0.iter().zip(picked) {
            to[channel * SAMPLE..][..SAMPLE].copy_from_slice(sample);
        }
    }
    all
}

/// The picked channels of sound in frames of `frame` bytes.
fn gather(all: &[u8], picked: &[usize], frame: usize) -> Vec<u8> {
    all.chunks_exact(frame)
        .flat_map(|from| {
            picked
                .iter()
                .map(|channel| &from[channel * SAMPLE..][..SAMPLE])
        })
        .flatten()
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_channels_go_out_and_come_back() {
        let sound = (1..=16).collect::<Vec<u8>>();
        let all = spread(&sound, &[3, 1], 16);
        assert_eq!(all[..16], [0, 0, 0, 0, 5, 6, 7, 8, 0, 0, 0, 0, 1, 2, 3, 4]);
        assert_eq!(gather(&all, &[3, 1], 16), sound);
        assert_eq!(gather(&all, &[1], 16), [5, 6, 7, 8, 13, 14, 15, 16]);
    }
}
