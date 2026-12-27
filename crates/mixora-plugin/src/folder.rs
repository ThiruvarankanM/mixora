use std::path::{Component, Path, PathBuf};

use mixora_core::{
    Action, CustomEffect, CustomTransition, InputId, InputSource, Rgba, Script, ScriptLanguage,
    Show, VideoFormat, is_fixed,
};
use serde::Deserialize;

use crate::{About, FILE, KEY, NewInput, Panel, Plugin, PluginError, Service, store::is_safe};

const VERSION: u32 = 1;
const MAX_SIZE: u64 = 1024 * 1024;
const MAX_PARTS: usize = 100;

/// What every version of the file starts with.
#[derive(Deserialize)]
struct Header {
    mixora_plugin: u32,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(flatten)]
    about: About,
    #[serde(default)]
    inputs: Vec<NewInput>,
    #[serde(default)]
    transitions: Vec<Code>,
    #[serde(default)]
    effects: Vec<Code>,
    #[serde(default)]
    scripts: Vec<Code>,
    #[serde(default)]
    outputs: Vec<Service>,
    #[serde(default)]
    panels: Vec<Panel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    name: String,
    file: String,
}

fn part(name: &str, error: &dyn std::fmt::Display) -> PluginError {
    PluginError::Part {
        part: name.to_owned(),
        error: error.to_string(),
    }
}

/// The whole path of a file the plugin names, which has to be inside its folder.
fn inside(folder: &Path, name: &str) -> Result<PathBuf, PluginError> {
    let error = || PluginError::File(name.to_owned());
    let path = Path::new(name);
    let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
    if is_fixed(path) || !plain || name.contains('\\') {
        return Err(error());
    }
    let whole = folder.join(path);
    // Follows links, which could lead out of the folder.
    let real = whole.canonicalize().map_err(|_| error())?;
    let root = folder.canonicalize().map_err(|_| error())?;
    if real.starts_with(root) {
        Ok(whole)
    } else {
        Err(error())
    }
}

fn read_text(folder: &Path, name: &str) -> Result<String, PluginError> {
    let path = inside(folder, name)?;
    let size = path.metadata().map_or(0, |m| m.len());
    if size > MAX_SIZE {
        return Err(part(name, &"the file is too large"));
    }
    std::fs::read_to_string(path).map_err(|e| part(name, &e))
}

fn is_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

fn input(folder: &Path, new: NewInput) -> Result<NewInput, PluginError> {
    let name = new.name.clone();
    let allowed = match &new.source {
        InputSource::Browser { url, .. } => is_web(url),
        InputSource::Graphic { graphic } => is_web(&graphic.page) || !graphic.page.contains("://"),
        InputSource::Stream { url, .. } => !url.trim().to_lowercase().starts_with("file:"),
        _ => true,
    };
    if !allowed {
        return Err(part(&name, &"its address is not on the web"));
    }
    let mut action = new.action();
    let mut result = Ok(());
    action.each_file(&mut |path| {
        let text = path.to_string_lossy().into_owned();
        // A field such as {teams.Logo} gets its file from a table in the show.
        if text.is_empty() || text.starts_with('{') {
            return;
        }
        match inside(folder, &text) {
            Ok(whole) => *path = whole,
            Err(e) => result = Err(e),
        }
    });
    result?;
    let Action::AddInput { name, source } = action else {
        unreachable!("made above");
    };
    Ok(NewInput { name, source })
}

fn language(file: &str) -> Option<ScriptLanguage> {
    match Path::new(file).extension()?.to_str()? {
        "lua" => Some(ScriptLanguage::Lua),
        "js" => Some(ScriptLanguage::JavaScript),
        "ts" => Some(ScriptLanguage::TypeScript),
        _ => None,
    }
}

fn check_service(service: &Service) -> Result<(), PluginError> {
    let Service { name, address } = service;
    let protocols = ["rtmp://", "rtmps://", "srt://", "https://", "http://"];
    if name.trim().is_empty() {
        Err(part(address, &"it has no name"))
    } else if !protocols.iter().any(|p| address.starts_with(p)) {
        Err(part(name, &"it is not an address to stream to"))
    } else if address.matches(KEY).count() != 1 {
        Err(part(name, &format!("its address needs {KEY} once")))
    } else {
        Ok(())
    }
}

impl About {
    fn check(&self) -> Result<(), PluginError> {
        let id = self.id.bytes();
        let letters = id
            .clone()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        if !letters || !(1..=64).contains(&id.len()) || self.id.starts_with('-') {
            let error = "its id needs small letters, digits and hyphens";
            return Err(PluginError::Invalid(error.into()));
        }
        if self.name.trim().is_empty() || self.version.trim().is_empty() {
            let error = "it needs a name and a version";
            return Err(PluginError::Invalid(error.into()));
        }
        if self.update.as_ref().is_some_and(|a| !is_safe(a)) {
            let error = "the address of its updates has to start with https://";
            return Err(PluginError::Invalid(error.into()));
        }
        Ok(())
    }
}

impl Plugin {
    /// Reads the plugin in `folder` and checks every part of it.
    pub fn read(folder: &Path) -> Result<Self, PluginError> {
        let invalid = |e: serde_json::Error| PluginError::Invalid(e.to_string());
        let folder = std::path::absolute(folder).map_err(|_| PluginError::NoPlugin)?;
        if !folder.join(FILE).is_file() {
            return Err(PluginError::NoPlugin);
        }
        let text = read_text(&folder, FILE)?;
        let header: Header = serde_json::from_str(&text).map_err(invalid)?;
        if header.mixora_plugin > VERSION {
            return Err(PluginError::Newer);
        }
        let manifest: Manifest = serde_json::from_str(&text).map_err(invalid)?;
        manifest.about.check()?;
        manifest.open(folder)
    }

    /// The show checks the parts the same way as when they are used.
    fn check(&self) -> Result<(), PluginError> {
        let mut show = Show::new(VideoFormat::default()).map_err(|e| part(FILE, &e))?;
        let source = InputSource::Color { color: Rgba::BLACK };
        let name = String::from("Effects");
        let mut actions = vec![(name.clone(), Action::AddInput { name, source })];
        for input in &self.inputs {
            actions.push((input.name.clone(), input.clone().action()));
        }
        for transition in &self.transitions {
            let name = transition.name.clone();
            let transition = Some(transition.clone());
            actions.push((
                name,
                Action::SetCustomTransition {
                    slot: 1,
                    transition,
                },
            ));
        }
        for effect in &self.effects {
            let (input, name) = (InputId(1), effect.name.clone());
            let effect = Some(effect.clone());
            actions.push((name, Action::SetEffect { input, effect }));
        }
        for script in &self.scripts {
            let script = script.clone();
            actions.push((script.name.clone(), Action::SetScript { script }));
        }
        for (name, action) in actions {
            show.apply(action).map_err(|e| part(&name, &e))?;
        }
        self.outputs.iter().try_for_each(check_service)?;
        let mut panels = self.panels.iter();
        panels.try_for_each(|p| p.check().map_err(|e| part(&p.name, &e)))
    }
}

impl Manifest {
    fn open(self, folder: PathBuf) -> Result<Plugin, PluginError> {
        let counts = [
            self.inputs.len(),
            self.transitions.len(),
            self.effects.len(),
            self.scripts.len(),
            self.outputs.len(),
            self.panels.len(),
        ];
        if counts.iter().any(|count| *count > MAX_PARTS) {
            return Err(PluginError::Invalid("it has too many parts".into()));
        }
        let code = |c: Code| Ok((read_text(&folder, &c.file)?, c.name));
        let transitions = self.transitions.into_iter().map(code);
        let transitions =
            transitions.map(|c| c.map(|(code, name)| CustomTransition { name, code }));
        let transitions = transitions.collect::<Result<_, PluginError>>()?;
        let effects = self.effects.into_iter().map(code).map(|c| {
            c.map(|(code, name)| CustomEffect {
                name,
                code,
                amount: 1.0,
            })
        });
        let effects = effects.collect::<Result<_, PluginError>>()?;
        let scripts = self.scripts.into_iter().map(|c| {
            let language = language(&c.file)
                .ok_or_else(|| part(&c.name, &"a script is a .lua, .js or .ts file"))?;
            let (code, name) = code(c)?;
            Ok(Script {
                name,
                language,
                code,
            })
        });
        let scripts = scripts.collect::<Result<_, PluginError>>()?;
        let inputs = self.inputs.into_iter().map(|i| input(&folder, i));
        let plugin = Plugin {
            inputs: inputs.collect::<Result<_, _>>()?,
            transitions,
            effects,
            scripts,
            outputs: self.outputs,
            panels: self.panels,
            about: self.about,
            folder,
        };
        plugin.check()?;
        Ok(plugin)
    }
}
