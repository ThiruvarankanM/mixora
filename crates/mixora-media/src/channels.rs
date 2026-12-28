//! Single channels of a sound device, through a matrix in front of or behind all of them.

use gstreamer as gst;
use gstreamer::prelude::*;

use crate::SoundDevice;
use crate::video::{MICROPHONES, SPEAKERS, find_device};

/// Elements that play mono or stereo sound on the picked channels and leave the others silent.
pub(crate) fn sink(device: &SoundDevice) -> Result<Vec<gst::Element>, String> {
    let found = find_device(SPEAKERS, &device.name)?;
    let all = all_channels(&found, &device.channels)?;
    let element = found.create_element(None).map_err(|e| e.to_string())?;
    Ok(vec![
        matrix(&to_device(&device.channels, all.count))?,
        filter(&all.caps())?,
        element,
    ])
}

/// Elements that give the picked channels as stereo; one alone is heard on both sides.
/// With none picked, the device gives all it has if that can be mixed down.
pub(crate) fn source(device: &SoundDevice) -> Result<Vec<gst::Element>, String> {
    let found = find_device(MICROPHONES, &device.name)?;
    let element = found.create_element(None).map_err(|e| e.to_string())?;
    let all = all_channels(&found, &device.channels);
    let picked = match &all {
        _ if !device.channels.is_empty() => &device.channels[..],
        Ok(all) if !all.can_be_mixed() => &[1, 2],
        _ => return Ok(vec![element]),
    };
    let all = all?;
    let count = i32::from(all.count);
    let every = gst::Caps::builder("audio/x-raw")
        .field("channels", count)
        .build();
    Ok(vec![
        element,
        filter(&every)?,
        matrix(&from_device(picked, all.count))?,
        filter(&STEREO.caps())?,
    ])
}

const STEREO: Channels = Channels {
    count: 2,
    mask: Some(3),
};

struct Channels {
    count: u8,
    /// The speakers they belong to, if the device says so.
    mask: Option<u64>,
}

impl Channels {
    /// More than two channels need to say which speaker each belongs to.
    fn can_be_mixed(&self) -> bool {
        self.count <= 2 || self.mask.is_some_and(|mask| mask != 0)
    }

    fn caps(&self) -> gst::Caps {
        let caps = gst::Caps::builder("audio/x-raw").field("channels", i32::from(self.count));
        match (self.mask, self.count) {
            (Some(mask), _) => caps.field("channel-mask", gst::Bitmask::new(mask)).build(),
            (None, 1) => caps.build(),
            (None, 2) => STEREO.caps(),
            (None, _) => caps.field("channel-mask", gst::Bitmask::new(0)).build(),
        }
    }
}

fn all_channels(device: &gst::Device, picked: &[u8]) -> Result<Channels, String> {
    let caps = device.caps();
    // A device lists the way it really works first.
    let found = caps.iter().flat_map(|c| c.iter()).find_map(|s| {
        let count = u8::try_from(s.get::<i32>("channels").ok()?).ok()?;
        let mask = s.get::<gst::Bitmask>("channel-mask").ok().map(|m| m.0);
        Some(Channels { count, mask })
    });
    let all = found.ok_or("the device does not say how many channels it has")?;
    crate::within(picked, all.count)?;
    Ok(all)
}

/// One row for each channel of the device, which takes from the left and the right.
fn to_device(picked: &[u8], count: u8) -> Vec<Vec<f32>> {
    let row = |channel| match picked {
        [one] if *one == channel => vec![0.5, 0.5],
        [left, _] if *left == channel => vec![1.0, 0.0],
        [_, right] if *right == channel => vec![0.0, 1.0],
        _ => vec![0.0, 0.0],
    };
    (1..=count).map(row).collect()
}

/// A row for the left and one for the right, which take from the channels of the device.
fn from_device(picked: &[u8], count: u8) -> Vec<Vec<f32>> {
    let row = |picked: Option<&u8>| {
        (1..=count)
            .map(|channel| f32::from(u8::from(picked == Some(&channel))))
            .collect()
    };
    vec![row(picked.first()), row(picked.last())]
}

fn matrix(rows: &[Vec<f32>]) -> Result<gst::Element, String> {
    let rows = rows
        .iter()
        .map(|row| gst::Array::new(row.iter().copied()).to_send_value());
    gst::ElementFactory::make("audioconvert")
        .property("mix-matrix", gst::Array::from_values(rows))
        .build()
        .map_err(|e| e.to_string())
}

fn filter(caps: &gst::Caps) -> Result<gst::Element, String> {
    gst::ElementFactory::make("capsfilter")
        .property("caps", caps)
        .build()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gstreamer_app as gst_app;

    /// Sends one frame of sound through a matrix.
    fn through(rows: &[Vec<f32>], from: &Channels, to: &Channels, frame: &[f32]) -> Vec<f32> {
        crate::gst_init().unwrap();
        let with_format = |channels: &Channels| {
            let mut caps = channels.caps();
            let fields = caps.make_mut().structure_mut(0).unwrap();
            fields.set("format", "F32LE");
            fields.set("rate", 48_000);
            fields.set("layout", "interleaved");
            caps
        };
        let source = gst_app::AppSrc::builder().caps(&with_format(from)).build();
        let sink = gst_app::AppSink::builder()
            .caps(&with_format(to))
            .sync(false)
            .build();
        let chain = [
            source.clone().upcast(),
            matrix(rows).unwrap(),
            sink.clone().upcast(),
        ];
        let pipeline = gst::Pipeline::new();
        pipeline.add_many(&chain).unwrap();
        gst::Element::link_many(&chain).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let bytes = frame.iter().flat_map(|s| s.to_le_bytes());
        source
            .push_buffer(gst::Buffer::from_slice(bytes.collect::<Vec<_>>()))
            .unwrap();
        source.end_of_stream().unwrap();
        let sample = sink.pull_sample().unwrap();
        let data = sample.buffer().unwrap().map_readable().unwrap();
        let heard = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        drop(data);
        pipeline.set_state(gst::State::Null).unwrap();
        heard
    }

    const EIGHT: Channels = Channels {
        count: 8,
        mask: None,
    };

    #[test]
    fn a_mix_lands_only_on_the_picked_channels() {
        let play = |picked: &[u8]| through(&to_device(picked, 8), &STEREO, &EIGHT, &[0.5, -0.25]);
        assert_eq!(play(&[3, 4]), [0., 0., 0.5, -0.25, 0., 0., 0., 0.]);
        assert_eq!(play(&[8, 1]), [-0.25, 0., 0., 0., 0., 0., 0., 0.5]);
        assert_eq!(play(&[6]), [0., 0., 0., 0., 0., 0.125, 0., 0.]);
    }

    #[test]
    fn many_channels_without_speakers_cannot_be_mixed() {
        let can = |count, mask| Channels { count, mask }.can_be_mixed();
        assert!(can(1, None) && can(2, None) && can(6, Some(0x3f)));
        assert!(!can(16, None) && !can(16, Some(0)));
    }

    #[test]
    fn only_the_picked_channels_are_heard() {
        let frame = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let hear = |picked: &[u8]| through(&from_device(picked, 8), &EIGHT, &STEREO, &frame);
        assert_eq!(hear(&[7, 8]), [0.7, 0.8]);
        assert_eq!(hear(&[4, 3]), [0.4, 0.3]);
        assert_eq!(hear(&[5]), [0.5, 0.5]);
    }
}
