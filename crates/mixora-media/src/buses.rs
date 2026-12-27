use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::audio::{AudioFeed, MIX_LATENCY_NS, Mix, Tap, caps, lock};
use crate::loudness::LoudnessMeter;
use crate::returns::Voice;
use crate::{Effects, Level, Listener, Loudness, MediaError, Return, Sound, SoundDevice};

/// How often a sound device that failed is tried again and the others are checked.
const DEVICE_CHECK: Duration = Duration::from_secs(2);
// Room for a copy of the mix to reach the device on time.
const PLAYER_LATENCY_NS: u64 = MIX_LATENCY_NS + 20_000_000;
const STUCK_NS: u64 = 1_000_000_000;

/// A mix other than the master.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum MixId {
    Bus(u32),
    /// What the guest in this strip hears.
    Return(u32),
    /// Only this strip as it came in, kept while an output takes it.
    Input(u32),
}

/// What should be set up beside the master mix. A worker thread makes it so.
#[derive(Debug, Default)]
struct Wanted {
    /// The buses of each input, one bit per bus.
    routes: HashMap<u32, u32>,
    delays: HashMap<u32, u32>,
    gains: HashMap<u32, f32>,
    devices: BTreeMap<u32, SoundDevice>,
    returns: Vec<Return>,
}

impl Wanted {
    /// The strips each mix is made of.
    fn copies(&self) -> HashSet<(MixId, u32)> {
        let on = |bus: u32| {
            self.routes
                .iter()
                .filter(move |(_, set)| **set & (1 << bus) != 0)
        };
        let buses =
            (1..u32::BITS).flat_map(|bus| on(bus).map(move |(&key, _)| (MixId::Bus(bus), key)));
        let returns = self.returns.iter().flat_map(|r| {
            let others = on(r.bus).filter(|(key, _)| **key != r.key);
            others.map(|(&key, _)| (MixId::Return(r.key), key))
        });
        buses.chain(returns).collect()
    }

    fn gain(&self, mix: MixId) -> Option<f32> {
        let bus = match mix {
            MixId::Bus(bus) => bus,
            MixId::Return(guest) => self.returns.iter().find(|r| r.key == guest)?.bus,
            MixId::Input(_) => return None,
        };
        self.gains.get(&bus).copied()
    }
}

/// Keeps the mix it copies from alive.
#[derive(Debug)]
pub(crate) struct MixTap {
    _tap: Tap,
    _mix: Arc<Mix>,
}

#[derive(Debug)]
struct Shared {
    master: Arc<Mix>,
    /// Started when first used.
    others: Mutex<HashMap<MixId, Arc<Mix>>>,
    loudness: Mutex<HashMap<u32, LoudnessMeter>>,
    /// Held while a mix starts, so nobody waits for `others` meanwhile.
    starting: Mutex<()>,
    wanted: Mutex<Wanted>,
    errors: Mutex<BTreeMap<u32, String>>,
}

/// Mixes the inputs into a master bus and others beside it, and plays them on sound devices.
#[derive(Debug)]
pub struct AudioMixer {
    shared: Arc<Shared>,
    play: bool,
    wake: Sender<()>,
}

impl AudioMixer {
    pub const MASTER: u32 = 0;

    /// Starts the master bus; `play` allows sound devices and sends it to the system's default one.
    pub fn new(play: bool) -> Result<Self, MediaError> {
        let master = Mix::new()?;
        let loudness = HashMap::from([(Self::MASTER, master.loudness()?)]);
        let shared = Arc::new(Shared {
            master: Arc::new(master),
            others: Mutex::default(),
            loudness: Mutex::new(loudness),
            starting: Mutex::default(),
            wanted: Mutex::default(),
            errors: Mutex::default(),
        });
        let (wake, woken) = mpsc::channel();
        let worker = Worker {
            shared: shared.clone(),
            copies: HashMap::new(),
            players: BTreeMap::new(),
            voices: HashMap::new(),
        };
        thread::Builder::new()
            .name("mixora-audio-buses".into())
            .spawn(move || worker.run(&woken))
            .map_err(|e| MediaError::Audio(e.to_string()))?;
        let mixer = Self { shared, play, wake };
        mixer.set_device(Self::MASTER, Some(SoundDevice::default()));
        Ok(mixer)
    }

    /// Adds a strip for `key` at unity gain, replacing any strip it had.
    pub fn add(&self, key: u32) -> Result<AudioFeed, MediaError> {
        let feed = self.shared.master.add(key)?;
        lock(&self.shared.wanted).routes.entry(key).or_insert(1);
        self.wake();
        Ok(feed)
    }

    pub fn remove(&self, key: u32) {
        self.shared.master.remove(key);
        lock(&self.shared.wanted).delays.remove(&key);
        self.wake();
    }

    fn wake(&self) {
        let _ = self.wake.send(());
    }

    /// Sets a strip's amplitude factor, 1.0 for unity.
    pub fn set_gain(&self, key: u32, gain: f32) {
        self.shared.master.set_gain(key, gain);
    }

    pub fn set_effects(&self, key: u32, effects: Effects) {
        self.shared.master.set_effects(key, effects);
    }

    /// Plays a strip's audio this much later.
    pub fn set_delay(&self, key: u32, delay_ms: u32) {
        self.shared.master.set_delay(key, delay_ms);
        if lock(&self.shared.wanted).delays.insert(key, delay_ms) != Some(delay_ms) {
            self.wake();
        }
    }

    /// Puts a strip on the buses whose bits are set; bit 0 is the master.
    pub fn set_buses(&self, key: u32, buses: u32) {
        self.shared.master.set_heard(key, buses & 1 != 0);
        if lock(&self.shared.wanted).routes.insert(key, buses) != Some(buses) {
            self.wake();
        }
    }

    /// Who hears a bus without themselves.
    pub fn set_returns(&self, returns: Vec<Return>) {
        let mut wanted = lock(&self.shared.wanted);
        if wanted.returns != returns {
            wanted.returns = returns;
            self.wake();
        }
    }

    /// Sets the amplitude factor of a whole bus.
    pub fn set_bus_gain(&self, bus: u32, gain: f32) {
        if bus == Self::MASTER {
            self.shared.master.set_master_gain(gain);
        }
        if lock(&self.shared.wanted).gains.insert(bus, gain) != Some(gain) {
            self.wake();
        }
    }

    /// Plays a bus on a sound device, or nowhere.
    pub fn set_device(&self, bus: u32, device: Option<SoundDevice>) {
        if !self.play {
            return;
        }
        let mut wanted = lock(&self.shared.wanted);
        if wanted.devices.get(&bus) == device.as_ref() {
            return;
        }
        match device {
            Some(device) => wanted.devices.insert(bus, device),
            None => wanted.devices.remove(&bus),
        };
        self.wake();
    }

    /// Why each bus that should be heard on a device is not.
    pub fn device_errors(&self) -> BTreeMap<u32, String> {
        lock(&self.shared.errors).clone()
    }

    /// The strip's level after its fader; silent until it has played.
    pub fn level(&self, key: u32) -> Level {
        self.shared.master.level(key)
    }

    /// The master bus's level.
    pub fn master_level(&self) -> Level {
        self.shared.master.master_level()
    }

    /// The level of a bus after its fader; silent until it is used.
    pub fn bus_level(&self, bus: u32) -> Level {
        if bus == Self::MASTER {
            return self.master_level();
        }
        lock(&self.shared.others)
            .get(&MixId::Bus(bus))
            .map_or(Level::SILENT, |mix| mix.master_level())
    }

    /// The loudness of a bus after its fader; empty until it is used.
    pub fn loudness(&self, bus: u32) -> Loudness {
        lock(&self.shared.loudness)
            .get(&bus)
            .map_or_default(LoudnessMeter::reading)
    }

    /// Starts measuring the loudness of a bus from now.
    pub fn reset_loudness(&self, bus: u32) {
        if let Some(meter) = lock(&self.shared.loudness).get(&bus) {
            meter.reset();
        }
    }

    /// Copies `sound` into `feed` until the returned tap is dropped.
    pub(crate) fn tap(&self, sound: Sound, feed: AudioFeed) -> Result<MixTap, MediaError> {
        let mix = match sound {
            Sound::Bus(bus) => self.shared.mix(bus)?,
            Sound::Input(key) => self.shared.other(MixId::Input(key))?,
        };
        self.wake();
        Ok(MixTap {
            _tap: mix.tap(feed)?,
            _mix: mix,
        })
    }
}

impl Shared {
    fn mix(&self, bus: u32) -> Result<Arc<Mix>, MediaError> {
        if bus == AudioMixer::MASTER {
            return Ok(self.master.clone());
        }
        self.other(MixId::Bus(bus))
    }

    fn other(&self, id: MixId) -> Result<Arc<Mix>, MediaError> {
        let _starting = lock(&self.starting);
        if let Some(mix) = lock(&self.others).get(&id) {
            return Ok(mix.clone());
        }
        let mix = Arc::new(Mix::new()?);
        if let Some(gain) = lock(&self.wanted).gain(id) {
            mix.set_master_gain(gain);
        }
        if let MixId::Bus(bus) = id {
            lock(&self.loudness).insert(bus, mix.loudness()?);
        }
        lock(&self.others).insert(id, mix.clone());
        Ok(mix)
    }
}

/// Starts buses and opens sound devices, which can take too long for the render thread.
struct Worker {
    shared: Arc<Shared>,
    /// Copies of the inputs' sound, by bus and input.
    copies: HashMap<(MixId, u32), Tap>,
    players: BTreeMap<u32, Player>,
    /// By guest; `None` could not start.
    voices: HashMap<u32, (Listener, Option<Voice>)>,
}

impl Worker {
    fn run(mut self, woken: &mpsc::Receiver<()>) {
        loop {
            match woken.recv_timeout(DEVICE_CHECK) {
                Ok(()) => while woken.try_recv().is_ok() {},
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.route();
            self.speak();
            self.play();
        }
    }

    fn route(&mut self) {
        let (mut wanted, delays) = {
            let wanted = lock(&self.shared.wanted);
            (wanted.copies(), wanted.delays.clone())
        };
        let unused = lock(&self.shared.others)
            .extract_if(|id, mix| matches!(id, MixId::Input(_)) && Arc::strong_count(mix) == 1)
            .collect::<Vec<_>>();
        drop(unused);
        wanted.extend(lock(&self.shared.others).keys().filter_map(|&id| match id {
            MixId::Input(key) => Some((id, key)),
            _ => None,
        }));
        let master = self.shared.master.clone();
        let shared = self.shared.clone();
        let source = |id, key| match id {
            MixId::Input(_) => master.strip_input(key),
            _ => master.strip_output(key),
        };
        self.copies.retain(|&(id, key), copy| {
            let current = source(id, key);
            let keep = wanted.contains(&(id, key)) && current.is_some_and(|pad| copy.is_from(&pad));
            if !keep && let Some(mix) = lock(&shared.others).get(&id).cloned() {
                mix.remove(key);
            }
            keep
        });
        for (id, key) in wanted {
            if !self.copies.contains_key(&(id, key))
                && let Some(pad) = source(id, key)
                && let Ok(mix) = shared.other(id)
                && let Ok(copy) = mix.add(key).and_then(|feed| master.copy(pad, feed))
            {
                self.copies.insert((id, key), copy);
            }
        }
        let others = lock(&shared.others).clone();
        for (id, mix) in others {
            for (&key, &delay) in &delays {
                mix.set_delay(key, delay);
            }
            let gain = lock(&shared.wanted).gain(id);
            if let Some(gain) = gain {
                mix.set_master_gain(gain);
            }
        }
    }

    fn speak(&mut self) {
        let returns = lock(&self.shared.wanted).returns.clone();
        self.voices.retain(|&guest, (listener, _)| {
            returns
                .iter()
                .any(|r| r.key == guest && r.listener == *listener)
        });
        let gone = lock(&self.shared.others)
            .extract_if(|id, _| matches!(id, MixId::Return(guest) if !returns.iter().any(|r| r.key == *guest)))
            .collect::<Vec<_>>();
        drop(gone);
        for Return { key, listener, .. } in returns {
            if self.voices.contains_key(&key) {
                continue;
            }
            let mix = self.shared.other(MixId::Return(key));
            let voice = mix
                .and_then(|mix| Voice::open(&mix, &listener))
                .inspect_err(|e| eprintln!("a guest cannot hear the show: {e}"))
                .ok();
            self.voices.insert(key, (listener, voice));
        }
    }

    fn play(&mut self) {
        let wanted = lock(&self.shared.wanted).devices.clone();
        self.players
            .retain(|bus, player| wanted.get(bus) == Some(&player.device));
        let before = lock(&self.shared.errors).clone();
        let mut errors = BTreeMap::new();
        for (bus, device) in wanted {
            if let Some(error) = self.players.get(&bus).and_then(Player::error) {
                self.players.remove(&bus);
                errors.insert(bus, error);
                continue;
            }
            if self.players.contains_key(&bus) {
                continue;
            }
            let opened = self
                .shared
                .mix(bus)
                .and_then(|mix| Player::open(&mix, device));
            match opened {
                Ok(player) => {
                    self.players.insert(bus, player);
                    // A device that failed has to last until the next check.
                    if let Some(error) = before.get(&bus) {
                        errors.insert(bus, error.clone());
                    }
                }
                Err(error) => {
                    errors.insert(bus, error.to_string());
                }
            }
        }
        *lock(&self.shared.errors) = errors;
    }
}

/// Plays a copy of a bus on a sound device.
#[derive(Debug)]
struct Player {
    device: SoundDevice,
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    _copy: Tap,
}

impl Player {
    fn open(mix: &Mix, device: SoundDevice) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Audio(e.to_string());
        let make = |factory: &str| {
            gst::ElementFactory::make(factory)
                .build()
                .map_err(|e| fail(&e))
        };
        let failed = |e| fail(&format!("{}: {e}", device.name));
        let output = if !device.channels.is_empty() {
            crate::channels::sink(&device).map_err(failed)?
        } else if device.name.is_empty() {
            vec![make("autoaudiosink")?]
        } else {
            vec![crate::video::audio_sink(&device.name).map_err(failed)?]
        };
        let src = gst_app::AppSrc::builder()
            .caps(&caps())
            .is_live(true)
            .format(gst::Format::Time)
            .min_latency(PLAYER_LATENCY_NS.cast_signed())
            .build();
        src.set_property("max-bytes", 0_u64);
        src.set_property("max-time", 2 * STUCK_NS);
        src.set_property_from_str("leaky-type", "downstream");
        let queue = make("queue")?;
        queue.set_property("max-size-time", 4 * MIX_LATENCY_NS);
        let mut chain = vec![
            src.clone().upcast(),
            queue,
            make("audioconvert")?,
            make("audioresample")?,
        ];
        chain.extend(output);
        let pipeline = gst::Pipeline::new();
        // The mix keeps time, so the device has to follow it.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        pipeline
            .add_many(&chain)
            .and_then(|()| gst::Element::link_many(&chain))
            .map_err(|e| fail(&e))?;
        let started = pipeline.set_state(gst::State::Playing);
        let copy = started
            .map_err(|e| {
                let reason = error_on(&pipeline).unwrap_or_else(|| e.to_string());
                fail(&reason)
            })
            .and_then(|_| mix.tap(AudioFeed::new(src.clone())));
        match copy {
            Ok(copy) => Ok(Self {
                device,
                pipeline,
                src,
                _copy: copy,
            }),
            Err(error) => {
                let _ = pipeline.set_state(gst::State::Null);
                Err(error)
            }
        }
    }

    fn error(&self) -> Option<String> {
        let stuck = self.src.property::<u64>("current-level-time") > STUCK_NS;
        error_on(&self.pipeline)
            .or_else(|| stuck.then(|| "the sound device stopped taking sound".to_owned()))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

fn error_on(pipeline: &gst::Pipeline) -> Option<String> {
    let bus = pipeline.bus()?;
    while let Some(message) = bus.pop() {
        if let gst::MessageView::Error(e) = message.view() {
            return Some(e.error().to_string());
        }
    }
    None
}
