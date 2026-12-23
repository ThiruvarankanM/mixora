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

/// Draws the window until `label` is there or gone.
fn wait(window: &mut Harness<'_, App>, label: &str, there: bool) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        window.step();
        if window.query_all_by_label(label).next().is_some() == there {
            return;
        }
        assert!(Instant::now() < end, "{label}: expected {there}");
        std::thread::sleep(Duration::from_millis(20));
    }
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
