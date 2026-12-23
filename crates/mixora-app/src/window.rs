//! Drives the whole window off screen.

use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mixora_core::{Action, Show, Template, VideoFormat};

use crate::app::{App, Controls};
use crate::layout::Layouts;

fn window<'a>() -> Harness<'a, App> {
    let mut show = Show::new(VideoFormat::default()).unwrap();
    let template = Template::Basic;
    show.apply(Action::UseTemplate { template }).unwrap();
    let controls = Controls {
        listen: None,
        listen_tcp: None,
        listen_compat: None,
        bindings: Vec::new(),
        midi: None,
        layouts: Layouts::default(),
    };
    Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu()
        .build_eframe(|cc| App::new(cc, show, None, controls).unwrap())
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
fn panels_can_be_shown_from_the_layout_menu() {
    let mut window = window();
    wait(&mut window, "Recording", false);
    click(&mut window, "Layout");
    click(&mut window, "Panels");
    wait(&mut window, "Program", true);
    let boxes = window.get_all_by_label("Audio buses");
    boxes.last().unwrap().click();
    wait(&mut window, "Recording", true);
    wait(&mut window, "Cut", true);
}
