use eframe::egui::{self, Color32};
use mixora_core::{Action, Feed, Input, MultiviewLayout, Screen, ScreenSource, Show, View};

use crate::app::drop_down;
use crate::session::Session;

/// Displays offered for fullscreen output; egui does not list connected monitors.
const DISPLAYS: usize = 4;

/// Picks what each fullscreen output shows and where.
pub fn screens(ui: &mut egui::Ui, show: &Show) -> Option<Action> {
    let mut action = None;
    egui::Grid::new("screens").show(ui, |ui| {
        for (number, screen) in (1..).zip(show.screens()) {
            let mut next = *screen;
            ui.label(format!("Screen {number}"));
            source(ui, number, &mut next.source, show.inputs());
            display(ui, number, &mut next.display);
            ui.end_row();
            if next != *screen {
                action = Some(set(number, next));
            }
        }
    });
    action
}

/// Picks what other programs on the network can receive.
pub fn omt(ui: &mut egui::Ui, show: &Show) -> Option<Action> {
    let mut action = None;
    let fixed = [
        (Feed::Program, "Program"),
        (Feed::Preview, "Preview"),
        (Feed::Multiview, "Multiview"),
    ];
    let named = show
        .inputs()
        .iter()
        .map(|i| (Feed::Input { input: i.id }, i.name.as_str()));
    egui::ScrollArea::vertical()
        .id_salt("omt-outputs")
        .max_height(160.0)
        .show(ui, |ui| {
            for (feed, name) in fixed.into_iter().chain(named) {
                let mut on = show.omt_outputs().contains(&feed);
                let sent = ui.checkbox(&mut on, name);
                if sent
                    .on_hover_text(format!("Send {name} over OMT"))
                    .changed()
                {
                    action = Some(Action::SetOmtOutput { feed, on });
                }
            }
        });
    action
}

/// Lays out the multiview.
pub fn multiview(ui: &mut egui::Ui, show: &Show) -> Option<Action> {
    let mut next = show.multiview().clone();
    let mut views = show.multiview_views();
    drop_down(ui, "multiview-layout", layout_name(next.layout), |ui| {
        for layout in MultiviewLayout::ALL {
            ui.selectable_value(&mut next.layout, layout, layout_name(layout));
        }
    });
    next.views.truncate(next.layout.areas().len());
    let mut labels = !next.hide_labels;
    let mut meters = !next.hide_meters;
    ui.checkbox(&mut labels, "Names");
    ui.checkbox(&mut meters, "Audio meters");
    next.hide_labels = !labels;
    next.hide_meters = !meters;
    let mut automatic = next.views.is_empty();
    if ui
        .checkbox(&mut automatic, "Fill automatically")
        .on_hover_text("Preview, program and then every input in order")
        .changed()
    {
        next.views = if automatic { Vec::new() } else { views.clone() };
        next.views.truncate(next.layout.areas().len());
    }
    if !automatic && next.layout == show.multiview().layout {
        egui::Grid::new("multiview-views").show(ui, |ui| {
            for (number, view) in (1..).zip(&mut views) {
                ui.label(format!("{number}"));
                view_picker(ui, number, view, show.inputs());
                if number % 2 == 0 {
                    ui.end_row();
                }
            }
        });
        if views != show.multiview_views() {
            next.views = views;
        }
    }
    (next != *show.multiview()).then_some(Action::SetMultiview { multiview: next })
}

/// Shows a window for every screen that has a display; returns the ones the operator closed.
pub fn windows(ctx: &egui::Context, show: &Show, session: &Session) -> Vec<Action> {
    let mut actions = Vec::new();
    for (index, screen) in show.screens().iter().enumerate() {
        let Some(display) = screen.display else {
            continue;
        };
        let texture = match screen.source {
            ScreenSource::Program => session.program,
            ScreenSource::Preview => session.preview,
            _ => session.screens[index],
        };
        if window(ctx, index + 1, display, texture, session.aspect) {
            let off = Screen {
                display: None,
                ..*screen
            };
            actions.push(set(index + 1, off));
        }
    }
    actions
}

fn set(screen: usize, Screen { source, display }: Screen) -> Action {
    Action::SetScreen {
        screen,
        source,
        display,
    }
}

/// Shows a picture on a display; true once the operator closes it.
fn window(
    ctx: &egui::Context,
    number: usize,
    display: usize,
    texture: egui::TextureId,
    aspect: f32,
) -> bool {
    ctx.show_viewport_immediate(
        // A window that moves to a display of another size would draw outside its old surface.
        egui::ViewportId::from_hash_of(("screen", number, display)),
        egui::ViewportBuilder::default()
            .with_title(format!("Mixora Screen {number}"))
            .with_monitor(display - 1),
        |ui, _| {
            let rect = ui.max_rect();
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            let size = crate::app::fit(rect.size(), aspect);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(
                texture,
                egui::Rect::from_center_size(rect.center(), size),
                uv,
                Color32::WHITE,
            );
            ui.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape))
        },
    )
}

fn source(ui: &mut egui::Ui, number: usize, selected: &mut ScreenSource, inputs: &[Input]) {
    let fixed = [
        (ScreenSource::Program, "Program"),
        (ScreenSource::Preview, "Preview"),
        (ScreenSource::Multiview, "Multiview"),
        (ScreenSource::Black, "Black"),
    ];
    let named = inputs
        .iter()
        .map(|i| (ScreenSource::Input { input: i.id }, i.name.as_str()));
    picker(
        ui,
        ("screen-source", number),
        selected,
        fixed.into_iter().chain(named),
    );
}

fn view_picker(ui: &mut egui::Ui, number: usize, selected: &mut View, inputs: &[Input]) {
    let fixed = [
        (View::Preview, "Preview"),
        (View::Program, "Program"),
        (View::Clock, "Clock"),
        (View::Empty, "Empty"),
    ];
    let named = inputs
        .iter()
        .map(|i| (View::Input { input: i.id }, i.name.as_str()));
    picker(
        ui,
        ("multiview-view", number),
        selected,
        fixed.into_iter().chain(named),
    );
}

fn picker<'a, T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: (&str, usize),
    selected: &mut T,
    choices: impl Iterator<Item = (T, &'a str)> + Clone,
) {
    let name = choices
        .clone()
        .find(|(value, _)| value == selected)
        .map_or("", |(_, name)| name);
    drop_down(ui, id, name, |ui| {
        for (value, name) in choices {
            ui.selectable_value(selected, value, name);
        }
    });
}

fn display(ui: &mut egui::Ui, number: usize, selected: &mut Option<usize>) {
    let name = |display: Option<usize>| display.map_or("Off".into(), |d| format!("Display {d}"));
    // A display picked over the API can be past the ones offered here.
    let last = DISPLAYS.max(selected.unwrap_or(0));
    drop_down(ui, ("screen-display", number), &name(*selected), |ui| {
        for choice in std::iter::once(None).chain((1..=last).map(Some)) {
            ui.selectable_value(selected, choice, name(choice));
        }
    });
}

fn layout_name(layout: MultiviewLayout) -> &'static str {
    match layout {
        MultiviewLayout::TwoAndEight => "2 large, 8 small",
        MultiviewLayout::OneAndFive => "1 large, 5 small",
        MultiviewLayout::Four => "4 equal",
        MultiviewLayout::Nine => "9 equal",
        MultiviewLayout::Sixteen => "16 equal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_offered_to_the_network() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        let mut show = Show::new(mixora_core::VideoFormat::default()).unwrap();
        let color = mixora_core::Rgba::BLACK;
        show.apply(Action::AddInput {
            name: "Camera".into(),
            source: mixora_core::InputSource::Color { color },
        })
        .unwrap();
        let mut harness = Harness::new_ui_state(
            |ui, show| {
                if let Some(action) = omt(ui, show) {
                    show.apply(action).unwrap();
                }
            },
            show,
        );
        for name in ["Program", "Camera"] {
            harness.get_by_label(name).click();
            harness.run();
        }
        let input = harness.state().inputs()[0].id;
        let both = [Feed::Program, Feed::Input { input }];
        assert_eq!(harness.state().omt_outputs(), both);
        harness.get_by_label("Program").click();
        harness.run();
        assert_eq!(harness.state().omt_outputs(), [Feed::Input { input }]);
    }

    #[test]
    fn escape_closes_only_the_screen_it_is_pressed_on() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let program = egui::TextureId::User(7);
        let output_keys = Rc::new(RefCell::new(Vec::new()));
        let shown = Rc::new(Cell::new(None));
        let (keys, seen) = (output_keys.clone(), shown.clone());
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let input = egui::RawInput {
                viewport_id: viewport.ids.this,
                viewports: std::iter::once((viewport.ids.this, egui::ViewportInfo::default()))
                    .collect(),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1920.0, 1200.0),
                )),
                events: keys.take(),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            let picture = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill_texture_id() == program => Some(r.rect.size()),
                egui::Shape::Mesh(m) if m.texture_id == program => Some(m.calc_bounds().size()),
                _ => None,
            });
            seen.set(viewport.builder.monitor.zip(picture));
            output.drop_without_applying_deltas();
        });
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let frame = |events| {
            let mut closed = false;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                closed = window(ui.ctx(), 1, 2, program, 16.0 / 9.0);
            });
            let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
            assert!(!commands.contains(&egui::ViewportCommand::Close));
            output.drop_without_applying_deltas();
            closed
        };
        assert!(!frame(vec![]));
        assert_eq!(shown.get(), Some((1, egui::vec2(1920.0, 1080.0))));
        assert!(!frame(vec![key(egui::Key::Escape)]));
        output_keys.borrow_mut().push(key(egui::Key::Space));
        assert!(!frame(vec![]));
        output_keys.borrow_mut().push(key(egui::Key::Escape));
        assert!(frame(vec![]));
    }
}
