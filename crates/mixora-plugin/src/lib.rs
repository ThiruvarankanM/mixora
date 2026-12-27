//! Reads and checks plugins. A plugin is a folder with a `plugin.json`; using one of its parts
//! becomes ordinary actions.

mod folder;
mod panel;
mod store;

use std::path::{Path, PathBuf};

use mixora_core::{Action, CustomEffect, CustomTransition, InputSource, Script};
use serde::{Deserialize, Serialize};

pub use panel::{Control, Panel};
pub use store::{install, remove, update};

pub const FILE: &str = "plugin.json";
/// Stands for the stream key in the address of a [`Service`].
pub const KEY: &str = "{key}";

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("this folder has no {FILE}")]
    NoPlugin,
    #[error("{FILE} is not right: {0}")]
    Invalid(String),
    #[error("it was made for a newer Mixora")]
    Newer,
    #[error("{0} is not a file in the plugin's own folder")]
    File(String),
    #[error("{part}: {error}")]
    Part { part: String, error: String },
    #[error("{0}")]
    Package(String),
    #[error("could not download it: {0}")]
    Download(String),
    #[error("there is no such plugin")]
    Unknown,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// A plugin that can be used: every part was checked and every path is complete.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plugin {
    #[serde(skip)]
    pub folder: PathBuf,
    #[serde(flatten)]
    pub about: About,
    pub inputs: Vec<NewInput>,
    pub transitions: Vec<CustomTransition>,
    pub effects: Vec<CustomEffect>,
    pub scripts: Vec<Script>,
    pub outputs: Vec<Service>,
    pub panels: Vec<Panel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// Tells plugins apart: small letters, digits and hyphens.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    /// Where the zip file with the newest version is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewInput {
    pub name: String,
    pub source: InputSource,
}

impl NewInput {
    pub fn action(self) -> Action {
        let Self { name, source } = self;
        Action::AddInput { name, source }
    }
}

/// A place to stream to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub name: String,
    /// Holds [`KEY`] where the person's own stream key goes.
    pub address: String,
}

impl Service {
    pub fn destination(&self, key: &str) -> String {
        self.address.replace(KEY, key.trim())
    }
}

/// Every plugin in `folder` by name, and what is wrong with the others.
pub fn read_all(folder: &Path) -> (Vec<Plugin>, Vec<(String, PluginError)>) {
    let (mut plugins, mut broken) = (Vec::<Plugin>::new(), Vec::new());
    let folders = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut folders: Vec<_> = folders.map(|entry| entry.path()).collect();
    folders.sort();
    for folder in folders {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') || !folder.is_dir() {
            continue;
        }
        match Plugin::read(&folder) {
            Ok(plugin) if plugins.iter().any(|p| p.about.id == plugin.about.id) => {
                let error = format!("another plugin has the id {} too", plugin.about.id);
                broken.push((name.into_owned(), PluginError::Invalid(error)));
            }
            Ok(plugin) => plugins.push(plugin),
            Err(error) => broken.push((name.into_owned(), error)),
        }
    }
    plugins.sort_by_key(|p| p.about.name.to_lowercase());
    (plugins, broken)
}
