use std::path::{Path, PathBuf};

use mixora_core::{Action, InputId, InputSource};
use mixora_plugin::{Control, FILE, Plugin, PluginError, read_all};
use serde_json::{Value, json};

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn full() -> Value {
    json!({
        "mixora_plugin": 1,
        "id": "church-pack",
        "name": "Church pack",
        "version": "1.0",
        "inputs": [
            {"name": "Logo", "source": {"type": "image", "path": "media/logo.png"}},
            {"name": "Clock", "source": {"type": "graphic", "graphic": {"page": "clock.html"}}},
        ],
        "transitions": [{"name": "Circle", "file": "circle.wgsl"}],
        "effects": [{"name": "Negative", "file": "negative.wgsl"}],
        "scripts": [{"name": "Count", "file": "count.lua"}],
        "outputs": [{"name": "My church", "address": "rtmps://live.example.org/app/{key}"}],
        "panels": [{"name": "Looks", "controls": [
            {"type": "button", "label": "Cut", "actions": [{"action": "cut"}]},
            {"type": "switch", "label": "Logo",
                "on": [{"action": "set_overlay", "channel": 1, "input": "{input}"}],
                "off": [{"action": "set_overlay", "channel": 1, "input": null}]},
            {"type": "slider", "label": "Strength", "min": 0, "max": 1, "actions": [
                {"action": "set_effect_amount", "input": "{input}", "amount": "{value}"}]},
        ]}],
    })
}

fn write(folder: &Path, manifest: &Value) {
    std::fs::create_dir_all(folder.join("media")).unwrap();
    for file in [
        "media/logo.png",
        "clock.html",
        "circle.wgsl",
        "negative.wgsl",
        "count.lua",
    ] {
        std::fs::write(folder.join(file), file).unwrap();
    }
    std::fs::write(folder.join(FILE), manifest.to_string()).unwrap();
}

#[test]
fn every_kind_of_part_is_read() {
    let folder = folder("full");
    write(&folder, &full());
    let plugin = Plugin::read(&folder).unwrap();
    assert_eq!(plugin.about.id, "church-pack");
    let logo = InputSource::Image {
        path: folder.join("media/logo.png"),
    };
    assert_eq!(plugin.inputs[0].source, logo);
    let InputSource::Graphic { graphic } = &plugin.inputs[1].source else {
        panic!("not a graphic");
    };
    assert_eq!(Path::new(&graphic.page), folder.join("clock.html"));
    assert_eq!(plugin.transitions[0].code, "circle.wgsl");
    assert_eq!(plugin.effects[0].code, "negative.wgsl");
    assert_eq!(plugin.scripts[0].code, "count.lua");
    let address = plugin.outputs[0].destination(" secret ");
    assert_eq!(address, "rtmps://live.example.org/app/secret");
}

#[test]
fn a_panel_makes_actions() {
    let folder = folder("panel");
    write(&folder, &full());
    let panel = &Plugin::read(&folder).unwrap().panels[0];
    assert!(panel.needs_input());
    let [button, switch, slider] = &panel.controls[..] else {
        panic!("{panel:?}");
    };
    let input = Some(InputId(7));
    assert_eq!(button.press(None).unwrap(), [Action::Cut]);
    let overlay = |input| Action::SetOverlay { channel: 1, input };
    assert_eq!(switch.turn(true, input).unwrap(), [overlay(input)]);
    assert_eq!(switch.turn(false, input).unwrap(), [overlay(None)]);
    let amount = |amount| Action::SetEffectAmount {
        input: InputId(7),
        amount,
    };
    assert_eq!(slider.slide(0.5, input).unwrap(), [amount(0.5)]);
    assert_eq!(slider.slide(9.0, input).unwrap(), [amount(1.0)]);
    assert!(slider.slide(0.5, None).is_err());
}

#[test]
fn a_whole_slider_sends_whole_numbers() {
    let actions = vec![json!({"action": "set_replay", "seconds": "{value}"})];
    let slider = |whole| Control::Slider {
        label: "Seconds".into(),
        min: 0.0,
        max: 5.0,
        whole,
        actions: actions.clone(),
    };
    let sent = slider(true).slide(2.6, None).unwrap();
    assert_eq!(sent, [Action::SetReplay { seconds: 3 }]);
    assert!(slider(false).slide(2.6, None).is_err());
}

#[test]
fn a_plugin_stays_in_its_own_folder() {
    let folder = folder("outside");
    std::fs::write(folder.join("secret.txt"), "secret").unwrap();
    let plugin = folder.join("plugin");
    write(&plugin, &full());
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder.join("secret.txt"), plugin.join("link.lua")).unwrap();
    let whole = folder.join("secret.txt").to_string_lossy().into_owned();
    for path in [
        "../secret.txt",
        "media/../../secret.txt",
        "..\\secret.txt",
        "C:\\secret.txt",
        "link.lua",
        "missing.lua",
        &whole,
    ] {
        let mut manifest = full();
        manifest["inputs"][0]["source"]["path"] = path.into();
        write(&plugin, &manifest);
        let error = Plugin::read(&plugin);
        assert!(
            matches!(error, Err(PluginError::File(_))),
            "{path}: {error:?}"
        );
        let mut manifest = full();
        manifest["effects"][0]["file"] = path.into();
        write(&plugin, &manifest);
        let error = Plugin::read(&plugin);
        assert!(
            matches!(error, Err(PluginError::File(_))),
            "{path}: {error:?}"
        );
    }
    for source in [
        json!({"type": "browser", "url": "file:///etc/hosts"}),
        json!({"type": "graphic", "graphic": {"page": "FILE:///etc/hosts"}}),
        json!({"type": "stream", "url": " File:///etc/hosts"}),
    ] {
        let mut manifest = full();
        manifest["inputs"][0]["source"] = source.clone();
        write(&plugin, &manifest);
        assert!(Plugin::read(&plugin).is_err(), "{source}");
    }
}

#[test]
fn mistakes_are_named() {
    let folder = folder("mistakes");
    let control = "/panels/0/controls";
    for (at, wrong, expected) in [
        ("/id", json!("Church Pack"), "its id needs"),
        ("/version", json!(" "), "a name and a version"),
        ("/mixora_plugin", json!(2), "newer Mixora"),
        ("/effects/0/name", json!(" "), "effect"),
        ("/scripts/0/file", json!("clock.html"), "Count: a script is"),
        ("/outputs/0/address", json!("rtmp://a/b"), "My church: "),
        ("/outputs/0/address", json!("file:///{key}"), "My church: "),
        (
            "/panels/0/controls/0/actions/0/action",
            json!("explode"),
            "Looks: Cut: ",
        ),
        ("/panels/0/controls/2/max", json!(0), "Looks: Strength: min"),
        (
            "/panels/0/controls/0/actions/0",
            json!({"action": "start_streaming", "destinations": ["rtmp://a/key"]}),
            "Looks: Cut: ",
        ),
        (
            "/panels/0/controls/0/actions/0",
            json!({"action": "add_input", "name": "a",
                "source": {"type": "image", "path": "media/logo.png"}}),
            "cannot name files",
        ),
        (
            control,
            json!([{"type": "button", "label": " ", "actions": []}]),
            "no label",
        ),
    ] {
        let mut manifest = full();
        *manifest.pointer_mut(at).unwrap() = wrong;
        write(&folder, &manifest);
        let error = Plugin::read(&folder).unwrap_err().to_string();
        assert!(error.contains(expected), "{at}: {error}");
    }
}

#[test]
fn broken_plugins_do_not_hide_the_others() {
    let folder = folder("all");
    write(&folder.join("b"), &full());
    write(&folder.join("same"), &full());
    write(&folder.join(".hidden"), &full());
    let mut other = full();
    other["id"] = "another".into();
    other["name"] = "another".into();
    write(&folder.join("c"), &other);
    std::fs::create_dir(folder.join("empty")).unwrap();
    let (plugins, broken) = read_all(&folder);
    let names: Vec<_> = plugins.iter().map(|p| p.about.name.as_str()).collect();
    assert_eq!(names, ["another", "Church pack"]);
    let broken: Vec<_> = broken.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(broken, ["empty", "same"]);
    let (plugins, broken) = read_all(&folder.join("nowhere"));
    assert!(plugins.is_empty() && broken.is_empty());
}

#[test]
fn the_examples_are_right() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins");
    let (plugins, broken) = read_all(&folder);
    assert!(broken.is_empty(), "{broken:?}");
    assert_eq!(plugins[0].about.name, "Starter pack");
}
