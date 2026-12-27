use std::path::{Path, PathBuf};
use std::time::Duration;

use mixora_core::{
    Action, DataSource, Event, FrameRate, InputId, InputSource, Mix, Motion, MotionEffect, Rgba,
    Show, Template, Ticker, Title, TitleItem, Transform, VideoFormat,
};
use mixora_engine::{Engine, LoadError};
use mixora_render::{Output, RenderError};

fn engine(show: Show) -> Option<Engine> {
    match Engine::new(show) {
        Ok(engine) => Some(engine),
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn show() -> Show {
    Show::new(VideoFormat {
        width: 32,
        height: 32,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap()
}

fn image_input(path: PathBuf) -> Action {
    Action::AddInput {
        name: "Logo".into(),
        source: InputSource::Image { path },
    }
}

#[test]
fn image_input_is_decoded_and_rendered() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-blue.png");
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
        .save(&path)
        .unwrap();
    let Some(mut engine) = engine(show()) else {
        return;
    };
    engine.apply(image_input(path)).unwrap();
    engine
        .apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    engine.finish_loading();
    assert!(engine.load_error(InputId(1)).is_none());

    engine
        .run_for(Duration::from_millis(20), |_, _| {})
        .unwrap();
    assert_eq!(
        engine.renderer().read_pixels(Output::Program).unwrap()[..4],
        [0, 0, 255, 255]
    );
}

#[test]
fn a_mix_takes_the_place_of_an_image_and_is_switched_on_air() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-mix.png");
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
        .save(&path)
        .unwrap();
    let Some(mut engine) = engine(show()) else {
        return;
    };
    engine.apply(image_input(path.clone())).unwrap();
    engine.apply(image_input(path)).unwrap();
    let source = InputSource::Color {
        color: Rgba([255, 0, 0, 255]),
    };
    let name = "Red".into();
    engine.apply(Action::AddInput { name, source }).unwrap();
    let mix = InputId(1);
    engine.apply(Action::SetProgram { input: mix }).unwrap();
    engine.finish_loading();
    let source = InputSource::Mix {
        mix: Mix {
            preview: Some(InputId(2)),
            program: Some(InputId(3)),
            transition: None,
        },
    };
    let change = Action::SetSource { input: mix, source };
    engine.apply(change).unwrap();
    engine.finish_loading();
    assert!(engine.load_error(mix).is_none());

    let picture = |engine: &mut Engine| {
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        <[u8; 4]>::try_from(&pixels[..4]).unwrap()
    };
    assert_eq!(picture(&mut engine), [255, 0, 0, 255]);
    engine.apply(Action::CutMix { mix }).unwrap();
    assert_eq!(picture(&mut engine), [0, 0, 255, 255]);
}

#[test]
fn a_title_is_drawn_and_can_change_on_air() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let input = InputId(1);
    let filled = |color| Title {
        items: vec![TitleItem::Box {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 0.5,
            color,
            motion: Motion::default(),
        }],
        ..Title::default()
    };
    engine
        .apply(Action::AddInput {
            name: "Name".into(),
            source: InputSource::Title {
                title: filled(Rgba([255, 0, 0, 255])),
            },
        })
        .unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    engine.finish_loading();
    let picture = |engine: &mut Engine| {
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        engine.renderer().read_pixels(Output::Program).unwrap()
    };
    let pixels = picture(&mut engine);
    assert_eq!(pixels[..4], [255, 0, 0, 255]);
    assert_eq!(pixels[pixels.len() - 4..], [0, 0, 0, 255]);

    let title = filled(Rgba([0, 255, 0, 255]));
    engine.apply(Action::SetTitle { input, title }).unwrap();
    engine.finish_loading();
    assert_eq!(picture(&mut engine)[..4], [0, 255, 0, 255]);
}

#[test]
fn title_items_move_on_and_off_air() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let input = InputId(1);
    let bar = |y, delay_ms| TitleItem::Box {
        x: 0.0,
        y,
        width: 1.0,
        height: 0.5,
        color: Rgba([255, 0, 0, 255]),
        motion: Motion {
            effect: MotionEffect::Fade,
            delay_ms,
            duration_ms: 100,
        },
    };
    let title = Title {
        items: vec![bar(0.0, 0), bar(0.5, 200)],
        ..Title::default()
    };
    let source = InputSource::Title { title };
    let name = "Name".into();
    engine.apply(Action::AddInput { name, source }).unwrap();
    engine.finish_loading();
    assert!(engine.load_error(input).is_none());
    let mut show = |on| {
        let action = Action::SetOverlay {
            channel: 1,
            input: on,
        };
        engine.apply(action).unwrap();
        let mut seen = Vec::new();
        for _ in 0..24 {
            engine
                .run_for(Duration::from_millis(17), |_, _| {})
                .unwrap();
            let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
            seen.push((pixels[0], pixels[pixels.len() - 4]));
        }
        seen
    };
    let on = show(Some(input));
    assert!(on[0].0 < 100, "{on:?}");
    assert!(on.contains(&(255, 0)), "{on:?}");
    assert_eq!(on.last(), Some(&(255, 255)), "{on:?}");
    let off = show(None);
    assert!(off.contains(&(255, 0)), "{off:?}");
    assert_eq!(off.last(), Some(&(0, 0)), "{off:?}");
}

#[test]
fn a_title_with_a_missing_image_keeps_the_old_one_on_air() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("title-logo.png");
    let _ = std::fs::remove_file(&path);
    let input = InputId(1);
    let title = |item| Title {
        items: vec![item],
        ..Title::default()
    };
    let (x, y, width, height) = (0.0, 0.0, 1.0, 1.0);
    let color = Rgba([255, 0, 0, 255]);
    let source = InputSource::Title {
        title: title(TitleItem::Box {
            x,
            y,
            width,
            height,
            color,
            motion: Motion::default(),
        }),
    };
    let name = "Name".into();
    engine.apply(Action::AddInput { name, source }).unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    let picture = |engine: &mut Engine| {
        engine.finish_loading();
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        engine.renderer().read_pixels(Output::Program).unwrap()[..4].to_vec()
    };
    assert_eq!(picture(&mut engine), color.0);

    let title = title(TitleItem::Image {
        path: path.clone(),
        x,
        y,
        width,
        height,
        motion: Motion::default(),
    });
    engine.apply(Action::SetTitle { input, title }).unwrap();
    assert_eq!(picture(&mut engine), color.0);
    assert!(engine.load_error(input).is_some());

    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
        .save(&path)
        .unwrap();
    engine.apply(Action::RetryInput { input }).unwrap();
    assert_eq!(picture(&mut engine), [0, 0, 255, 255]);
    assert!(engine.load_error(input).is_none());
}

#[test]
fn a_countdown_redraws_itself_and_runs_a_trigger_at_zero() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let input = InputId(1);
    let mut apply = |action| {
        engine
            .apply(serde_json::from_value(action).unwrap())
            .unwrap()
    };
    apply(serde_json::json!({
        "action": "add_input", "name": "Countdown", "source": {"type": "title", "title": {
            "items": [{"type": "text", "text": "{timer}", "x": 0.5, "y": 0.0, "size": 0.8, "align": "center"}],
            "timer": {"count": "down", "length_ms": 1500},
        }},
    }));
    apply(serde_json::json!({
        "action": "set_trigger", "trigger": {
            "name": "Off", "when": {"event": "timer_ended", "input": 1},
            "actions": [{"action": "set_overlay", "channel": 1, "input": null}],
        },
    }));
    apply(serde_json::json!({"action": "set_overlay", "channel": 1, "input": 1}));
    apply(serde_json::json!({"action": "start_timer", "input": 1}));
    engine.finish_loading();
    let events = engine.subscribe();
    let mut picture = |ms| {
        engine
            .run_for(Duration::from_millis(ms), |_, _| {})
            .unwrap();
        engine.renderer().read_pixels(Output::Program).unwrap()
    };
    let two = picture(100);
    let one = picture(900);
    let off = picture(900);
    assert!(two != one && one != off && two != off);
    assert!(off.chunks(4).all(|pixel| pixel == [0, 0, 0, 255]));
    let ticks: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::TimerTicked { seconds, .. } => Some(Some(seconds)),
            Event::TimerEnded { .. } => Some(None),
            _ => None,
        })
        .collect();
    assert_eq!(ticks, [Some(1), Some(0), None]);
    assert_eq!(engine.show().overlays()[0], None);
    assert!(!engine.show().timers()[0].running);
    assert_eq!(engine.show().timers()[0].input, input);
}

#[test]
fn retry_reloads_restored_media_without_changing_the_bus() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("restored.png");
    let _ = std::fs::remove_file(&path);
    let input = InputId(1);
    engine.apply(image_input(path.clone())).unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    engine.finish_loading();
    assert!(engine.load_error(input).is_some());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
        .save(&path)
        .unwrap();
    engine.apply(Action::RetryInput { input }).unwrap();
    assert!(engine.apply(Action::RetryInput { input }).is_err());
    engine.finish_loading();
    assert!(engine.load_error(input).is_none());
    assert_eq!(engine.show().program(), Some(input));
}

#[test]
fn a_failed_input_brings_up_a_slate_and_its_return_removes_it() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("slate-returns.png");
    let _ = std::fs::remove_file(&path);
    let events = engine.subscribe();
    let (input, slate) = (InputId(1), InputId(2));
    let trigger = |name: &str, event: &str, to: Option<InputId>| -> Action {
        serde_json::from_value(serde_json::json!({
            "action": "set_trigger",
            "trigger": {
                "name": name,
                "when": { "event": event, "input": input },
                "actions": [{ "action": "set_overlay", "channel": 1, "input": to }],
            },
        }))
        .unwrap()
    };
    engine
        .apply(trigger("Slate on", "input_failed", Some(slate)))
        .unwrap();
    engine
        .apply(trigger("Slate off", "input_recovered", None))
        .unwrap();
    engine.apply(image_input(path.clone())).unwrap();
    engine
        .apply(Action::AddInput {
            name: "Slate".into(),
            source: InputSource::Color {
                color: mixora_core::Rgba::BLACK,
            },
        })
        .unwrap();

    engine.finish_loading();
    let run = Duration::from_millis(100);
    engine.run_for(run, |_, _| {}).unwrap();
    assert_eq!(engine.show().overlays()[0], Some(slate));

    engine.apply(Action::RetryInput { input }).unwrap();
    engine.finish_loading();
    engine.run_for(run, |_, _| {}).unwrap();
    assert_eq!(engine.show().overlays()[0], Some(slate));

    image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
        .save(&path)
        .unwrap();
    engine.apply(Action::RetryInput { input }).unwrap();
    engine.finish_loading();
    engine.run_for(run, |_, _| {}).unwrap();
    assert_eq!(engine.show().overlays()[0], None);

    let seen: Vec<Event> = events.try_iter().collect();
    let failed = |e: &&Event| matches!(e, Event::InputFailed { input: i, .. } if *i == input);
    assert_eq!(seen.iter().filter(failed).count(), 1, "{seen:?}");
    let recovered = |e: &&Event| **e == Event::InputRecovered { input };
    assert_eq!(seen.iter().filter(recovered).count(), 1, "{seen:?}");
}

#[test]
fn missing_image_keeps_input_and_reports_error() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-missing.png");
    engine.apply(image_input(missing)).unwrap();
    engine.finish_loading();
    assert!(engine.show().input(InputId(1)).is_some());
    assert!(matches!(
        engine.load_error(InputId(1)),
        Some(LoadError::Media(_))
    ));

    engine
        .apply(Action::RemoveInput { input: InputId(1) })
        .unwrap();
    assert!(engine.load_error(InputId(1)).is_none());
}

#[test]
fn image_loads_without_blocking_and_arrives_while_running() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-async.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 0, 255]))
        .save(&path)
        .unwrap();
    let Some(mut engine) = engine(show()) else {
        return;
    };
    engine.apply(image_input(path)).unwrap();
    engine
        .apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    engine
        .run_for(Duration::from_millis(500), |_, _| {})
        .unwrap();
    assert_eq!(
        engine.renderer().read_pixels(Output::Program).unwrap()[..4],
        [255, 255, 0, 255]
    );
}

#[test]
fn images_in_a_loaded_show_are_decoded() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-saved.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 255]))
        .save(&path)
        .unwrap();
    let mut saved = show();
    saved.apply(image_input(path)).unwrap();
    saved
        .apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    let loaded = Show::from_show_file(&saved.to_show_file()).unwrap();

    let Some(mut engine) = engine(loaded) else {
        return;
    };
    engine.finish_loading();
    engine
        .run_for(Duration::from_millis(20), |_, _| {})
        .unwrap();
    assert_eq!(
        engine.renderer().read_pixels(Output::Program).unwrap()[..4],
        [0, 255, 0, 255]
    );
}

#[test]
fn missing_camera_keeps_input_and_reports_error() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    engine
        .apply(Action::AddInput {
            name: "Camera".into(),
            source: InputSource::Camera {
                device: "no camera has this name".into(),
            },
        })
        .unwrap();
    engine.finish_loading();
    assert!(engine.show().input(InputId(1)).is_some());
    assert!(matches!(
        engine.load_error(InputId(1)),
        Some(LoadError::Media(_))
    ));
}

#[test]
fn audio_device_needs_an_audio_mixer() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    engine
        .apply(Action::AddInput {
            name: "Mic".into(),
            source: InputSource::AudioDevice {
                device: String::new(),
                channels: Vec::new(),
            },
        })
        .unwrap();
    assert!(matches!(
        engine.load_error(InputId(1)),
        Some(LoadError::NoAudio)
    ));
}

#[test]
fn a_pdf_turns_its_pages_on_air() {
    let page = |number: usize, color| {
        let contents = number + 1;
        format!(
            "{number} 0 obj\n<< /Type /Page /Parent 2 0 R /Contents {contents} 0 R >>\nendobj\n\
             {contents} 0 obj\n<< /Length 28 >>\nstream\n{color} rg 0 0 100 100 re f \nendstream\nendobj\n"
        )
    };
    let text = format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 100 100] >>\nendobj\n\
         {}{}trailer\n<< /Root 1 0 R >>\n%%EOF\n",
        page(3, "1 0 0"),
        page(5, "0 0 1"),
    );
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-pages.pdf");
    std::fs::write(&path, text).unwrap();
    red_turns_to_blue(&path);
}

#[test]
#[ignore = "needs LibreOffice"]
fn a_presentation_turns_its_slides_on_air() {
    red_turns_to_blue(Path::new("tests/fixtures/slides.pptx"));
}

#[test]
fn a_presentation_that_is_not_there_is_reported() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let source = serde_json::json!({ "type": "pdf", "path": "missing.pptx" });
    let source = serde_json::from_value(source).unwrap();
    let name = "Slides".into();
    engine.apply(Action::AddInput { name, source }).unwrap();
    engine.finish_loading();
    let error = engine.load_error(InputId(1)).unwrap().to_string();
    assert!(error.contains("missing.pptx"), "{error}");
}

/// Checks a file whose first page is red and whose second and last one is blue.
fn red_turns_to_blue(path: &Path) {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let input = InputId(1);
    let source = serde_json::json!({ "type": "pdf", "path": path });
    let source = serde_json::from_value(source).unwrap();
    let name = "Slides".into();
    let events = engine.subscribe();
    engine.apply(Action::AddInput { name, source }).unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    let mut shown = |action: Option<Action>| {
        if let Some(action) = action {
            engine.apply(action).unwrap();
        }
        engine.finish_loading();
        assert!(engine.load_error(input).is_none());
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        // A wide slide leaves black above it.
        let middle = (16 * 32 + 16) * 4;
        engine.renderer().read_pixels(Output::Program).unwrap()[middle..middle + 4].to_vec()
    };
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    assert_eq!(shown(None), red);
    assert_eq!(shown(Some(Action::NextItem { input })), blue);
    assert_eq!(shown(Some(Action::NextItem { input })), blue);
    assert_eq!(shown(Some(Action::SetItem { input, item: 1 })), red);
    let turned: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::PageChanged { page, pages, .. } => Some((page, pages)),
            _ => None,
        })
        .collect();
    assert_eq!(turned, [(1, 2), (2, 2), (1, 2)]);
}

#[test]
fn an_input_changes_its_source_on_air() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let [blue, green] = [
        ("swap-blue.png", [0, 0, 255, 255]),
        ("swap-green.png", [0, 255, 0, 255]),
    ]
    .map(|(name, color)| {
        let path = dir.join(name);
        image::RgbaImage::from_pixel(4, 4, image::Rgba(color))
            .save(&path)
            .unwrap();
        path
    });
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let input = InputId(1);
    let set = |source| Action::SetSource { input, source };
    let image = |path: &PathBuf| set(InputSource::Image { path: path.clone() });
    let shown = |engine: &mut Engine| {
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        engine.renderer().read_pixels(Output::Program).unwrap()[..4].to_vec()
    };
    engine.apply(image_input(blue.clone())).unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    engine.finish_loading();
    assert_eq!(shown(&mut engine), [0, 0, 255, 255]);

    // Only the last of several changes counts.
    engine.apply(image(&"missing.png".into())).unwrap();
    engine.apply(image(&green)).unwrap();
    engine.finish_loading();
    assert!(engine.load_error(input).is_none());
    assert_eq!(shown(&mut engine), [0, 255, 0, 255]);

    engine.apply(image(&"missing.png".into())).unwrap();
    engine.finish_loading();
    assert!(engine.load_error(input).is_some());
    assert_eq!(
        shown(&mut engine),
        [0, 0, 0, 255],
        "the old picture is gone"
    );

    let events = engine.subscribe();
    let color = Rgba([255, 0, 0, 255]);
    engine.apply(image(&blue)).unwrap();
    engine.apply(set(InputSource::Color { color })).unwrap();
    engine.finish_loading();
    assert_eq!(shown(&mut engine), [255, 0, 0, 255]);
    assert!(
        events
            .try_iter()
            .any(|e| e == Event::InputRecovered { input })
    );
}

#[test]
fn templates_render_and_their_layouts_follow_a_chosen_source() {
    for template in Template::ALL {
        let Some(mut engine) = engine(show()) else {
            return;
        };
        engine.apply(Action::UseTemplate { template }).unwrap();
        engine.finish_loading();
        for input in engine.show().inputs().to_vec() {
            assert!(engine.load_error(input.id).is_none(), "{}", input.name);
        }
        if template != Template::Presentation {
            continue;
        }
        let find = |name: &str| engine.show().inputs().iter().find(|i| i.name == name);
        let slides = find("Slides").unwrap().id;
        let both = find("Slides and camera").unwrap().id;
        let color = Rgba([255, 0, 0, 255]);
        let source = InputSource::Color { color };
        engine.apply(Action::SetProgram { input: both }).unwrap();
        let input = slides;
        engine.apply(Action::SetSource { input, source }).unwrap();
        engine.finish_loading();
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        let at = |x: usize, y: usize| &pixels[(y * 32 + x) * 4..][..3];
        assert_eq!(at(12, 16), [255, 0, 0], "the slides");
        assert_eq!(at(27, 8), [0, 0, 0], "above the camera");
        assert_ne!(at(27, 21), [0, 0, 0], "the camera");
    }
}

#[test]
fn a_ticker_runs_through_its_area_while_on_air() {
    let format = VideoFormat {
        width: 480,
        height: 270,
        ..VideoFormat::default()
    };
    let Some(mut engine) = engine(Show::new(format).unwrap()) else {
        return;
    };
    let input = InputId(1);
    let ticker = |text: &str, speed| Title {
        items: vec![TitleItem::Ticker(Ticker {
            text: text.into(),
            x: 0.25,
            y: 0.0,
            width: 0.5,
            size: 0.1,
            speed,
            bold: true,
            ..Ticker::default()
        })],
        ..Title::default()
    };
    // Wider than any single texture.
    let long = ticker(&"MMMM\n".repeat(400), 1.0);
    let source = InputSource::Title { title: long };
    let name = "News".into();
    engine.apply(Action::AddInput { name, source }).unwrap();
    engine.finish_loading();
    assert!(engine.load_error(input).is_none());
    // The columns with letters in them, as the first and last.
    let seen = |engine: &mut Engine, output| {
        engine
            .run_for(Duration::from_millis(17), |_, _| {})
            .unwrap();
        let pixels = engine.renderer().read_pixels(output).unwrap();
        let width = format.width as usize;
        let lit = |at: &usize| pixels[at * 4] > 60;
        let columns = (0..pixels.len() / 4).filter(lit).map(|at| at % width);
        columns.fold((width, 0), |(first, last), x| (first.min(x), last.max(x)))
    };
    engine.apply(Action::SetPreview { input }).unwrap();
    let standing = seen(&mut engine, Output::Preview);
    assert!(standing.0 < 125 && standing.1 > 350, "{standing:?}");
    engine.apply(Action::SetProgram { input }).unwrap();
    let first = seen(&mut engine, Output::Program);
    assert!(first.0 > 325, "{first:?}");
    for _ in 0..60 {
        seen(&mut engine, Output::Program);
    }
    let full = seen(&mut engine, Output::Program);
    assert!((120..140).contains(&full.0), "{full:?}");
    assert!((340..360).contains(&full.1), "{full:?}");

    let title = ticker("\n", 1.0);
    engine.apply(Action::SetTitle { input, title }).unwrap();
    engine.finish_loading();
    assert_eq!(seen(&mut engine, Output::Program).1, 0);
}

#[test]
fn moving_in_shows_the_full_detail_of_a_large_picture() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-stripes.png");
    // Twice the size of the show, with stripes one pixel wide.
    image::RgbaImage::from_fn(64, 64, |x, _| {
        let light = if x % 2 == 0 { 255 } else { 0 };
        image::Rgba([light, light, light, 255])
    })
    .save(&path)
    .unwrap();
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let wide = InputId(1);
    engine.apply(image_input(path)).unwrap();
    engine.apply(Action::SetProgram { input: wide }).unwrap();
    engine.finish_loading();
    engine
        .apply(Action::MoveInput {
            input: wide,
            transform: Transform {
                scale: 2.0,
                x: 0.5,
                ..Transform::IDENTITY
            },
            duration_ms: 200,
        })
        .unwrap();
    let mut arrived = false;
    engine
        .run_for(Duration::from_secs(1), |_, engine| {
            arrived |= engine.show().input(wide).unwrap().transform.scale >= 2.0;
        })
        .unwrap();
    assert!(arrived);
    let stripes = |engine: &Engine| {
        let picture = engine.renderer().read_pixels(Output::Program).unwrap();
        let row = picture[..32 * 4].chunks(4).map(|p| p[0]);
        row.collect::<Vec<_>>()
    };
    let sharp = [255, 0].repeat(16);
    assert_eq!(stripes(&engine), sharp);

    let shot = "Left".to_owned();
    let name = shot.clone();
    engine
        .apply(Action::SaveShot { input: wide, name })
        .unwrap();
    engine
        .apply(Action::AddShotInput {
            input: wide,
            shot,
            name: "Close".into(),
        })
        .unwrap();
    engine
        .apply(Action::SetProgram { input: InputId(2) })
        .unwrap();
    engine
        .run_for(Duration::from_millis(20), |_, _| {})
        .unwrap();
    assert_eq!(stripes(&engine), sharp);
}

#[test]
fn a_title_follows_the_rows_of_a_file() {
    let Some(mut engine) = engine(show()) else {
        return;
    };
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("data");
    std::fs::create_dir_all(&folder).unwrap();
    let (red, green) = ([255, 0, 0, 255], [0, 255, 0, 255]);
    for (name, color) in [("red", red), ("green", green)] {
        image::RgbaImage::from_pixel(4, 4, image::Rgba(color))
            .save(folder.join(name).with_extension("png"))
            .unwrap();
    }
    let file = folder.join("teams.csv");
    std::fs::write(&file, "Logo\nred\ngreen\n").unwrap();
    let name = || "Teams".to_owned();
    let source = DataSource {
        name: name(),
        from: file.to_str().unwrap().into(),
        check_seconds: 1,
        ..DataSource::default()
    };
    engine.apply(Action::SetDataSource { source }).unwrap();
    let title = Title {
        items: vec![TitleItem::Image {
            path: folder.join("{teams.logo}.png"),
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            motion: Motion::default(),
        }],
        ..Title::default()
    };
    engine
        .apply(Action::AddInput {
            name: "Logo".into(),
            source: InputSource::Title { title },
        })
        .unwrap();
    let input = InputId(1);
    engine.apply(Action::SetProgram { input }).unwrap();
    let shows = |engine: &mut Engine, color: [u8; 4]| {
        let turned = (0..100).any(|_| {
            engine
                .run_for(Duration::from_millis(100), |_, _| {})
                .unwrap();
            engine.renderer().read_pixels(Output::Program).unwrap()[..4] == color
        });
        assert!(turned, "never became {color:?}: {:?}", engine.show().data());
    };
    shows(&mut engine, red);
    engine.apply(Action::NextDataRow { name: name() }).unwrap();
    shows(&mut engine, green);

    let events = engine.subscribe();
    std::fs::write(&file, "Logo\ngreen\nred\n").unwrap();
    shows(&mut engine, red);
    std::fs::remove_file(&file).unwrap();
    let failed = (0..100).any(|_| {
        engine
            .run_for(Duration::from_millis(100), |_, _| {})
            .unwrap();
        events
            .try_iter()
            .any(|event| matches!(event, Event::DataFailed { .. }))
    });
    assert!(failed);
    shows(&mut engine, red);

    let show = engine.show().to_show_file();
    drop(engine);
    std::fs::write(&file, "Logo\ngreen\n").unwrap();
    let mut engine = self::engine(Show::from_show_file(&show).unwrap()).unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    shows(&mut engine, green);
}
