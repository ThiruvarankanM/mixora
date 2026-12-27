use eframe::egui::{self, Sense};
use mixora_core::{
    Action, InputId, OverlayEffect, Playback, Show, Step, TransitionKind, Trigger, Variable,
};
use serde_json::{Map, Value, json};

use crate::app::{KINDS, drop_down, kind_name};
use crate::variables::{Conditions, parse};

/// What can start an automation: how it reads, the event and its field for an input.
const STARTS: [(&str, &str, Option<&str>); 11] = [
    ("I run it", "", None),
    ("an input goes on air", "program_changed", Some("to")),
    ("an input leaves the air", "program_changed", Some("from")),
    ("a countdown ends", "timer_ended", Some("input")),
    ("a playlist ends", "playlist_ended", Some("input")),
    ("an input fails", "input_failed", Some("input")),
    ("an input works again", "input_recovered", Some("input")),
    ("recording starts", "recording_started", None),
    ("recording stops", "recording_stopped", None),
    ("the stream starts", "streaming_started", None),
    ("the stream stops", "streaming_stopped", None),
];
const ON_AIR: usize = 1;
const LONGEST_WAIT: f64 = 3600.0;

#[expect(clippy::large_enum_variant, reason = "there are only a few")]
#[derive(Debug, Clone, PartialEq)]
enum Block {
    Wait(u32),
    Do(Action),
}

#[expect(clippy::large_enum_variant, reason = "there are only a few")]
#[derive(Debug, Clone)]
enum Dragged {
    New(&'static str, Block),
    /// From this place in the list.
    Moved(usize),
}

/// Builds one trigger out of blocks.
#[derive(Debug)]
pub struct Builder {
    /// Everything but the actions, which are the blocks.
    trigger: Trigger,
    blocks: Vec<Block>,
    new: bool,
    conditions: Conditions,
}

impl Builder {
    pub fn new() -> Self {
        let mut builder = Self::edit(&Trigger {
            name: String::new(),
            when: Map::new(),
            cancel_when: Map::new(),
            delay_ms: 0,
            only_if: Vec::new(),
            actions: Vec::new(),
        });
        builder.new = true;
        builder
    }

    pub fn edit(trigger: &Trigger) -> Self {
        Self {
            blocks: blocks(&trigger.actions),
            trigger: Trigger {
                actions: Vec::new(),
                ..trigger.clone()
            },
            new: false,
            conditions: Conditions::new(trigger.name.clone()),
        }
    }

    /// Returns the finished trigger, and whether to stay open.
    pub fn window(&mut self, ctx: &egui::Context, show: &Show) -> (Option<Trigger>, bool) {
        let (mut open, mut done) = (true, None);
        let mut cancelled = false;
        egui::Window::new("Automation")
            .open(&mut open)
            .default_width(620.0)
            .show(ctx, |ui| {
                if self.new {
                    let name = egui::TextEdit::singleline(&mut self.trigger.name);
                    ui.add(name.hint_text("Automation name"));
                } else {
                    ui.strong(&self.trigger.name);
                }
                ui.separator();
                ui.horizontal(|ui| start(ui, &mut self.trigger, show));
                ui.collapsing(format!("Only if ({})", self.trigger.only_if.len()), |ui| {
                    if let Some(changed) = self.conditions.ui(ui, show, &self.trigger) {
                        self.trigger = changed;
                    }
                });
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| self.palette(ui, show));
                    ui.add_space(8.0);
                    ui.vertical(|ui| self.list(ui, show));
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let name = self.trigger.name.trim();
                    let taken = self.new && show.triggers().iter().any(|t| t.name == name);
                    let ready = !name.is_empty() && !taken && !self.blocks.is_empty();
                    let save = ui.add_enabled(ready, egui::Button::new("Save"));
                    let why = if taken {
                        "Another one has this name"
                    } else {
                        "Give it a name and at least one block"
                    };
                    if save.on_disabled_hover_text(why).clicked() {
                        done = Some(Trigger {
                            actions: steps(&self.blocks),
                            ..self.trigger.clone()
                        });
                    }
                    cancelled = ui.button("Cancel").clicked();
                });
            });
        let stay = open && !cancelled && done.is_none();
        (done, stay)
    }

    fn palette(&mut self, ui: &mut egui::Ui, show: &Show) {
        ui.set_width(130.0);
        ui.label("Blocks");
        let room = height(ui);
        egui::ScrollArea::vertical()
            .id_salt("palette")
            .max_height(room)
            .show(ui, |ui| {
                for (name, block) in offers(show) {
                    let button = egui::Button::new(name).sense(Sense::click_and_drag());
                    let button = ui.add(button).on_hover_text("Click to add, or drag");
                    if button.clicked() {
                        self.blocks.push(block);
                    } else {
                        button.dnd_set_drag_payload(Dragged::New(name, block));
                    }
                }
            });
    }

    fn list(&mut self, ui: &mut egui::Ui, show: &Show) {
        ui.label("Do this, from top to bottom");
        let (mut rows, mut removed) = (Vec::new(), None);
        let room = height(ui);
        let area = egui::ScrollArea::vertical()
            .id_salt("blocks")
            .max_height(room)
            .auto_shrink(false)
            .show(ui, |ui| {
                for (index, block) in self.blocks.iter_mut().enumerate() {
                    let row = egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.push_id(index, |ui| row(ui, index, block, show)).inner
                    });
                    if row.inner {
                        removed = Some(index);
                    }
                    rows.push(row.response.rect);
                }
                if self.blocks.is_empty() {
                    ui.weak("Click a block or drag it here.");
                }
            });
        if let Some(index) = removed {
            self.blocks.remove(index);
            return;
        }
        let area = ui.interact(area.inner_rect, ui.scope_id().with("drop"), Sense::hover());
        let Some(pointer) = ui.ctx().pointer_interact_pos() else {
            return;
        };
        let place = rows.iter().filter(|r| r.center().y < pointer.y).count();
        if let Some(dragged) = area.dnd_hover_payload::<Dragged>() {
            let y = match rows.get(place) {
                Some(next) => next.top() - 2.0,
                None => rows.last().map_or(area.rect.top(), |r| r.bottom() + 2.0),
            };
            let line = ui.visuals().selection.stroke;
            let paint = ui.painter();
            paint.hline(area.rect.x_range(), y, egui::Stroke::new(3.0, line.color));
            if let Dragged::New(name, _) = &*dragged {
                paint.text(
                    pointer + egui::vec2(14.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    name,
                    egui::FontId::default(),
                    ui.visuals().strong_text_color(),
                );
            }
        }
        if let Some(dragged) = area.dnd_release_payload::<Dragged>() {
            drop_at(&mut self.blocks, &dragged, place);
        }
    }
}

/// What the lists may take, so that Save stays in sight.
fn height(ui: &egui::Ui) -> f32 {
    (ui.ctx().content_rect().height() - 340.0).clamp(120.0, 480.0)
}

fn drop_at(blocks: &mut Vec<Block>, dragged: &Dragged, place: usize) {
    match dragged {
        Dragged::New(_, block) => blocks.insert(place.min(blocks.len()), block.clone()),
        Dragged::Moved(from) if *from < blocks.len() => {
            let block = blocks.remove(*from);
            let place = place - usize::from(place > *from);
            blocks.insert(place.min(blocks.len()), block);
        }
        Dragged::Moved(_) => {}
    }
}

fn blocks(steps: &[Step]) -> Vec<Block> {
    let mut steps: Vec<_> = steps.iter().collect();
    steps.sort_by_key(|step| step.after_ms);
    let (mut blocks, mut now) = (Vec::new(), 0);
    for step in steps {
        if step.after_ms > now {
            blocks.push(Block::Wait(step.after_ms - now));
            now = step.after_ms;
        }
        blocks.push(Block::Do(step.action.clone()));
    }
    blocks
}

fn steps(blocks: &[Block]) -> Vec<Step> {
    let mut after_ms = 0_u32;
    let mut steps = Vec::new();
    for block in blocks {
        match block {
            Block::Wait(ms) => after_ms = after_ms.saturating_add(*ms),
            Block::Do(action) => steps.push(Step {
                after_ms,
                action: action.clone(),
            }),
        }
    }
    steps
}

/// The blocks that make sense in this show.
fn offers(show: &Show) -> Vec<(&'static str, Block)> {
    let kind = TransitionKind::Fade;
    let duration_ms = 1000;
    let mut offers = vec![
        ("Wait", Block::Wait(1000)),
        ("Cut", Block::Do(Action::Cut)),
        (
            "Transition",
            Block::Do(Action::Transition { kind, duration_ms }),
        ),
    ];
    let mut offer = |name, action| offers.push((name, Block::Do(action)));
    if let Some(input) = show.inputs().first().map(|i| i.id) {
        let playback = Playback {
            playing: true,
            looping: false,
        };
        offer("Cut to", Action::SetProgram { input });
        offer("Preview", Action::SetPreview { input });
        offer(
            "Put on air",
            Action::QuickPlay {
                input,
                kind,
                duration_ms,
            },
        );
        offer(
            "Overlay",
            Action::SetOverlay {
                channel: 1,
                input: Some(input),
            },
        );
        offer("Play or pause", Action::SetPlayback { input, playback });
        let position_ms = 0;
        offer("Restart clip", Action::Seek { input, position_ms });
        offer("Next item", Action::NextItem { input });
        offer("Timer", Action::StartTimer { input });
    }
    if let Some(input) = show.inputs().iter().find(|i| !i.shots.is_empty()) {
        offer(
            "Move to a shot",
            Action::RecallShot {
                input: input.id,
                name: input.shots[0].name.clone(),
                duration_ms,
            },
        );
    }
    if let Some(scene) = show.scenes().first() {
        let name = scene.name.clone();
        offer("Scene", Action::RecallScene { name });
    }
    let name = show.variables().keys().next().cloned();
    let name = name.unwrap_or_else(|| "Count".to_owned());
    offer(
        "Set variable",
        Action::SetVariable {
            name: name.clone(),
            value: Variable::Number(0.0),
        },
    );
    offer("Count", Action::AddToVariable { name, amount: 1.0 });
    if let Some(trigger) = show.triggers().first() {
        let name = trigger.name.clone();
        offer("Run another", Action::RunTrigger { name });
    }
    if let Some(script) = show.scripts().first() {
        let name = script.name.clone();
        offer("Run a script", Action::RunScript { name });
    }
    if !show.rundown().items().is_empty() {
        offer("Next in rundown", Action::NextRundownItem);
    }
    let destinations = Vec::new();
    offer("Go live", Action::StartStreaming { destinations });
    offer("Stop stream", Action::StopStreaming);
    offer("Stop recording", Action::StopRecording);
    offers
}

/// True when it is to be removed.
fn row(ui: &mut egui::Ui, index: usize, block: &mut Block, show: &Show) -> bool {
    ui.horizontal(|ui| {
        let handle = ui.add(egui::Button::new("☰").frame(false).sense(Sense::drag()));
        handle
            .on_hover_text("Drag to move")
            .dnd_set_drag_payload(Dragged::Moved(index));
        match block {
            Block::Wait(ms) => {
                ui.label("Wait");
                seconds(ui, ms);
            }
            Block::Do(action) => fields(ui, action, show),
        }
        ui.small_button("Remove").clicked()
    })
    .inner
}

fn fields(ui: &mut egui::Ui, action: &mut Action, show: &Show) {
    match action {
        Action::SetProgram { input } => {
            ui.label("Cut to");
            pick_input(ui, input, show);
        }
        Action::SetPreview { input } => {
            ui.label("Preview");
            pick_input(ui, input, show);
        }
        Action::QuickPlay {
            input,
            kind,
            duration_ms,
        } => {
            ui.label("Put on air");
            pick_input(ui, input, show);
            effect(ui, kind, duration_ms, show);
        }
        Action::Transition { kind, duration_ms } => {
            ui.label("To Preview by");
            effect(ui, kind, duration_ms, show);
        }
        Action::SetOverlay { channel, input } => {
            ui.label("Overlay");
            ui.add(egui::DragValue::new(channel).range(1..=OverlayEffect::MAX_CHANNELS));
            ui.label("shows");
            let name = |id| show.input(id).map_or("Removed", |i| i.name.as_str());
            drop_down(ui, "shown", input.map_or("nothing", name), |ui| {
                ui.selectable_value(input, None, "nothing");
                for other in show.inputs() {
                    ui.selectable_value(input, Some(other.id), &other.name);
                }
            })
            .on_hover_text("Overlay input");
        }
        Action::SetPlayback { input, playback } => {
            let word = if playback.playing { "Play" } else { "Pause" };
            drop_down(ui, "play", word, |ui| {
                ui.selectable_value(&mut playback.playing, true, "Play");
                ui.selectable_value(&mut playback.playing, false, "Pause");
            })
            .on_hover_text("Play or pause");
            pick_input(ui, input, show);
            ui.checkbox(&mut playback.looping, "Loop");
        }
        Action::Seek { input, position_ms } => {
            ui.label("Take");
            pick_input(ui, input, show);
            ui.label("to");
            ui.add(egui::DragValue::new(position_ms).speed(50).suffix(" ms"));
        }
        Action::NextItem { input } => {
            ui.label("Next item of");
            pick_input(ui, input, show);
        }
        Action::StartTimer { .. } | Action::StopTimer { .. } | Action::ResetTimer { .. } => {
            timer(ui, action, show);
        }
        Action::RecallShot {
            input,
            name,
            duration_ms,
        } => {
            pick_input(ui, input, show);
            let shots = show.input(*input).map_or(&[][..], |i| &i.shots);
            pick_name(ui, "Shot", name, shots.iter().map(|s| &s.name));
            ui.label("in");
            seconds(ui, duration_ms);
        }
        Action::RecallScene { name } => {
            pick_name(ui, "Scene", name, show.scenes().iter().map(|s| &s.name));
        }
        Action::RunTrigger { name } => {
            pick_name(ui, "Run", name, show.triggers().iter().map(|t| &t.name));
        }
        Action::RunScript { name } => {
            pick_name(ui, "Script", name, show.scripts().iter().map(|s| &s.name));
        }
        Action::SetVariable { name, value } => {
            ui.label("Set");
            text(ui, name);
            ui.label("to");
            variable(ui, value);
        }
        Action::AddToVariable { name, amount } => {
            ui.label("Add");
            ui.add(egui::DragValue::new(amount).speed(0.1));
            ui.label("to");
            text(ui, name);
        }
        other => {
            ui.label(plain_name(other));
        }
    }
}

/// `next_rundown_item` reads as "Next rundown item".
fn plain_name(action: &Action) -> String {
    match action {
        Action::StartStreaming { .. } => return "Go live".into(),
        Action::StopStreaming => return "Stop stream".into(),
        _ => {}
    }
    let action = serde_json::to_value(action).unwrap_or_default();
    let name = action["action"].as_str().unwrap_or_default();
    let mut name = name.replace('_', " ");
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn timer(ui: &mut egui::Ui, action: &mut Action, show: &Show) {
    let (Action::StartTimer { input } | Action::StopTimer { input } | Action::ResetTimer { input }) =
        &*action
    else {
        return;
    };
    let mut input = *input;
    let choices = |input| {
        [
            ("Start timer", Action::StartTimer { input }),
            ("Stop timer", Action::StopTimer { input }),
            ("Reset timer", Action::ResetTimer { input }),
        ]
    };
    let now = choices(input).into_iter().position(|(_, a)| a == *action);
    let mut picked = now.unwrap_or_default();
    drop_down(ui, "timer", choices(input)[picked].0, |ui| {
        for (index, (name, _)) in choices(input).into_iter().enumerate() {
            ui.selectable_value(&mut picked, index, name);
        }
    })
    .on_hover_text("Timer");
    pick_input(ui, &mut input, show);
    let [start, stop, reset] = choices(input).map(|(_, action)| action);
    *action = match picked {
        0 => start,
        1 => stop,
        _ => reset,
    };
}

fn pick_input(ui: &mut egui::Ui, input: &mut InputId, show: &Show) {
    let name = show.input(*input).map_or("Removed", |i| i.name.as_str());
    drop_down(ui, "input", name, |ui| {
        for other in show.inputs() {
            ui.selectable_value(input, other.id, &other.name);
        }
    })
    .on_hover_text("Input");
}

fn pick_name<'a>(
    ui: &mut egui::Ui,
    label: &str,
    name: &mut String,
    names: impl Iterator<Item = &'a String>,
) {
    ui.label(label);
    let picked = name.clone();
    drop_down(ui, label, &picked, |ui| {
        for other in names {
            ui.selectable_value(name, other.clone(), other);
        }
    })
    .on_hover_text(format!("{label} name"));
}

fn effect(ui: &mut egui::Ui, kind: &mut TransitionKind, duration_ms: &mut u32, show: &Show) {
    drop_down(ui, "effect", &kind_name(*kind), |ui| {
        for (value, name) in KINDS {
            ui.selectable_value(kind, value, name);
        }
        let stingers = (1..).zip(show.stingers()).filter(|(_, s)| s.is_some());
        let stingers = stingers.map(|(slot, _)| TransitionKind::Stinger(slot));
        let custom = (1..).zip(show.custom_transitions());
        let custom = custom.filter(|(_, c)| c.is_some());
        let custom = custom.map(|(slot, _)| TransitionKind::Custom(slot));
        for value in stingers.chain(custom) {
            ui.selectable_value(kind, value, kind_name(value));
        }
    })
    .on_hover_text("Effect");
    if !matches!(kind, TransitionKind::Stinger(_)) {
        ui.add(
            egui::DragValue::new(duration_ms)
                .range(1..=10_000)
                .speed(10)
                .suffix(" ms"),
        );
    }
}

fn seconds(ui: &mut egui::Ui, ms: &mut u32) {
    let mut seconds = f64::from(*ms) / 1000.0;
    let field = egui::DragValue::new(&mut seconds)
        .range(0.0..=LONGEST_WAIT)
        .speed(0.05)
        .max_decimals(3)
        .suffix(" s");
    if ui.add(field).changed() {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the range fits"
        )]
        let changed = (seconds * 1000.0).round() as u32;
        *ms = changed;
    }
}

fn text(ui: &mut egui::Ui, text: &mut String) {
    ui.add(egui::TextEdit::singleline(text).desired_width(90.0));
}

fn variable(ui: &mut egui::Ui, value: &mut Variable) {
    let id = ui.scope_id().with("value");
    let kept = ui.data(|data| data.get_temp::<String>(id));
    // What is typed is kept while it means the same: "1." is on its way to "1.5".
    let mut typed = kept
        .filter(|typed| parse(typed) == *value)
        .unwrap_or_else(|| value.to_string());
    let field = egui::TextEdit::singleline(&mut typed).desired_width(90.0);
    if ui
        .add(field)
        .on_hover_text("A number, true, false or any text")
        .changed()
    {
        *value = parse(&typed);
        ui.data_mut(|data| data.insert_temp(id, typed));
    }
}

fn event(start: usize, input: InputId) -> Map<String, Value> {
    let (_, name, field) = STARTS[start];
    let mut when = Map::new();
    if !name.is_empty() {
        when.insert("event".into(), json!(name));
    }
    if let Some(field) = field {
        when.insert(field.into(), json!(input));
    }
    when
}

/// Which of `STARTS` it is, and for which input.
fn started_by(when: &Map<String, Value>) -> Option<(usize, Option<InputId>)> {
    (0..STARTS.len()).find_map(|start| {
        let field = STARTS[start].2;
        let id = field.and_then(|field| when.get(field)?.as_u64());
        let id = id.and_then(|id| u32::try_from(id).ok()).map(InputId);
        (event(start, id.unwrap_or(InputId(0))) == *when).then_some((start, id))
    })
}

fn start(ui: &mut egui::Ui, trigger: &mut Trigger, show: &Show) {
    let before = started_by(&trigger.when);
    let left = |id| event(ON_AIR + 1, id);
    let mut unless = matches!(before, Some((ON_AIR, Some(id))) if trigger.cancel_when == left(id));
    let first = show.inputs().first().map(|i| i.id);
    let (mut start, mut input) = (before.map(|b| b.0), before.and_then(|b| b.1).or(first));
    ui.label("When");
    let other = trigger.when.get("event").and_then(Value::as_str);
    let other = other.unwrap_or_default().replace('_', " ");
    let name = start.map_or(other.as_str(), |start| STARTS[start].0);
    drop_down(ui, "start", name, |ui| {
        for (index, (name, _, field)) in STARTS.into_iter().enumerate() {
            if field.is_none() || first.is_some() {
                ui.selectable_value(&mut start, Some(index), name);
            }
        }
    })
    .on_hover_text("What starts it");
    if let Some(start) = start
        && STARTS[start].2.is_some()
        && let Some(input) = &mut input
    {
        pick_input(ui, input, show);
    }
    ui.label("after");
    seconds(ui, &mut trigger.delay_ms);
    let Some(start) = start else { return };
    let had = unless;
    if start == ON_AIR {
        ui.checkbox(&mut unless, "unless it leaves first");
    }
    let id = input.unwrap_or(InputId(0));
    let when = event(start, id);
    let changed = when != trigger.when;
    if start == ON_AIR && unless {
        trigger.cancel_when = left(id);
    } else if changed || had {
        trigger.cancel_when = Map::new();
    }
    trigger.when = when;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_become_times_and_back() {
        let step = |after_ms, action| Step { after_ms, action };
        let out_of_order = [
            step(2500, Action::StopStreaming),
            step(0, Action::Cut),
            step(500, Action::Cut),
        ];
        let made = blocks(&out_of_order);
        let cut = Block::Do(Action::Cut);
        let end = Block::Do(Action::StopStreaming);
        assert_eq!(
            made,
            [cut.clone(), Block::Wait(500), cut, Block::Wait(2000), end]
        );
        let times = steps(&made).into_iter().map(|s| s.after_ms);
        assert_eq!(times.collect::<Vec<_>>(), [0, 500, 2500]);
    }

    #[test]
    fn blocks_go_where_they_are_dropped() {
        let mut list: Vec<_> = (1..=3).map(Block::Wait).collect();
        let order = |list: &[Block]| {
            let ms = list.iter().map(|b| match b {
                Block::Wait(ms) => *ms,
                Block::Do(_) => 0,
            });
            ms.collect::<Vec<_>>()
        };
        drop_at(&mut list, &Dragged::Moved(0), 3);
        assert_eq!(order(&list), [2, 3, 1]);
        drop_at(&mut list, &Dragged::Moved(2), 0);
        assert_eq!(order(&list), [1, 2, 3]);
        drop_at(&mut list, &Dragged::Moved(1), 2);
        assert_eq!(order(&list), [1, 2, 3]);
        drop_at(&mut list, &Dragged::New("Cut", Block::Do(Action::Cut)), 1);
        assert_eq!(order(&list), [1, 0, 2, 3]);
    }

    #[test]
    fn every_start_is_recognised() {
        for (start, (_, _, field)) in STARTS.into_iter().enumerate() {
            let input = field.map(|_| InputId(7));
            let when = event(start, InputId(7));
            assert_eq!(started_by(&when), Some((start, input)));
        }
        let special = json!({ "event": "minute_started", "time": "19:30" });
        assert_eq!(started_by(special.as_object().unwrap()), None);
    }
}
