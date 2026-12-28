//! Drives the whole window off screen.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mixora_control::GuestOptions;
use mixora_core::{
    Action, ActiveTransition, AudioBus, BusDevice, InputSource, MultiviewLayout, Room, Show,
    Template, TransitionButton, TransitionKind, VideoFormat, VirtualSet,
};

use crate::app::{App, Controls};
use crate::layout::Layouts;

fn guest_options() -> GuestOptions {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let number = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("mixora-app-guests-{}-{number}", std::process::id());
    GuestOptions {
        address: "127.0.0.1:0".parse().unwrap(),
        host: None,
        folder: std::env::temp_dir().join(name),
    }
}

struct Window {
    harness: Harness<'static, App>,
    guests: PathBuf,
    _turn: Option<MutexGuard<'static, ()>>,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.guests);
    }
}

impl Deref for Window {
    type Target = Harness<'static, App>;

    fn deref(&self) -> &Self::Target {
        &self.harness
    }
}

impl DerefMut for Window {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.harness
    }
}

fn window() -> Window {
    // Windows' software graphics driver can crash when several windows draw at once.
    static TURN: Mutex<()> = Mutex::new(());
    let turn = cfg!(windows).then(|| TURN.lock().unwrap_or_else(PoisonError::into_inner));
    let mut show = Show::new(VideoFormat::default()).unwrap();
    let template = Template::Basic;
    show.apply(Action::UseTemplate { template }).unwrap();
    let options = guest_options();
    let guests = options.folder.clone();
    let plugins = guests.join("plugins");
    let controls = Controls {
        access: mixora_control::Access::default(),
        listen: None,
        listen_tcp: None,
        listen_compat: None,
        bindings: Vec::new(),
        midi: None,
        osc: None,
        tally: mixora_control::TallyOptions::default(),
        guests: options,
        layouts: Layouts::default(),
        plugins,
    };
    let harness = Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu()
        .build_eframe(|cc| App::new(cc, show, None, controls).unwrap());
    Window {
        harness,
        guests,
        _turn: turn,
    }
}

fn until(window: &mut Harness<'_, App>, what: &str, done: impl Fn(&Harness<'_, App>) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        window.step();
        if done(window) {
            return;
        }
        assert!(Instant::now() < end, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Draws the window until `label` is there or gone.
fn wait(window: &mut Harness<'_, App>, label: &str, there: bool) {
    until(window, &format!("{label}: {there}"), |window| {
        window.query_all_by_label(label).next().is_some() == there
    });
}

fn click(window: &mut Harness<'_, App>, label: &str) {
    wait(window, label, true);
    // A menu that just grew moves its buttons.
    let mut place = window.get_by_label(label).rect();
    loop {
        window.step();
        window.step();
        let now = window.get_by_label(label).rect();
        if now == place {
            break;
        }
        place = now;
    }
    window.get_by_label(label).click();
    window.step();
}

#[test]
fn a_new_show_replaces_the_running_one() {
    let mut window = window();
    wait(&mut window, "Black", true);
    click(&mut window, "New…");
    click(&mut window, "Interview");
    click(&mut window, "Create");
    wait(&mut window, "Side by side", true);
    wait(&mut window, "Black", false);
    wait(&mut window, "Create", false);
}

#[test]
fn panels_can_be_shown_from_the_layout_menu() {
    let mut window = window();
    wait(&mut window, "Recording: Master", false);
    click(&mut window, "Layout");
    click(&mut window, "Panels");
    wait(&mut window, "Program", true);
    let boxes = window.get_all_by_label("Audio buses");
    boxes.last().unwrap().click();
    wait(&mut window, "Recording: Master", true);
    wait(&mut window, "Cut", true);
}

#[test]
fn a_mix_is_switched_in_its_own_window() {
    let mut window = window();
    let mix = |window: &Harness<'_, App>| {
        let show = window.state().session.link.snapshot().show;
        let mix = show.inputs().last().unwrap().source.mix().cloned();
        mix.unwrap_or_default()
    };
    click(&mut window, "+ Add input");
    click(&mut window, "Mix");
    click(&mut window, "Switch");
    for (side, input) in [("Mix preview", "Black"), ("Mix program", "Color Bars")] {
        wait(&mut window, side, true);
        window.get_by_role_and_label(Role::ComboBox, side).click();
        window.step();
        window.step();
        let choices = window.get_all_by_role_and_label(Role::Button, input);
        choices.last().unwrap().click();
        until(&mut window, side, |w| {
            let mix = mix(w);
            [mix.preview, mix.program][usize::from(side == "Mix program")].is_some()
        });
    }
    let (black, bars) = (mix(&window).preview, mix(&window).program);
    assert_ne!(black, bars);
    click(&mut window, "Cut mix");
    until(&mut window, "cut", |w| mix(w).program == black);

    let bar = window.get_by_role_and_label(Role::Slider, "Mix T-bar");
    let (left, middle) = (bar.rect().left_center(), bar.rect().center());
    window.drag_at(left + egui::vec2(4.0, 0.0));
    window.step();
    window.hover_at(middle);
    until(&mut window, "half way", |w| {
        let running = mix(w).transition;
        running.is_some_and(|t| (0.3..0.7).contains(&t.progress()))
    });
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    window.hover_at(middle + egui::vec2(400.0, 0.0));
    until(&mut window, "arrived", |w| mix(w).program == bars);
    window.drop_at(middle + egui::vec2(400.0, 0.0));
    window.step();
    click(&mut window, "Auto mix");
    until(&mut window, "faded", |w| mix(w).program == black);
}

#[test]
fn choices_inside_a_menu_can_be_picked() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    click(&mut window, "Screens");
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.run_steps(5);
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "2 large, 8 small");
    click(&mut window, "4 equal");
    until(&mut window, "four views", |w| {
        show(w).multiview().layout == MultiviewLayout::Four
    });
    wait(&mut window, "Fill automatically", true);
    click(&mut window, "Audio buses");
    click(&mut window, "System default");
    window.step();
    let mut choices = window.get_all_by_label("Not played");
    choices.next().unwrap().click();
    drop(choices);
    until(&mut window, "silent", |w| {
        show(w).bus(AudioBus::Master).device == BusDevice::Off
    });
    click(&mut window, "Mix-minus (0)");
    window.step();
    let mut buses = window.get_all_by_label("Inputs you pick");
    buses.next().unwrap().click();
    drop(buses);
    click(&mut window, "Master without Black");
    until(&mut window, "left out", |w| {
        show(w).bus(AudioBus::A).without.is_some()
    });
    wait(&mut window, "Mix-minus (1)", true);
}

#[test]
fn a_tile_and_its_buttons_can_both_be_clicked() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    wait(&mut window, "Black", true);
    let preview = show(&window).preview();
    let muted = |window: &Harness<'_, App>| show(window).inputs()[0].audio.muted;

    window.get_all_by_label("M").next().unwrap().click();
    until(&mut window, "muted", muted);
    assert_eq!(show(&window).preview(), preview);

    let other = show(&window)
        .inputs()
        .iter()
        .find(|i| Some(i.id) != preview)
        .cloned()
        .unwrap();
    click(&mut window, &other.name);
    until(&mut window, "preview", |window| {
        show(window).preview() == Some(other.id)
    });
}

#[test]
fn a_ticker_is_added_and_edited() {
    let mut window = window();
    click(&mut window, "+ Add input");
    click(&mut window, "Title");
    click(&mut window, "Ticker");
    let has_ticker = |window: &Harness<'_, App>| {
        let show = window.state().session.link.snapshot().show;
        show.inputs().iter().any(
            |input| matches!(&input.source, InputSource::Title { title } if title.has_ticker()),
        )
    };
    until(&mut window, "added", has_ticker);
    window.run_steps(3);
    window.get_all_by_label("Edit").last().unwrap().click();
    wait(&mut window, "+ Ticker", true);
}

#[test]
fn a_rundown_is_written_and_run() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    click(&mut window, "Rundown");
    click(&mut window, "Set up…");
    click(&mut window, "+ Item");
    click(&mut window, "+ Item");
    click(&mut window, "What item 2 does");
    click(&mut window, "Cut to Black");
    click(&mut window, "Apply");
    until(&mut window, "saved", |w| {
        show(w).rundown().items().len() == 2
    });
    click(&mut window, "Start");
    until(&mut window, "started", |w| {
        show(w).rundown().item() == Some(1)
    });
    wait(&mut window, "1 of 2 · Item 1 · 0:01 of 1:00", true);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Next item");
    until(&mut window, "Black on air", |w| {
        let show = show(w);
        show.program() == Some(show.inputs()[1].id)
    });
    click(&mut window, "End rundown");
    until(&mut window, "ended", |w| show(w).rundown().item().is_none());
}

#[cfg(feature = "gstreamer")]
#[test]
fn cameras_are_replayed_from_the_window() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let folder = std::env::temp_dir().join(format!("mixora-replay-{}", std::process::id()));
    window.state_mut().instant.folder = Some(folder.clone());
    click(&mut window, "Instant replay");
    click(&mut window, "Record Color Bars");
    click(&mut window, "Record Black");
    click(&mut window, "Start recording");
    wait(&mut window, "Stop recording", true);
    click(&mut window, "+ Add replay input");
    click(&mut window, "1 + 2");
    until(&mut window, "both angles", |w| {
        let show = show(w);
        let input = show.inputs().last().unwrap().id;
        show.replay_angles(input)
            .is_ok_and(|angles| angles == [1, 2])
    });
    until(&mut window, "two seconds", |w| {
        show(w).replay_length_ms() > 2000
    });
    click(&mut window, "Last 5 s");
    click(&mut window, "Edit 1");
    window.get_by_label("Folder").click();
    window.step();
    // A moment marked by someone else must not take the text field away.
    let mark = Action::AddReplayEvent {
        seconds: 10,
        input: None,
    };
    window.state().session.link.send(mark);
    wait(&mut window, "Edit 2", true);
    window.get_by_label("Folder").type_text("Goals");
    window.step();
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Save moment");
    click(&mut window, "Goals");
    wait(&mut window, "Play 2", false);
    click(&mut window, "All moments");
    wait(&mut window, "Play 2", true);

    let places = |window: &Harness<'_, App>| {
        let show = show(window);
        let moments = show.instant_replay().events().iter();
        moments.map(|moment| moment.id).collect::<Vec<_>>()
    };
    let row = |window: &Harness<'_, App>, id: u32| {
        let start = format!("{id}  0:");
        let is_row = |text: Option<String>| text.is_some_and(|text| text.starts_with(&start));
        let mut rows = window.query_all_by(|node| is_row(node.value()));
        rows.next().unwrap().rect().center()
    };
    assert_eq!(places(&window), [1, 2]);
    let (from, to) = (row(&window, 2), row(&window, 1));
    window.drag_at(from);
    window.step();
    window.hover_at(to);
    window.step();
    window.drop_at(to);
    until(&mut window, "moved", |w| places(w) == [2, 1]);

    click(&mut window, "Play 1");
    until(&mut window, "playing", |w| {
        let show = show(w);
        let input = show.inputs().last().unwrap().id;
        show.replay_player(input).unwrap().event == Some(1)
    });
    click(&mut window, "Stop recording");
    until(&mut window, "stopped", |w| {
        !show(w).instant_replay().is_recording()
    });
    drop(window);
    std::fs::remove_dir_all(folder).unwrap();
}

#[cfg(feature = "gstreamer")]
#[test]
fn moments_are_exported_from_the_window() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let send = |window: &Harness<'_, App>, action| window.state().session.link.send(action);
    let folder = std::env::temp_dir().join(format!("mixora-export-{}", std::process::id()));
    until(&mut window, "inputs", |w| show(w).inputs().len() == 2);
    let camera = mixora_core::ReplayCamera {
        input: show(&window).inputs()[0].id,
        folder: None,
    };
    let start = Action::StartInstantReplay {
        folder: folder.clone(),
        cameras: vec![camera],
    };
    send(&window, start);
    until(&mut window, "a second", |w| {
        show(w).replay_length_ms() > 1000
    });
    let (seconds, input) = (1, None);
    send(&window, Action::AddReplayEvent { seconds, input });
    click(&mut window, "Instant replay");
    wait(&mut window, "Export these…", true);
    let mut event = show(&window).instant_replay().events()[0].clone();
    event.speed = 0.001;
    send(&window, Action::SetReplayEvent { event });
    let path = folder.join("highlights.mp4");
    let export = Action::ExportReplayEvents {
        path: path.clone(),
        events: vec![1],
        input,
    };
    send(&window, export.clone());
    wait(&mut window, "Stop export", true);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Stop export");
    wait(&mut window, "Export these…", true);
    assert!(!path.exists());

    let mut event = show(&window).instant_replay().events()[0].clone();
    event.speed = 1.0;
    event.start_ms = event.end_ms - 200;
    send(&window, Action::SetReplayEvent { event });
    send(&window, export);
    until(&mut window, "the file", |_| path.exists());
    until(&mut window, "the notice", |w| {
        let notice = w.state().notice.as_ref();
        notice.is_some_and(|text| text.contains("highlights.mp4"))
    });
    drop(window);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_custom_transition_is_chosen_like_the_others() {
    let mut window = window();
    let code = "fn transition(uv: vec2f, progress: f32) -> vec4f { return nothing; }";
    let transition = Some(mixora_core::CustomTransition {
        name: "Circle".into(),
        code: code.into(),
    });
    let slot = 2;
    let action = Action::SetCustomTransition { slot, transition };
    window.state().session.link.send(action);
    until(&mut window, "the mistake", |w| {
        let error = w.state().session.link.snapshot().error;
        error.is_some_and(|text| text.contains("Custom transition 2") && text.contains("line 1"))
    });
    click(&mut window, "Custom transitions (1)");
    wait(&mut window, "2   Circle", true);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    window.key_press(egui::Key::Escape);
    wait(&mut window, "2   Circle", false);
    window.get_by_value("Fade").click();
    wait(&mut window, "Custom 2", true);
    click(&mut window, "Custom 2");
    let input = window.state().session.link.snapshot().show.inputs()[0].id;
    let cue = Action::SetPreview { input };
    window.state().session.link.send(cue);
    // A slow computer must not miss it.
    window.state_mut().duration_ms = 20_000;
    click(&mut window, "Auto");
    until(&mut window, "the transition", |w| {
        let snapshot = w.state().session.link.snapshot();
        snapshot
            .show
            .transition()
            .is_some_and(|t| t.kind == TransitionKind::Custom(2))
    });
}

#[test]
fn a_new_button_does_not_take_the_t_bar_away() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let bar = |window: &Harness<'_, App>| {
        let bar = window.get_by_role_and_label(Role::Slider, "T-bar");
        bar.rect()
    };
    let at =
        |bar: egui::Rect, part: f32| egui::pos2(egui::lerp(bar.x_range(), part), bar.center().y);
    let progress =
        |w: &Harness<'_, App>| show(w).transition().map_or(0.0, ActiveTransition::progress);
    until(&mut window, "inputs", |w| show(w).inputs().len() == 2);
    let input = show(&window).inputs()[1].id;
    window
        .state()
        .session
        .link
        .send(Action::SetPreview { input });
    until(&mut window, "preview", |w| show(w).preview().is_some());
    let from = at(bar(&window), 0.3);
    window.drag_at(from);
    window.step();
    until(&mut window, "held", |w| progress(w) > 0.2);
    let button = TransitionButton {
        kind: TransitionKind::Fade,
        duration_ms: 1234,
    };
    let buttons = vec![button; 2];
    let send = Action::SetTransitionButtons { buttons };
    window.state().session.link.send(send);
    until(&mut window, "new buttons", |w| {
        show(w).transition_buttons().len() == 2
    });
    window.run_steps(2);
    let to = at(bar(&window), 0.8);
    window.hover_at(to);
    until(&mut window, "still held", |w| progress(w) > 0.7);
}

#[test]
fn missing_files_are_shown_until_they_are_there() {
    let mut window = window();
    let folder = std::env::temp_dir().join(format!("mixora-missing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).unwrap();
    let send = |window: &Harness<'_, App>, action| window.state().session.link.send(action);
    let source = InputSource::Image {
        path: folder.join("logo.png"),
    };
    let name = "Logo".into();
    send(&window, Action::AddInput { name, source });
    send(&window, Action::FindFiles { folder: None });
    wait(&mut window, "Missing media", true);
    wait(&mut window, "logo.png", true);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.run_steps(3);
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Later");
    wait(&mut window, "logo.png", false);
    click(&mut window, "Missing files: 1");
    wait(&mut window, "logo.png", true);
    std::fs::create_dir(folder.join("new")).unwrap();
    std::fs::write(folder.join("new/logo.png"), "").unwrap();
    let new = Some(folder.join("new"));
    send(&window, Action::FindFiles { folder: new });
    wait(&mut window, "logo.png", false);
    wait(&mut window, "Found missing files", true);
    let bundle = folder.join("bundle");
    send(&window, Action::SaveBundle { folder: bundle });
    until(&mut window, "bundle", |_| {
        folder.join("bundle/show.json").exists()
    });
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_input_gets_a_backup() {
    let mut window = window();
    window.get_all_by_label("Edit").next().unwrap().click();
    wait(&mut window, "Backup input", true);
    click(&mut window, "Backup input");
    window.run_steps(3);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    window.get_all_by_label("Black").last().unwrap().click();
    window.run_steps(3);
    click(&mut window, "Apply");
    until(&mut window, "backed up", |window| {
        let show = window.state().session.link.snapshot().show;
        show.inputs()[0].backup == Some(show.inputs()[1].id)
    });
}

#[test]
fn a_macro_runs_only_if_a_variable_says_so() {
    let mut window = window();
    let trigger: mixora_core::Trigger = serde_json::from_value(serde_json::json!({
        "name": "Celebrate",
        "actions": [{ "action": "set_overlay", "channel": 1, "input": 2 }],
    }))
    .unwrap();
    let link = &window.state().session.link;
    link.send(Action::SetTrigger { trigger });
    // The new macro makes the menu grow, which moves its buttons.
    until(&mut window, "the macro", |window| {
        !window
            .state()
            .session
            .link
            .snapshot()
            .show
            .triggers()
            .is_empty()
    });
    click(&mut window, "Scenes");
    click(&mut window, "Set up…");
    wait(&mut window, "Only if…", true);
    let type_in = |window: &mut Harness<'_, App>, from_end: usize, text: &str| {
        for typed in [false, true] {
            let role = eframe::egui::accesskit::Role::TextInput;
            let fields: Vec<_> = window.get_all_by_role(role).collect();
            let field = &fields[fields.len() - from_end];
            if typed {
                field.type_text(text);
            } else {
                field.click();
            }
            window.step();
        }
    };
    type_in(&mut window, 2, "Goals");
    type_in(&mut window, 1, "2");
    click(&mut window, "Set");
    wait(&mut window, "Goals = 2", true);
    window.get_all_by_label("+").last().unwrap().click();
    wait(&mut window, "Goals = 3", true);

    click(&mut window, "Only if…");
    window.run_steps(3);
    let pick = |window: &mut Harness<'_, App>, box_shows: &str, choice: &str| {
        window.get_all_by_value(box_shows).last().unwrap().click();
        window.run_steps(3);
        window.get_all_by_label(choice).last().unwrap().click();
        window.run_steps(3);
    };
    pick(&mut window, "Program", "Goals");
    pick(&mut window, "is", "is at least");
    // Above the fields for a macro and a new variable.
    type_in(&mut window, 4, "4");
    click(&mut window, "Add condition");
    wait(&mut window, "Goals is at least 4", true);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }

    let run = || Action::RunTrigger {
        name: "Celebrate".into(),
    };
    window.state().session.link.send(run());
    std::thread::sleep(Duration::from_millis(300));
    let on_overlay = |window: &Harness<'_, App>| {
        window.state().session.link.snapshot().show.overlays()[0].is_some()
    };
    window.step();
    assert!(!on_overlay(&window));
    window.get_all_by_label("+").last().unwrap().click();
    wait(&mut window, "Goals = 4", true);
    window.state().session.link.send(run());
    until(&mut window, "celebrated", on_overlay);
}

#[test]
fn a_script_is_written_run_and_stopped() {
    let mut window = window();
    let saved = |window: &Harness<'_, App>| {
        let show = window.state().session.link.snapshot().show;
        let names = show.scripts().iter().map(|s| s.name.clone());
        names.collect::<Vec<_>>()
    };
    let write = |window: &mut Harness<'_, App>, role, text: &str| {
        window.get_all_by_role(role).last().unwrap().click();
        window.step();
        let field = window.get_all_by_role(role).last().unwrap();
        field.type_text(text);
        window.step();
    };
    let (line, code) = (Role::TextInput, Role::MultilineTextInput);
    click(&mut window, "Scenes");
    click(&mut window, "Scripts…");
    wait(&mut window, "New script", true);
    write(&mut window, line, "Opening");
    write(
        &mut window,
        code,
        "mixora.log('on air') mixora.sleep(60000)",
    );
    click(&mut window, "Run script");
    wait(&mut window, "on air", true);
    assert_eq!(saved(&window), ["Opening"]);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Stop script");
    wait(&mut window, "Finished", true);

    // Another name renames it.
    write(&mut window, line, "Late");
    click(&mut window, "Save script");
    until(&mut window, "renamed", |window| {
        let names = saved(window);
        names.len() == 1 && names[0] != "Opening"
    });

    click(&mut window, "New script");
    window.step();
    write(&mut window, line, "Wrong");
    write(&mut window, code, "nothing()");
    click(&mut window, "Run script");
    until(&mut window, "the mistake", |window| {
        let show = window.state().session.link.snapshot().show;
        show.script_run("Wrong")
            .is_some_and(|run| run.error.is_some())
    });
    click(&mut window, "Remove script");
    until(&mut window, "removed", |window| saved(window).len() == 1);
}

#[test]
fn going_live_is_scheduled() {
    let mut window = window();
    click(&mut window, "Scenes");
    click(&mut window, "Set up…");
    let missing = "First type the destinations under Stream and click Use later.";
    wait(&mut window, missing, true);
    click(&mut window, "Add to schedule");
    until(&mut window, "scheduled", |window| {
        let show = window.state().session.link.snapshot().show;
        show.triggers()
            .iter()
            .any(|trigger| trigger.name == "19:30 every day: Go live")
    });
}

#[test]
fn an_automation_is_built_by_dragging_blocks() {
    let mut window = window();
    let steps = |window: &Harness<'_, App>, name: &str| {
        let show = window.state().session.link.snapshot().show;
        let trigger = show.triggers().iter().find(|t| t.name == name)?;
        let steps = trigger
            .actions
            .iter()
            .map(|s| (s.after_ms, s.action.clone()));
        Some(steps.collect::<Vec<_>>())
    };
    let move_to = |window: &mut Harness<'_, App>, from, to| {
        window.drag_at(from);
        window.step();
        window.hover_at(to);
        window.run_steps(2);
        if let Ok(path) = std::env::var("MIXORA_LOOK") {
            window.render().unwrap().save(path).unwrap();
        }
        window.drop_at(to);
        window.run_steps(3);
    };
    click(&mut window, "Scenes");
    click(&mut window, "Set up…");
    click(&mut window, "New automation…");
    wait(&mut window, "Click a block or drag it here.", true);
    // The window moves into place first.
    window.run_steps(10);
    let name = |window: &Harness<'_, App>, text: Option<&str>| {
        let mut fields = window.get_all_by_role(Role::TextInput);
        let hint = Some("Automation name");
        let field = fields.find(|f| f.accesskit_node().placeholder() == hint);
        match text {
            Some(text) => field.unwrap().type_text(text),
            None => field.unwrap().click(),
        }
    };
    for text in [None, Some("Opening")] {
        name(&window, text);
        window.step();
    }
    window.step();
    click(&mut window, "Stop stream");
    wait(&mut window, "Click a block or drag it here.", false);
    let handle = |window: &Harness<'_, App>, row: usize| {
        window
            .get_all_by_label("☰")
            .nth(row)
            .unwrap()
            .rect()
            .center()
    };
    let block = |window: &Harness<'_, App>, name: &str| {
        let buttons = window.get_all_by_role_and_label(Role::Button, name);
        buttons.last().unwrap().rect().center()
    };
    // Both land above the block that is there.
    for name in ["Wait", "Cut"] {
        let (from, first) = (block(&window, name), handle(&window, 0));
        move_to(&mut window, from, first - egui::vec2(0.0, 6.0));
    }
    let save = window.get_all_by_role_and_label(Role::Button, "Save");
    save.last().unwrap().click();
    until(&mut window, "saved", |w| {
        steps(w, "Opening") == Some(vec![(0, Action::Cut), (1000, Action::StopStreaming)])
    });

    wait(&mut window, "Do this, from top to bottom", false);
    let edit = window.get_all_by_role_and_label(Role::Button, "Edit");
    edit.last().unwrap().click();
    wait(&mut window, "Do this, from top to bottom", true);
    window.run_steps(10);
    let (cut, last) = (handle(&window, 0), handle(&window, 2));
    move_to(&mut window, cut, last + egui::vec2(0.0, 6.0));
    let save = window.get_all_by_role_and_label(Role::Button, "Save");
    save.last().unwrap().click();
    until(&mut window, "moved", |w| {
        steps(w, "Opening") == Some(vec![(1000, Action::StopStreaming), (1000, Action::Cut)])
    });
}

#[test]
fn a_virtual_set_is_furnished() {
    let mut window = window();
    let set = |window: &Harness<'_, App>| {
        let show = window.state().session.link.snapshot().show;
        show.inputs().last().unwrap().clone()
    };
    click(&mut window, "+ Add input");
    click(&mut window, "Virtual set");
    click(&mut window, "Stage");
    until(&mut window, "added", |w| {
        set(w).source.virtual_set().is_some_and(|s| s.desk)
    });
    wait(&mut window, "Virtual set", true);
    window.get_all_by_label("Edit").last().unwrap().click();
    wait(&mut window, "Desk", true);
    click(&mut window, "Desk");
    window.get_by_role_and_label(Role::ComboBox, "Room").click();
    window.run_steps(3);
    click(&mut window, "Daylight");
    window.run_steps(3);
    click(&mut window, "+ Layer");
    window.run_steps(3);
    let choices = window.get_all_by_role_and_label(Role::Button, "Color Bars");
    choices.last().unwrap().click();
    window.run_steps(3);
    let layers = window.get_all_by_label("Color Bars");
    layers.last().unwrap().click();
    wait(&mut window, "On the wall", true);
    window.run_steps(10);
    click(&mut window, "On the wall");
    window.run_steps(3);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Apply");
    until(&mut window, "furnished", |w| {
        let input = set(w);
        let source = input.source.virtual_set().unwrap();
        let far = input.layers.first().map(|l| l.distance);
        source.room == Room::Daylight && !source.desk && far == Some(VirtualSet::WALL)
    });
}

#[test]
fn an_effect_is_turned_down_and_removed() {
    let mut window = window();
    let effect = |window: &Harness<'_, App>| {
        let show = window.state().session.link.snapshot().show;
        show.inputs()[0].effect.clone()
    };
    let (name, code) = ("Negative".into(), "fn effect() {}".into());
    window.state().session.link.send(Action::SetEffect {
        input: mixora_core::InputId(1),
        effect: Some(mixora_core::CustomEffect {
            name,
            code,
            amount: 1.0,
        }),
    });
    until(&mut window, "set", |w| effect(w).is_some());
    until(&mut window, "reported", |w| {
        let error = w.state().session.link.snapshot().error;
        error.is_some_and(|e| e.starts_with("The effect of input#1 does not work"))
    });
    window.get_all_by_label("Edit").next().unwrap().click();
    wait(&mut window, "Negative", true);
    window.run_steps(10);
    let slider = window.get_by_role_and_label(Role::Slider, "Effect amount");
    slider.focus();
    window.step();
    window.key_press(egui::Key::ArrowLeft);
    window.run_steps(3);
    click(&mut window, "Apply");
    until(&mut window, "turned down", |w| {
        effect(w).is_some_and(|e| e.amount < 1.0)
    });
    window.get_all_by_label("Edit").next().unwrap().click();
    wait(&mut window, "Remove effect", true);
    window.run_steps(10);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Remove effect");
    click(&mut window, "Apply");
    until(&mut window, "removed", |w| effect(w).is_none());
}

#[test]
fn a_shot_is_framed_saved_and_made_an_input() {
    let mut window = window();
    let first = |window: &Harness<'_, App>| {
        let show = window.state().session.link.snapshot().show;
        show.inputs()[0].clone()
    };
    wait(&mut window, "Black", true);
    window.get_all_by_label("Shots").next().unwrap().click();
    wait(&mut window, "Zoom", true);
    let link = &window.state().session.link;
    link.send(Action::SetTransform {
        input: first(&window).id,
        transform: mixora_core::Transform {
            scale: 4.0,
            ..Default::default()
        },
    });
    until(&mut window, "zoomed", |w| first(w).transform.scale > 3.0);
    let field = window.get_all_by_role(eframe::egui::accesskit::Role::TextInput);
    field.last().unwrap().click();
    window.step();
    let field = window.get_all_by_role(eframe::egui::accesskit::Role::TextInput);
    field.last().unwrap().type_text("Close");
    window.step();
    click(&mut window, "Save shot");
    wait(&mut window, "As input", true);
    click(&mut window, "Whole picture");
    until(&mut window, "whole", |w| first(w).transform.scale < 1.1);
    click(&mut window, "Close");
    until(&mut window, "there", |w| first(w).transform.scale > 3.9);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "As input");
    until(&mut window, "added", |window| {
        let show = window.state().session.link.snapshot().show;
        show.inputs().iter().any(|i| i.name.ends_with(" · Close"))
    });
}

#[test]
fn a_camera_turns_while_the_pad_is_held() {
    let camera = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = camera.local_addr().unwrap().to_string();
    let (told, commands) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = [0; 64];
        while let Ok((count, from)) = camera.recv_from(&mut bytes) {
            let _ = camera.send_to(&[0x90, 0x41, 0xff], from);
            if told.send(bytes[..count].to_vec()).is_err() {
                return;
            }
        }
    });
    let hears = |window: &mut Harness<'_, App>, wanted: &[u8]| {
        until(window, "heard", |_| {
            commands.try_iter().any(|c| c == wanted)
        });
    };
    let mut window = window();
    wait(&mut window, "Black", true);
    let link = &window.state().session.link;
    let input = link.snapshot().show.inputs()[0].id;
    link.send(Action::SetPtz {
        input,
        camera: Some(mixora_core::PtzCamera {
            address,
            protocol: mixora_core::PtzProtocol::ViscaUdp,
        }),
    });
    click(&mut window, "PTZ");
    wait(&mut window, "Use this camera", true);
    let pad = window.get_by_label("Turn").rect();
    window.drag_at(pad.center() + eframe::egui::vec2(pad.width() / 4.0, 0.0));
    hears(&mut window, &[0x81, 1, 6, 1, 12, 1, 2, 3, 0xff]);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    window.drop_at(pad.right_center());
    hears(&mut window, &[0x81, 1, 6, 1, 1, 1, 3, 3, 0xff]);
    click(&mut window, "Home");
    hears(&mut window, &[0x81, 1, 6, 4, 0xff]);
    click(&mut window, "Remove");
    until(&mut window, "removed", |window| {
        let show = window.state().session.link.snapshot().show;
        show.inputs()[0].ptz.is_none()
    });
}

#[test]
fn a_title_is_filled_from_a_table() {
    let mut window = window();
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let folder = std::env::temp_dir().join(format!("mixora-app-data-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("scores.csv");
    std::fs::write(&file, "Team,Points\nLions,3\nBears,5\n").unwrap();
    let source = mixora_core::DataSource {
        name: "Scores".into(),
        from: file.to_str().unwrap().into(),
        ..Default::default()
    };
    let link = &window.state().session.link;
    link.send(Action::SetDataSource { source });
    link.send(Action::AddInput {
        name: "Board".into(),
        source: InputSource::Title {
            title: mixora_core::Title::default(),
        },
    });
    until(&mut window, "read", |w| {
        show(w).data().first().is_some_and(|data| data.row() == 1)
    });
    std::fs::remove_dir_all(&folder).unwrap();
    wait(&mut window, "Board", true);
    window.get_all_by_label("Edit").last().unwrap().click();
    for label in ["+ Data", "Scores", "Team", "Apply"] {
        click(&mut window, label);
    }
    until(&mut window, "filled", |w| {
        let show = show(w);
        let InputSource::Title { title } = &show.inputs().last().unwrap().source else {
            return false;
        };
        title.items.first().and_then(|item| item.text()) == Some("{Scores.Team}")
    });
    click(&mut window, "Data");
    click(&mut window, "Set up…");
    click(&mut window, "Scores");
    click(&mut window, "Bears");
    until(&mut window, "row 2", |w| show(w).data()[0].row() == 2);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Previous");
    until(&mut window, "row 1", |w| show(w).data()[0].row() == 1);
}

#[test]
fn a_comment_of_a_live_chat_is_picked() {
    use std::io::Write;

    let mut window = window();
    let row = |w: &Harness<'_, App>| {
        let show = w.state().session.link.snapshot().show;
        show.data().first().map(mixora_core::Data::row)
    };
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let source = mixora_core::DataSource {
        name: "Comments".into(),
        from: format!("irc://{}/news", server.local_addr().unwrap()),
        ..Default::default()
    };
    let link = &window.state().session.link;
    link.send(Action::SetDataSource { source });
    let (mut client, _) = server.accept().unwrap();
    let said = ":s 001 me :Hi\r\n:s 366 me #news :End\r\n\
                :ann!a@b PRIVMSG #news :Great show!\r\n:bob!a@b PRIVMSG #news :Hello from Oslo\r\n";
    client.write_all(said.as_bytes()).unwrap();
    until(&mut window, "nothing picked", |w| row(w) == Some(1));
    click(&mut window, "Data");
    click(&mut window, "Set up…");
    click(&mut window, "Comments");
    click(&mut window, "Great show!");
    until(&mut window, "the comment", |w| row(w) == Some(2));
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Show none");
    until(&mut window, "none", |w| row(w) == Some(1));
}

#[test]
fn a_title_is_shared_as_a_file() {
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let mut window = window();
    let name = format!("mixora-shared-{}.mixora-title", std::process::id());
    let path = std::env::temp_dir().join(name);
    let link = &window.state().session.link;
    link.send(Action::AddInput {
        name: "Guest name".into(),
        source: InputSource::Title {
            title: mixora_core::Title::lower_third("Ada", "Engineer"),
        },
    });
    wait(&mut window, "Guest name", true);
    let input = show(&window).inputs().last().unwrap().id;
    window.get_all_by_label("Edit").last().unwrap().click();
    wait(&mut window, "Save as a file…", true);
    let button = window.get_by_label("Save as a file…");
    assert!(!button.accesskit_node().is_disabled());
    click(&mut window, "Cancel");

    let save = Action::SaveTitle {
        input,
        path: path.clone(),
    };
    window.state().session.link.send(save);
    until(&mut window, "saved", |w| {
        w.state()
            .notice
            .as_ref()
            .is_some_and(|n| n.starts_with("Saved"))
    });
    let open = Action::OpenTitle { path: path.clone() };
    window.state().session.link.send(open);
    until(&mut window, "opened", |w| show(w).inputs().len() == 4);
    let shown = show(&window);
    let [.., saved, opened] = shown.inputs() else {
        unreachable!()
    };
    assert_eq!((&saved.name, &saved.source), (&opened.name, &opened.source));

    std::fs::write(&path, "{}").unwrap();
    let open = Action::OpenTitle { path: path.clone() };
    window.state().session.link.send(open);
    until(&mut window, "refused", |w| {
        let error = w.state().session.link.snapshot().error.clone();
        error.is_some_and(|e| e.contains("not a Mixora title"))
    });
    std::fs::remove_file(&path).unwrap();
}

#[cfg(feature = "gstreamer")]
#[test]
fn a_guest_is_invited_with_a_link() {
    let mut window = window();
    click(&mut window, "+ Add input");
    click(&mut window, "Guest");
    // Its port may be taken at first.
    until(&mut window, "the page for guests", |w| {
        w.state().guests.link("").is_ok()
    });
    click(&mut window, "Copy link");
    let copied = window
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| {
            let eframe::egui::OutputCommand::CopyText(text) = command else {
                return None;
            };
            Some(text.clone())
        });
    let link = copied.unwrap_or_else(|| panic!("{:?}", window.state().notice));
    let (address, key) = link.split_once("/join/").unwrap();
    assert!(address.starts_with("https://127.0.0.1:"), "{link}");
    assert!(key.len() >= 16, "{link}");
}

#[cfg(feature = "gstreamer")]
#[test]
fn a_guest_waits_until_let_in_and_chats() {
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let mut window = window();
    click(&mut window, "+ Add input");
    click(&mut window, "Guest");
    wait(&mut window, "Let in", true);
    let guest = show(&window).inputs().last().unwrap().id;
    let hello = Action::SendGuestMessage {
        input: guest,
        from: mixora_core::Sender::Guest,
        text: "Hello".into(),
    };
    window.state().session.link.send(hello);
    wait(&mut window, "Chat (1 new)", true);
    click(&mut window, "Chat (1 new)");
    wait(&mut window, "Hello", true);
    let field = eframe::egui::accesskit::Role::TextInput;
    window.get_by_role(field).click();
    window.step();
    window.get_by_role(field).type_text("On in five");
    window.step();
    click(&mut window, "Send");
    wait(&mut window, "On in five", true);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    assert_eq!(show(&window).guest_messages(guest).len(), 2);
    window.key_press(eframe::egui::Key::Escape);
    wait(&mut window, "Chat", true);
    click(&mut window, "Let in");
    wait(&mut window, "Make wait", true);
}

#[cfg(feature = "gstreamer")]
#[test]
fn ticked_inputs_are_recorded_to_the_captures_folder() {
    let folder = std::env::temp_dir().join(format!("mixora-inputs-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut window = window();
    window.state_mut().captures = Some(folder.clone());
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    let source = InputSource::Color {
        color: mixora_core::Rgba::BLACK,
    };
    let name = "Close/up".into();
    let link = &window.state().session.link;
    link.send(Action::AddInput { name, source });
    let recorded = |window: &Harness<'_, App>| show(window).outputs().inputs.len();
    click(&mut window, "Record inputs");
    let checkbox = eframe::egui::accesskit::Role::CheckBox;
    until(&mut window, "the new input", |w| {
        w.query_by_role_and_label(checkbox, "Close/up").is_some()
    });
    window.get_by_role_and_label(checkbox, "Close/up").click();
    until(&mut window, "one recorded", |w| recorded(w) == 1);
    click(&mut window, "Record all");
    until(&mut window, "all recorded", |w| {
        recorded(w) == show(w).inputs().len()
    });
    let count = recorded(&window);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Stop all");
    until(&mut window, "files saved", |w| {
        recorded(w) == 0 && show(w).outputs().finalizing.is_empty()
    });
    drop(window);
    let files = std::fs::read_dir(&folder).unwrap();
    let files: Vec<_> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(files.len(), count, "{files:?}");
    let name = format!("{count} Close-up-");
    assert!(files.iter().any(|f| f.starts_with(&name)), "{files:?}");
}

#[test]
fn scopes_show_the_picture_on_air() {
    let mut window = window();
    let link = &window.state().session.link;
    let input = link.snapshot().show.inputs()[0].id;
    link.send(Action::SetProgram { input });
    click(&mut window, "Layout");
    click(&mut window, "Panels");
    click(&mut window, "Scopes");
    for name in ["Waveform", "Vectorscope", "Histogram"] {
        wait(&mut window, name, true);
    }
    window.key_press(egui::Key::Escape);
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        let start = Instant::now();
        until(&mut window, "drawn", |_| start.elapsed().as_secs() > 0);
        window.render().unwrap().save(path).unwrap();
    }
}

/// Uses the example in examples/plugins.
#[test]
fn the_parts_of_a_plugin_are_used_with_a_click() {
    let mut window = window();
    let folder = window.guests.join("plugins");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/starter");
    std::fs::create_dir_all(folder.join("starter")).unwrap();
    std::fs::create_dir_all(folder.join("half-copied")).unwrap();
    for file in std::fs::read_dir(example).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), folder.join("starter").join(file.file_name())).unwrap();
    }
    let show = |window: &Harness<'_, App>| window.state().session.link.snapshot().show;
    click(&mut window, "Plugins");
    wait(&mut window, "Starter pack", true);
    wait(&mut window, "this folder has no plugin.json", true);
    window.run_steps(10);

    click(&mut window, "Blue wall");
    until(&mut window, "the input", |w| show(w).inputs().len() == 3);
    click(&mut window, "Circle");
    until(&mut window, "the transition", |w| {
        show(w).custom_transitions()[0].is_some()
    });
    click(&mut window, "Show every input");
    until(&mut window, "the script", |w| show(w).scripts().len() == 1);

    let inputs = show(&window).inputs().to_vec();
    let black = inputs.iter().find(|i| i.name == "Black").unwrap().id;
    let pick = |window: &mut Window| {
        window.get_by_value("Pick an input").click();
        window.run_steps(5);
        window.get_by_role_and_label(Role::Button, "Black").click();
        window.run_steps(5);
    };
    let amount = |w: &Harness<'_, App>| {
        let show = show(w);
        let effect = show.input(black).unwrap().effect.as_ref();
        effect.map(|effect| effect.amount)
    };
    pick(&mut window);
    click(&mut window, "Negative");
    until(&mut window, "the effect", |w| amount(w) == Some(1.0));

    click(&mut window, "Looks");
    window.run_steps(10);
    pick(&mut window);
    click(&mut window, "Show on Preview");
    until(&mut window, "preview", |w| show(w).preview() == Some(black));
    click(&mut window, "Overlay 1");
    until(&mut window, "the overlay", |w| {
        show(w).overlays().first() == Some(&Some(black))
    });
    if let Ok(path) = std::env::var("MIXORA_LOOK") {
        window.render().unwrap().save(path).unwrap();
    }
    click(&mut window, "Overlay 1");
    until(&mut window, "no overlay", |w| {
        show(w).overlays().iter().flatten().next().is_none()
    });
    let slider = window.get_by_role_and_label(Role::Slider, "Effect amount");
    slider.focus();
    window.step();
    window.key_press(egui::Key::ArrowRight);
    until(&mut window, "less of the effect", |w| {
        amount(w).is_some_and(|amount| amount < 0.5)
    });

    window.get_by_role(Role::PasswordInput).click();
    window.step();
    window.get_by_role(Role::PasswordInput).type_text("secret");
    window.step();
    click(&mut window, "Add to Stream");
    click(&mut window, "Stream");
    click(&mut window, "Use later");
    until(&mut window, "the destination", |w| {
        show(w).outputs().has_destinations()
    });
    // The graphics card took both shaders.
    assert_eq!(window.state().session.link.snapshot().error, None);
}

#[test]
fn a_plugin_is_removed_with_two_clicks() {
    let mut window = window();
    let folder = window.guests.join("plugins");
    std::fs::create_dir_all(folder.join("half-copied")).unwrap();
    click(&mut window, "Plugins");
    window.run_steps(10);
    click(&mut window, "Remove");
    wait(&mut window, "Click again to remove", true);
    assert!(folder.join("half-copied").exists());
    click(&mut window, "Click again to remove");
    wait(&mut window, "Removed half-copied", true);
    wait(&mut window, "There are no plugins in it.", true);
    assert!(!folder.join("half-copied").exists());

    // Only web addresses that are safe.
    let address = |window: &Harness<'_, App>, text: Option<&str>| {
        let mut fields = window.get_all_by_role(Role::TextInput);
        let hint = Some("https:// address of a zip file");
        let field = fields.find(|f| f.accesskit_node().placeholder() == hint);
        match text {
            Some(text) => field.unwrap().type_text(text),
            None => field.unwrap().click(),
        }
    };
    for text in [None, Some("http://example.org/pack.zip")] {
        address(&window, text);
        window.step();
    }
    click(&mut window, "Install");
    wait(&mut window, "its address has to start with https://", true);
}
