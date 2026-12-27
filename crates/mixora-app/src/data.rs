use eframe::egui;
use mixora_core::{
    Action, Align, Data, DataKind, DataSource, Motion, Rgba, Show, Title, TitleItem,
};

const FILES: &[&str] = &[
    "csv", "tsv", "xlsx", "xls", "xlsb", "ods", "json", "xml", "rss", "txt",
];

const KINDS: [(DataKind, &str); 7] = [
    (DataKind::Auto, "Find out"),
    (DataKind::Csv, "CSV"),
    (DataKind::Excel, "Spreadsheet file"),
    (DataKind::Json, "JSON"),
    (DataKind::Xml, "XML or news feed"),
    (DataKind::Text, "Text lines"),
    (DataKind::Chat, "Live chat"),
];

// Titles can still use the others.
const SHOWN_COLUMNS: usize = 20;

/// The Data window: tables that titles read.
#[derive(Debug, Default)]
pub struct Panel {
    open: bool,
    /// The source being looked at, or `None` for a new one.
    chosen: Option<String>,
    draft: DataSource,
}

fn steps(ui: &mut egui::Ui, data: &Data) -> Option<Action> {
    let name = || data.source.name.clone();
    let previous = ui.button("Previous").clicked();
    let next = ui.button("Next").clicked();
    ui.label(format!("{} of {}", data.row(), data.table.rows.len()));
    if previous {
        Some(Action::PreviousDataRow { name: name() })
    } else {
        next.then(|| Action::NextDataRow { name: name() })
    }
}

fn part(ui: &mut egui::Ui, draft: &mut DataSource) {
    let chat = draft.is_chat();
    let (label, hint, help) = if chat {
        (
            "API key",
            "Only for YouTube",
            "The show file keeps this key. Twitch needs none",
        )
    } else {
        (
            "Sheet or path",
            "The first one",
            "A sheet's name, or where the rows are, such as league.teams",
        )
    };
    ui.label(label);
    let part = egui::TextEdit::singleline(&mut draft.part)
        .hint_text(hint)
        .password(chat);
    ui.add(part.min_size(egui::vec2(200.0, 0.0)))
        .on_hover_text(help);
}

impl Panel {
    pub fn menu(&mut self, ui: &mut egui::Ui, show: &Show) -> Option<Action> {
        let menu = crate::app::form_menu(ui, "Data", |ui| {
            let mut action = None;
            for data in show.data() {
                ui.push_id(&data.source.name, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(&data.source.name);
                        action = steps(ui, data).or(action.take());
                    });
                });
            }
            if ui.button("Set up…").clicked() {
                self.open = true;
                ui.close();
            }
            action
        });
        menu.1.and_then(|menu| menu.inner)
    }

    pub fn window(&mut self, ctx: &egui::Context, show: &Show) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut open = self.open;
        egui::Window::new("Data for titles")
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for data in show.data() {
                        let name = &data.source.name;
                        let chosen = self.chosen.as_ref() == Some(name);
                        if ui.selectable_label(chosen, name).clicked() {
                            self.chosen = Some(name.clone());
                            self.draft = data.source.clone();
                        }
                    }
                    if ui
                        .selectable_label(self.chosen.is_none(), "+ New")
                        .clicked()
                    {
                        self.chosen = None;
                        self.draft = DataSource::default();
                    }
                });
                ui.separator();
                let mut sources = show.data().iter();
                let data = sources.find(|data| Some(&data.source.name) == self.chosen.as_ref());
                self.form(ui, data, &mut actions);
                if let Some(data) = data {
                    ui.separator();
                    rows(ui, data, &mut actions);
                }
            });
        self.open = open;
        actions
    }

    fn form(&mut self, ui: &mut egui::Ui, data: Option<&Data>, actions: &mut Vec<Action>) {
        let draft = &mut self.draft;
        egui::Grid::new("source").num_columns(2).show(ui, |ui| {
            ui.label("Name");
            // Titles find the source by its name.
            let name = egui::TextEdit::singleline(&mut draft.name).hint_text("Scores");
            ui.add_enabled(data.is_none(), name.min_size(egui::vec2(200.0, 0.0)));
            ui.end_row();
            ui.label("From");
            ui.horizontal(|ui| {
                let from = egui::TextEdit::singleline(&mut draft.from);
                let from = from.hint_text("File, web address or live chat");
                ui.add(from.min_size(egui::vec2(320.0, 0.0)));
                if ui.button("Choose file…").clicked()
                    && let Some((name, path)) = crate::app::pick("Tables", FILES)
                {
                    draft.from = path.to_string_lossy().into_owned();
                    if draft.name.is_empty() {
                        draft.name = name.replace(['{', '}', '.', ':'], " ");
                    }
                }
            });
            ui.end_row();
            ui.label("Contents");
            ui.horizontal(|ui| {
                let kind = KINDS.iter().find(|(kind, _)| *kind == draft.kind);
                egui::ComboBox::from_id_salt("kind")
                    .selected_text(kind.map_or("", |(_, name)| name))
                    .show_ui(ui, |ui| {
                        for (kind, name) in KINDS {
                            ui.selectable_value(&mut draft.kind, kind, name);
                        }
                    });
                ui.checkbox(&mut draft.header, "First row names the columns");
            });
            ui.end_row();
            part(ui, draft);
            ui.end_row();
            ui.label("Look again");
            ui.add(
                egui::DragValue::new(&mut draft.check_seconds)
                    .range(0..=86_400)
                    .prefix("every ")
                    .suffix(" s"),
            )
            .on_hover_text("0 reads it only once");
            ui.end_row();
            ui.label("Next row by itself");
            ui.horizontal(|ui| {
                let mut seconds = f64::from(draft.auto_next_ms) / 1000.0;
                let after = egui::DragValue::new(&mut seconds)
                    .range(0.0..=3600.0)
                    .speed(0.1)
                    .custom_formatter(|n, _| {
                        if n == 0.0 {
                            "off".into()
                        } else {
                            format!("after {n} s")
                        }
                    });
                if ui.add(after).changed() {
                    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let ms = (seconds * 1000.0).round() as u32;
                    draft.auto_next_ms = ms;
                }
                ui.checkbox(&mut draft.looping, "Loop");
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            let label = if data.is_some() { "Save" } else { "Add table" };
            let changed = data.is_none_or(|data| data.source != self.draft);
            let ready = self.draft.is_valid() && changed;
            if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                let source = self.draft.clone();
                self.chosen = Some(source.name.clone());
                actions.push(Action::SetDataSource { source });
            }
            let Some(data) = data else { return };
            let name = || data.source.name.clone();
            if ui.button("Read now").clicked() {
                actions.push(Action::ReloadData { name: name() });
            }
            if ui.button("Remove table").clicked() {
                self.chosen = None;
                self.draft = DataSource::default();
                actions.push(Action::RemoveDataSource { name: name() });
            }
        });
    }
}

fn rows(ui: &mut egui::Ui, data: &Data, actions: &mut Vec<Action>) {
    if let Some(error) = &data.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    if data.table.columns.is_empty() {
        if data.error.is_none() {
            ui.label("Nothing read yet");
        }
        return;
    }
    let chat = data.source.is_chat();
    ui.horizontal(|ui| {
        actions.extend(steps(ui, data));
        if chat && ui.button("Show none").clicked() {
            let name = data.source.name.clone();
            actions.push(Action::SetDataRow { name, row: 1 });
        }
    });
    let height = ui.spacing().interact_size.y;
    let columns = if chat {
        // Not the number of the comment.
        2
    } else {
        data.table.columns.len().min(SHOWN_COLUMNS)
    };
    let letters = if chat { 80 } else { 30 };
    egui::ScrollArea::both()
        .max_height(260.0)
        .auto_shrink([false, true])
        .stick_to_bottom(chat)
        .show_rows(ui, height, data.table.rows.len() + 1, |ui, shown| {
            let grid = egui::Grid::new("rows").striped(true).min_col_width(40.0);
            grid.start_row(shown.start).show(ui, |ui| {
                for row in shown {
                    // Row 0 holds the names of the columns.
                    if row == 0 {
                        ui.label("");
                        for column in &data.table.columns[..columns] {
                            ui.strong(short(column, letters));
                        }
                        ui.end_row();
                        continue;
                    }
                    let current = row == data.row();
                    let mut clicked = ui.selectable_label(current, row.to_string()).clicked();
                    for column in 0..columns {
                        let text = data.table.cell(row - 1, column);
                        let mut cell = ui.selectable_label(current, short(text, letters));
                        if chat {
                            cell = cell.on_hover_text(text);
                        }
                        clicked |= cell.clicked();
                    }
                    ui.end_row();
                    if clicked {
                        let name = data.source.name.clone();
                        actions.push(Action::SetDataRow { name, row });
                    }
                }
            });
        });
}

/// One line, so that every row is as high as the others.
fn short(text: &str, letters: usize) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() <= letters {
        return line.to_owned();
    }
    line.chars().take(letters - 1).chain(['…']).collect()
}

/// Adds a column of a table to a title.
pub fn insert(ui: &mut egui::Ui, title: &mut Title, show: &Show) {
    if show.data().is_empty() {
        return;
    }
    ui.menu_button("+ Data", |ui| {
        for data in show.data() {
            let name = &data.source.name;
            ui.menu_button(name, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Some(column) = column(ui, data) {
                        title.items.push(TitleItem::Text {
                            text: format!("{{{name}.{column}}}"),
                            x: 0.5,
                            y: 0.4,
                            size: 0.1,
                            color: Rgba([255; 4]),
                            bold: false,
                            align: Align::Center,
                            font: String::new(),
                            motion: Motion::default(),
                        });
                    }
                });
                ui.separator();
                ui.menu_button("As image", |ui| {
                    if let Some(column) = column(ui, data) {
                        title.items.push(TitleItem::Image {
                            path: format!("{{{name}.{column}}}").into(),
                            x: 0.4,
                            y: 0.4,
                            width: 0.2,
                            height: 0.2,
                            motion: Motion::default(),
                        });
                    }
                });
            });
        }
    });
}

fn column<'a>(ui: &mut egui::Ui, data: &'a Data) -> Option<&'a str> {
    let mut chosen = None;
    for column in &data.table.columns {
        if ui.button(short(column, 30)).clicked() {
            chosen = Some(column.trim());
            ui.close();
        }
    }
    chosen
}
