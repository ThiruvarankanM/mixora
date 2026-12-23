use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, ThemePreference};
use egui_tiles::{Container, Linear, LinearDir, SimplificationOptions, Tile, TileId, Tiles, Tree};
use serde::{Deserialize, Serialize};

use crate::app::form_menu;
use crate::file;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    Preview,
    Program,
    Transitions,
    Inputs,
    AudioBuses,
}

impl Panel {
    const ALL: [Self; 5] = [
        Self::Preview,
        Self::Program,
        Self::Transitions,
        Self::Inputs,
        Self::AudioBuses,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Program => "Program",
            Self::Transitions => "Transitions",
            Self::Inputs => "Inputs",
            Self::AudioBuses => "Audio buses",
        }
    }
}

const THEMES: [(ThemePreference, &str); 3] = [
    (ThemePreference::System, "Same as the computer"),
    (ThemePreference::Dark, "Dark"),
    (ThemePreference::Light, "Light"),
];

/// How one operator likes the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Layout {
    theme: ThemePreference,
    panels: Tree<Panel>,
}

impl Default for Layout {
    fn default() -> Self {
        let mut tiles = Tiles::default();
        let monitors = [Panel::Preview, Panel::Program].map(|panel| tiles.insert_pane(panel));
        let monitors = tiles.insert_horizontal_tile(monitors.to_vec());
        let rows = [
            (monitors, 0.52),
            (tiles.insert_pane(Panel::Transitions), 0.06),
            (tiles.insert_pane(Panel::Inputs), 0.42),
        ];
        let mut root = Linear::new(LinearDir::Vertical, rows.map(|(id, _)| id).to_vec());
        for (id, share) in rows {
            root.shares.set_share(id, share);
        }
        let root = tiles.insert_new(Tile::Container(Container::Linear(root)));
        let mut layout = Self {
            theme: ThemePreference::System,
            panels: Tree::new(egui::Id::unique("panels"), root, tiles),
        };
        layout.add_missing();
        layout
    }
}

impl Layout {
    /// Adds every panel that is not there, hidden.
    fn add_missing(&mut self) {
        for panel in Panel::ALL {
            if self.panels.tiles.find_pane(&panel).is_some() {
                continue;
            }
            let id = self.panels.tiles.insert_pane(panel);
            match self.panels.root {
                Some(root) => self
                    .panels
                    .move_tile_to_container(id, root, usize::MAX, false),
                None => self.panels.root = Some(id),
            }
            self.panels.set_visible(id, false);
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    /// The layout used last; none is the built-in one.
    current: Option<String>,
    layouts: BTreeMap<String, Layout>,
}

/// The arrangement on screen and the saved ones.
#[derive(Debug, Default)]
pub struct Layouts {
    now: Layout,
    arranging: bool,
    saved: Saved,
    // Without one, nothing is kept.
    path: Option<PathBuf>,
    name: String,
}

impl Layouts {
    /// Reads the saved layouts. An unreadable file is left alone.
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let mut layouts = Self::default();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                layouts.saved = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        layouts.path = Some(path);
        if let Some(name) = layouts.saved.current.clone() {
            layouts.show(&name);
        }
        Ok(layouts)
    }

    /// Switches to a saved layout and says whether there is one.
    pub fn show(&mut self, name: &str) -> bool {
        let Some(layout) = self.saved.layouts.get(name) else {
            return false;
        };
        self.now = layout.clone();
        self.now.add_missing();
        self.saved.current = Some(name.to_owned());
        name.clone_into(&mut self.name);
        true
    }

    pub fn arranging(&self) -> bool {
        self.arranging
    }

    pub fn theme(&self) -> ThemePreference {
        self.now.theme
    }

    /// Lends out the panels to draw them; give them back with `put_panels`.
    pub fn take_panels(&mut self) -> Tree<Panel> {
        std::mem::replace(
            &mut self.now.panels,
            Tree::empty(egui::Id::unique("panels")),
        )
    }

    pub fn put_panels(&mut self, panels: Tree<Panel>) {
        self.now.panels = panels;
    }

    /// The Layout menu. An error means the layouts could not be saved.
    pub fn menu(&mut self, ui: &mut egui::Ui) -> Result<(), String> {
        let (_, menu) = form_menu("Layout").ui(ui, |ui| self.controls(ui));
        menu.map_or(Ok(()), |menu| menu.inner)
    }

    fn controls(&mut self, ui: &mut egui::Ui) -> Result<(), String> {
        ui.checkbox(&mut self.arranging, "Move panels")
            .on_hover_text("Drag a panel by its title to move it, or onto another to stack them");
        ui.menu_button("Panels", |ui| {
            for panel in Panel::ALL {
                if let Some(id) = self.now.panels.tiles.find_pane(&panel) {
                    let mut visible = self.now.panels.is_visible(id);
                    if ui.checkbox(&mut visible, panel.name()).changed() {
                        self.now.panels.set_visible(id, visible);
                    }
                }
            }
        });
        ui.menu_button("Theme", |ui| {
            for (theme, name) in THEMES {
                ui.radio_value(&mut self.now.theme, theme, name);
            }
        });
        ui.separator();
        let current = self.saved.current.clone();
        if ui.radio(current.is_none(), "Built-in").clicked() {
            self.now = Layout::default();
            self.saved.current = None;
            self.name.clear();
            self.write()?;
        }
        let names: Vec<String> = self.saved.layouts.keys().cloned().collect();
        for name in names {
            let mut result = Ok(());
            ui.horizontal(|ui| {
                if ui.radio(current.as_ref() == Some(&name), &name).clicked() {
                    self.show(&name);
                    result = self.write();
                }
                if ui.small_button("Delete").clicked() {
                    result = self.delete(&name);
                }
            });
            result?;
        }
        ui.separator();
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.name).hint_text("Your name");
            ui.add(field.desired_width(120.0));
            let name = self.name.trim().to_owned();
            let save = ui.add_enabled(!name.is_empty(), egui::Button::new("Save layout"));
            if save.clicked() {
                return self.save(&name);
            }
            Ok(())
        })
        .inner
    }

    fn save(&mut self, name: &str) -> Result<(), String> {
        self.saved.layouts.insert(name.to_owned(), self.now.clone());
        self.saved.current = Some(name.to_owned());
        self.write()
    }

    fn delete(&mut self, name: &str) -> Result<(), String> {
        self.saved.layouts.remove(name);
        if self.saved.current.as_deref() == Some(name) {
            self.saved.current = None;
        }
        self.write()
    }

    fn write(&self) -> Result<(), String> {
        let path = self
            .path
            .as_ref()
            .ok_or("there is no folder for settings")?;
        let text = serde_json::to_string_pretty(&self.saved).map_err(|e| e.to_string())?;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| file::replace(path, text.as_bytes()))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// Where this computer keeps the settings of the person using it.
pub fn settings_file() -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let folder = if cfg!(windows) {
        PathBuf::from(folder("APPDATA")?)
    } else if cfg!(target_os = "macos") {
        Path::new(&folder("HOME")?).join("Library/Application Support")
    } else if let Some(folder) = folder("XDG_CONFIG_HOME") {
        folder.into()
    } else {
        Path::new(&folder("HOME")?).join(".config")
    };
    Some(folder.join("Mixora").join("layouts.json"))
}

/// Draws each panel with `draw`.
pub struct Panels<F> {
    pub draw: F,
    pub arranging: bool,
}

impl<F: FnMut(&mut egui::Ui, Panel)> egui_tiles::Behavior<Panel> for Panels<F> {
    fn pane_ui(
        &mut self,
        ui: &mut egui::Ui,
        _tile: TileId,
        panel: &mut Panel,
    ) -> egui_tiles::UiResponse {
        egui::Frame::new()
            .inner_margin(6.0)
            .show(ui, |ui| (self.draw)(ui, *panel));
        egui_tiles::UiResponse::None
    }

    fn tab_title_for_pane(&mut self, panel: &Panel) -> egui::WidgetText {
        panel.name().into()
    }

    // Titles take room and are easy to drag by accident during a show.
    fn is_tab_bar_visible(&self, _tile: TileId, tabs: &egui_tiles::Tabs) -> bool {
        self.arranging || tabs.children.len() > 1
    }

    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..SimplificationOptions::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(ctx: &egui::Context, layouts: &mut Layouts) -> Vec<Panel> {
        let mut drawn = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            drawn.clear();
            let mut panels = layouts.take_panels();
            let mut behavior = Panels {
                draw: |ui: &mut egui::Ui, panel| {
                    assert!(ui.available_height() > 0.0, "{panel:?} has room");
                    drawn.push(panel);
                },
                arranging: layouts.arranging(),
            };
            panels.ui(&mut behavior, ui);
            layouts.put_panels(panels);
        });
        output.textures_delta.clear();
        drawn
    }

    fn visible(layouts: &mut Layouts, panel: Panel, visible: bool) {
        let id = layouts.now.panels.tiles.find_pane(&panel).unwrap();
        layouts.now.panels.set_visible(id, visible);
    }

    #[test]
    fn each_operator_gets_their_own_layout_back() {
        let folder = std::env::temp_dir().join(format!("mixora-layouts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("Mixora").join("layouts.json");
        let ctx = egui::Context::default();

        let mut layouts = Layouts::load(path.clone()).unwrap();
        let first = [
            Panel::Preview,
            Panel::Program,
            Panel::Transitions,
            Panel::Inputs,
        ];
        assert_eq!(draw(&ctx, &mut layouts), first);
        visible(&mut layouts, Panel::AudioBuses, true);
        visible(&mut layouts, Panel::Preview, false);
        layouts.now.theme = ThemePreference::Light;
        layouts.save("Sound").unwrap();
        visible(&mut layouts, Panel::Inputs, false);
        layouts.now.theme = ThemePreference::Dark;
        layouts.save("Director").unwrap();

        let mut layouts = Layouts::load(path.clone()).unwrap();
        assert_eq!(layouts.theme(), ThemePreference::Dark, "the last one used");
        assert!(!draw(&ctx, &mut layouts).contains(&Panel::Inputs));
        assert!(layouts.show("Sound"));
        assert_eq!(layouts.theme(), ThemePreference::Light);
        let sound = draw(&ctx, &mut layouts);
        assert!(sound.contains(&Panel::AudioBuses) && !sound.contains(&Panel::Preview));
        assert!(!layouts.show("Nobody"));
        layouts.delete("Sound").unwrap();
        assert!(!Layouts::load(path).unwrap().show("Sound"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_layout_from_an_older_version_gets_the_new_panels_hidden() {
        let mut layouts = Layouts::default();
        let tiles = &mut layouts.now.panels.tiles;
        let buses = tiles.find_pane(&Panel::AudioBuses).unwrap();
        layouts.now.panels.remove_recursively(buses);
        layouts.now.add_missing();
        let ctx = egui::Context::default();
        assert_eq!(draw(&ctx, &mut layouts).len(), 4);
        visible(&mut layouts, Panel::AudioBuses, true);
        assert_eq!(draw(&ctx, &mut layouts).len(), 5);
    }

    #[test]
    fn a_damaged_file_is_reported_and_kept() {
        let path = std::env::temp_dir().join(format!("mixora-damaged-{}", std::process::id()));
        std::fs::write(&path, "{").unwrap();
        assert!(Layouts::load(path.clone()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        std::fs::remove_file(path).unwrap();
        assert!(Layouts::default().save("Me").is_err());
    }
}
