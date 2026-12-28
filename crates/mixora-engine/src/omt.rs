use std::collections::{BTreeMap, HashSet, VecDeque};
use std::mem;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use mixora_core::{Feed, InputId, Show};
use mixora_media::{MediaError, OmtOutput, OmtStats, Sound};
use mixora_render::{Output, PendingFrame, Readback};

use crate::Engine;

const MAX_PENDING: usize = 3;

/// The pictures of the show that OMT programs can receive. Nothing here makes a frame wait.
#[derive(Debug, Default)]
pub(crate) struct Offers {
    offers: BTreeMap<Feed, Offer>,
    /// A new source may only take the name of an old one once that is gone.
    closing: Vec<JoinHandle<()>>,
    /// Not announced on the network.
    pub hidden: bool,
}

#[derive(Debug)]
struct Offer {
    name: String,
    opening: Option<JoinHandle<Result<OmtOutput, MediaError>>>,
    output: Option<OmtOutput>,
    readback: Readback,
    pending: VecDeque<(Instant, PendingFrame)>,
}

impl Offer {
    fn close(self) {
        // Drops the output that was still being opened.
        let _ = self.opening.map(JoinHandle::join);
    }

    fn is_watched(&self) -> bool {
        self.output.as_ref().is_some_and(OmtOutput::is_watched)
    }
}

impl Offers {
    pub fn stats(&self) -> BTreeMap<Feed, OmtStats> {
        let open = self.offers.iter();
        open.filter_map(|(&feed, offer)| Some((feed, offer.output.as_ref()?.stats())))
            .collect()
    }

    fn watched(&self) -> impl Iterator<Item = Feed> {
        let watched = self.offers.iter().filter(|(_, offer)| offer.is_watched());
        watched.map(|(&feed, _)| feed)
    }
}

/// What the source is called on the network.
fn name(show: &Show, feed: Feed) -> String {
    let what = match feed {
        Feed::Program => "Program",
        Feed::Preview => "Preview",
        Feed::Multiview => "Multiview",
        Feed::Input { input } => {
            let name = show.input(input).map_or("", |i| i.name.as_str());
            let mut earlier = show.inputs().iter().take_while(|i| i.id != input);
            let taken = ["Program", "Preview", "Multiview"].contains(&name)
                || earlier.any(|i| i.name == name);
            if taken {
                return format!("Mixora {name} {input}");
            }
            name
        }
    };
    format!("Mixora {what}")
}

fn sound(feed: Feed) -> Option<Sound> {
    match feed {
        Feed::Program => Some(Sound::Bus(0)),
        Feed::Input { input } => Some(Sound::Input(input.0)),
        Feed::Preview | Feed::Multiview => None,
    }
}

impl Engine {
    /// Keeps OMT outputs off the network: only programs on this computer reach them, by port.
    #[must_use]
    pub fn hide_omt(mut self) -> Self {
        self.omt.hidden = true;
        self
    }

    /// The inputs whose pictures OMT programs receive now.
    pub(crate) fn offered_inputs(&self) -> HashSet<InputId> {
        let mut inputs = HashSet::new();
        for feed in self.omt.watched() {
            match feed {
                Feed::Program => {}
                Feed::Preview => inputs.extend(self.show.preview_composition().inputs()),
                Feed::Multiview => inputs.extend(self.show.inputs().iter().map(|i| i.id)),
                Feed::Input { input } => drop(inputs.insert(input)),
            }
        }
        inputs
    }

    pub(crate) fn serve_omt(&mut self, captured: Instant) {
        if self.omt.offers.is_empty() && self.show.omt_outputs().is_empty() {
            return;
        }
        self.open_and_close_omt();
        let mut failures = self.deliver_omt();
        self.capture_omt(captured);
        for (feed, offer) in &mut self.omt.offers {
            if let Some(opening) = offer.opening.take_if(|o| o.is_finished()) {
                match opening.join() {
                    Ok(Ok(output)) => offer.output = Some(output),
                    Ok(Err(e)) => failures.push((*feed, e.to_string())),
                    Err(_) => failures.push((*feed, "it stopped unexpectedly".into())),
                }
            }
        }
        for (feed, error) in failures {
            let ended = self.show.end_omt_output(feed, Some(error));
            self.publish(ended.as_slice());
        }
    }

    fn open_and_close_omt(&mut self) {
        let wanted = self.show.omt_outputs().iter();
        let mut wanted: BTreeMap<_, _> = wanted.map(|&f| (f, name(&self.show, f))).collect();
        let omt = &mut self.omt;
        let gone = omt
            .offers
            .extract_if(.., |feed, offer| wanted.get(feed) != Some(&offer.name));
        let gone = gone.map(|(_, offer)| thread::spawn(move || offer.close()));
        omt.closing.extend(gone);
        wanted.retain(|feed, _| !omt.offers.contains_key(feed));
        for (feed, name) in wanted {
            let earlier = mem::take(&mut omt.closing);
            let (title, audio, announced) = (name.clone(), self.audio.clone(), !omt.hidden);
            let opening = thread::spawn(move || {
                for closing in earlier {
                    let _ = closing.join();
                }
                let sound = audio.as_deref().zip(sound(feed));
                OmtOutput::open(&title, sound, announced)
            });
            let offer = Offer {
                name,
                opening: Some(opening),
                output: None,
                readback: Readback::default(),
                pending: VecDeque::new(),
            };
            omt.offers.insert(feed, offer);
        }
    }

    /// Hands over the frames the GPU has finished, and returns what went wrong.
    fn deliver_omt(&mut self) -> Vec<(Feed, String)> {
        let spec = self.spec();
        let mut failures = Vec::new();
        for (&feed, offer) in &mut self.omt.offers {
            while let Some((_, frame)) = offer.pending.front_mut()
                && frame.is_ready()
                && let Some((captured, frame)) = offer.pending.pop_front()
            {
                match (frame.resolve(), &offer.output) {
                    (Ok(frame), Some(output)) => output.show(frame, spec, captured),
                    (Ok(_), None) => {}
                    (Err(e), _) => failures.push((feed, e.to_string())),
                }
            }
        }
        failures
    }

    fn capture_omt(&mut self, captured: Instant) {
        let watched: Vec<_> = self.omt.watched().collect();
        let previewed = |feed: &Feed| matches!(feed, Feed::Preview | Feed::Multiview);
        if self.program_only && watched.iter().any(previewed) {
            let preview = self.show.preview_composition();
            let inputs = self.show.inputs();
            self.renderer.render(Output::Preview, &preview, inputs);
        }
        if watched.contains(&Feed::Multiview) {
            self.write_labels();
        }
        for feed in watched {
            let pieces = match feed {
                Feed::Multiview => self.multiview_pieces(),
                _ => Vec::new(),
            };
            let Some(offer) = self.omt.offers.get_mut(&feed) else {
                continue;
            };
            if offer.pending.len() == MAX_PENDING {
                continue;
            }
            let (inputs, readback) = (self.show.inputs(), &offer.readback);
            let frame = match feed {
                Feed::Program => self.renderer.capture(Output::Program, readback),
                Feed::Preview => self.renderer.capture(Output::Preview, readback),
                Feed::Multiview => self.renderer.submit_pieces(&pieces, inputs, readback),
                Feed::Input { input } => {
                    let picture = self.show.input_composition(input);
                    self.renderer.submit_input(&picture, inputs, readback)
                }
            };
            offer.pending.push_back((captured, frame));
        }
    }
}

#[cfg(test)]
mod tests {
    use mixora_core::{Action, InputSource, Rgba, VideoFormat};

    use super::*;

    #[test]
    fn sources_have_names_of_their_own() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["Camera", "Camera", "Program"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let feeds = (1..=3).map(|id| Feed::Input { input: InputId(id) });
        let names: HashSet<_> = feeds
            .chain([Feed::Program])
            .map(|feed| name(&show, feed))
            .collect();
        assert!(names.contains("Mixora Camera") && names.contains("Mixora Program"));
        assert_eq!(names.len(), 4, "{names:?}");
    }
}
