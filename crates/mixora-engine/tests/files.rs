use std::path::{Path, PathBuf};
use std::time::Duration;

use mixora_core::{
    Action, Event, Graphic, InputId, InputSource, Motion, Playback, Playlist, Show, Title,
    TitleItem, VideoFormat,
};
use mixora_engine::Engine;
use mixora_render::RenderError;

/// A new empty folder.
fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).unwrap();
    folder
}

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn picture(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_pixel(4, 4, image::Rgb([255, 0, 0]))
        .save(path)
        .unwrap();
}

fn still(path: PathBuf) -> InputSource {
    InputSource::Image { path }
}

fn show(sources: Vec<InputSource>) -> Show {
    let mut show = Show::new(VideoFormat::default()).unwrap();
    for source in sources {
        let name = "Input".into();
        show.apply(Action::AddInput { name, source }).unwrap();
    }
    show
}

/// Runs the action until its answer comes.
fn answer(show: Show, action: Action, wanted: fn(&Event) -> bool) -> Option<(Event, Show)> {
    let mut engine = match Engine::new(show) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let events = engine.subscribe();
    engine.apply(action).unwrap();
    for _ in 0..200 {
        engine
            .run_for(Duration::from_millis(50), |_, _| {})
            .unwrap();
        if let Some(event) = events.try_iter().find(wanted) {
            return Some((event, engine.show().clone()));
        }
    }
    panic!("no answer");
}

fn searched(event: &Event) -> bool {
    matches!(event, Event::FilesSearched { .. })
}

fn bundled(event: &Event) -> bool {
    matches!(
        event,
        Event::BundleSaved { .. } | Event::BundleFailed { .. }
    )
}

#[test]
fn moved_files_are_found_by_name_and_folder() {
    let folder = folder("files-found");
    picture(&folder.join("new/away/logo.png"));
    picture(&folder.join("new/deep/home/logo.png"));
    let here = folder.join("here.png");
    picture(&here);
    // As saved on another computer.
    let away = PathBuf::from(r"D:\Media\Away\Logo.png");
    let home = PathBuf::from("/old/home/logo.png");
    let gone = PathBuf::from("/old/gone.png");
    let show = show(
        [&away, &home, &gone, &here]
            .map(|p| still(p.clone()))
            .into(),
    );

    let look = |folder| Action::FindFiles { folder };
    let Some((event, same)) = answer(show.clone(), look(None), searched) else {
        return;
    };
    let missing = vec![away, home, gone.clone()];
    assert_eq!(
        event,
        Event::FilesSearched {
            found: 0,
            missing,
            error: None
        }
    );
    assert_eq!(same.files(), show.files());

    let action = look(Some(folder.join("new")));
    let (event, show) = answer(show.clone(), action, searched).unwrap();
    let missing = vec![gone.clone()];
    assert_eq!(
        event,
        Event::FilesSearched {
            found: 2,
            missing,
            error: None
        }
    );
    let files = [
        folder.join("new/away/logo.png"),
        folder.join("new/deep/home/logo.png"),
        gone,
        here,
    ];
    assert_eq!(show.files(), files);

    let action = look(Some(folder.join("no-such-folder")));
    let (event, _) = answer(show, action, searched).unwrap();
    assert!(
        matches!(
            &event,
            Event::FilesSearched {
                found: 0,
                error: Some(_),
                ..
            }
        ),
        "{event:?}"
    );
}

fn put_media(from: &Path) {
    for name in [
        "a/logo.png",
        "b/Logo.png",
        "logos/Lions.png",
        "logos/Tigers.png",
    ] {
        picture(&from.join(name));
    }
    for name in ["run/shot_01.png", "run/shot_02.png", "run/other_01.png"] {
        picture(&from.join(name));
    }
    put(&from.join("logos/notes.txt"), "no picture");
    let page = r#"<link href="css/look.css?v=2"><script src='move.js'></script>
        <img src="../secret.png"><a href="https://example.com/x.png">"#;
    put(&from.join("page/name.html"), page);
    put(
        &from.join("page/css/look.css"),
        "a { src: url(../my%20font.woff) }",
    );
    put(&from.join("page/move.js"), "load(\"data.json\")");
    put(&from.join("page/data.json"), "{}");
    put(&from.join("page/my font.woff"), "font");
    put(&from.join("page/unused.txt"), "unused");
    put(&from.join("secret.png"), "secret");
}

#[test]
fn a_bundle_opens_from_another_place() {
    let folder = folder("bundle");
    let from = folder.join("from");
    put_media(&from);

    let title: Title = serde_json::from_value(serde_json::json!({ "items": [
        {"type": "image", "path": from.join("logos/{Team}.png"),
         "x": 0, "y": 0, "width": 1, "height": 1},
    ] }))
    .unwrap();
    let graphic = Graphic {
        page: from.join("page/name.html").to_string_lossy().into_owned(),
        ..Graphic::default()
    };
    let gone = from.join("gone.png");
    let show = show(vec![
        still(from.join("a/logo.png")),
        InputSource::Playlist {
            playlist: Playlist::new(vec![from.join("b/Logo.png"), from.join("a/logo.png")]),
            playback: Playback::default(),
        },
        InputSource::ImageSequence {
            path: from.join("run/shot_01.png"),
            fps: mixora_core::FrameRate::FPS_60,
            playback: Playback::default(),
        },
        InputSource::Title { title },
        InputSource::Graphic { graphic },
        still(gone.clone()),
    ]);
    let made = folder.join("made");
    let action = Action::SaveBundle {
        folder: made.clone(),
    };
    let Some((event, after)) = answer(show.clone(), action.clone(), bundled) else {
        return;
    };
    let missing = vec![gone.clone()];
    let saved = Event::BundleSaved {
        folder: made.clone(),
        missing,
    };
    assert_eq!(event, saved);
    assert_eq!(
        after.files(),
        show.files(),
        "the running show keeps its files"
    );

    let moved = folder.join("moved");
    std::fs::rename(&made, &moved).unwrap();
    std::fs::rename(&from, folder.join("away")).unwrap();
    let text = std::fs::read_to_string(moved.join("show.json")).unwrap();
    let mut opened = Show::from_show_file(&text).unwrap();
    opened.use_folder(&moved);
    let media = |name: &str| moved.join("media").join(name);
    let files = opened.files();
    assert_eq!(files.len(), 6, "{files:?}");
    assert_eq!(files.last(), Some(&gone));
    assert!(files[..3].iter().all(|file| file.is_file()), "{files:?}");
    assert_eq!(files[0], media("logo.png"));
    assert_eq!(files[1], media("Logo 2.png"));
    assert_eq!(files[2], media("shot_01/shot_01.png"));
    assert_eq!(files[3], media("logos/{Team}.png"));
    assert_eq!(files[4], media("name/name.html"));
    for (name, there) in [
        ("shot_01/shot_02.png", true),
        ("shot_01/other_01.png", false),
        ("logos/Tigers.png", true),
        ("logos/notes.txt", false),
        ("name/css/look.css", true),
        ("name/my font.woff", true),
        ("name/data.json", true),
        ("name/unused.txt", false),
        ("secret.png", false),
    ] {
        assert_eq!(media(name).exists(), there, "{name}");
    }

    let mut other = opened;
    other
        .apply(Action::RemoveInput { input: InputId(6) })
        .unwrap();
    let action = Action::SaveBundle {
        folder: moved.clone(),
    };
    let (event, _) = answer(other, action, bundled).unwrap();
    assert!(matches!(event, Event::BundleFailed { .. }), "{event:?}");
    let unchanged = std::fs::read_to_string(moved.join("show.json")).unwrap();
    assert_eq!(unchanged, text);
}

fn shared(event: &Event) -> bool {
    matches!(
        event,
        Event::TitleSaved { .. } | Event::TitleOpened { .. } | Event::TitleFileFailed { .. }
    )
}

fn with_pictures(paths: &[&Path]) -> Title {
    let mut title = Title::lower_third("Ada", "Engineer");
    for path in paths {
        title.items.push(TitleItem::Image {
            path: path.to_path_buf(),
            x: 0.1,
            y: 0.1,
            width: 0.2,
            height: 0.2,
            motion: Motion::default(),
        });
    }
    title
}

fn pictures(show: &Show) -> Vec<PathBuf> {
    let InputSource::Title { title } = &show.inputs().last().unwrap().source else {
        panic!("no title");
    };
    let paths = title.items.iter().filter_map(|item| match item {
        TitleItem::Image { path, .. } => Some(path.clone()),
        _ => None,
    });
    paths.collect()
}

#[test]
fn a_title_is_shared_with_its_pictures() {
    let folder = folder("title-shared");
    let (logo, other) = (folder.join("a/logo.png"), folder.join("b/logo.png"));
    picture(&logo);
    put(&other, "another picture");
    let (gone, team) = (folder.join("gone.png"), folder.join("logos/{Team}.png"));
    let title = with_pictures(&[&logo, &other, &logo, &gone, &team]);
    let show = show(vec![InputSource::Title { title }]);
    let path = folder.join("sent/name.mixora-title");
    std::fs::create_dir(folder.join("sent")).unwrap();
    let save = Action::SaveTitle {
        input: InputId(1),
        path: path.clone(),
    };
    let Some((event, _)) = answer(show.clone(), save, shared) else {
        return;
    };
    let missing = vec![gone, team];
    let input = InputId(1);
    let saved = Event::TitleSaved {
        input,
        path: path.clone(),
        missing,
    };
    assert_eq!(event, saved);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("title-shared"), "it tells where files were");

    let open = Action::OpenTitle { path: path.clone() };
    let empty = Show::new(VideoFormat::default()).unwrap();
    let (event, opened) = answer(empty.clone(), open.clone(), shared).unwrap();
    let path = path.clone();
    assert_eq!(event, Event::TitleOpened { input, path });
    let beside = folder.join("sent/name pictures");
    let (first, second) = (beside.join("logo.png"), beside.join("2 logo.png"));
    let expected = [
        first.clone(),
        second,
        first.clone(),
        "gone.png".into(),
        "{Team}.png".into(),
    ];
    assert_eq!(pictures(&opened), expected);
    assert_eq!(std::fs::read(&first).unwrap(), std::fs::read(logo).unwrap());

    // A picture someone changed since is not written over.
    std::fs::write(&first, "changed").unwrap();
    let (_, opened) = answer(empty, open, shared).unwrap();
    let again = folder.join("sent/name pictures 2/logo.png");
    assert_eq!(pictures(&opened)[0], again);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "changed");
}

#[test]
fn a_harmful_or_broken_title_file_is_refused() {
    let folder = folder("title-refused");
    let path = folder.join("name.mixora-title");
    let file = |version: u32, picture: &str| {
        serde_json::json!({
            "format": "mixora-title", "version": version, "name": "Name",
            "title": with_pictures(&[Path::new("/etc/secret.png")]),
            "pictures": { picture: "AAAA" },
        })
        .to_string()
    };
    let cases = [
        ("{}".to_owned(), "not a Mixora title"),
        (file(2, "a.png"), "newer Mixora"),
        (file(1, "../a.png"), "not a picture"),
        (file(1, r"..\a.png"), "not a picture"),
        (file(1, "/a.png"), "not a picture"),
        (file(1, "C:a.png"), "not a picture"),
        (file(1, "run.exe"), "not a picture"),
    ];
    let empty = Show::new(VideoFormat::default()).unwrap();
    let open = Action::OpenTitle { path: path.clone() };
    for (text, reason) in cases {
        std::fs::write(&path, &text).unwrap();
        let Some((event, show)) = answer(empty.clone(), open.clone(), shared) else {
            return;
        };
        let Event::TitleFileFailed { error, .. } = event else {
            panic!("{text} was opened");
        };
        assert!(error.contains(reason), "{error}");
        assert_eq!(show.inputs(), []);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }
    // A path to elsewhere on this computer is not followed.
    std::fs::write(&path, file(1, "a.png")).unwrap();
    let (_, show) = answer(empty, open, shared).unwrap();
    assert_eq!(pictures(&show), [PathBuf::from("secret.png")]);
}
