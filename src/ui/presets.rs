use eframe::egui::{self, Button, Context, Key, Modal, RichText, ScrollArea, TextEdit, Ui};

use crate::presets::{Library, MAX_PRESET_NAME};

use super::{ACCENT, MUTED_TEXT, WARNING};

const NAME_FIELD: &str = "preset_name";

pub enum Action {
    Select(String),
    Save {
        previous: Option<String>,
        name: String,
    },
    Rename {
        previous: String,
        name: String,
    },
    Delete(String),
}

enum Dialog {
    Choose(String),
    Name { mode: NameMode, name: String },
    Delete(String),
}

enum NameMode {
    New,
    Overwrite(String),
    Rename(String),
}

#[derive(Default)]
pub struct Editor {
    dialog: Option<Dialog>,
    error: Option<String>,
}

impl Editor {
    pub fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn open_save(&mut self, library: &Library) {
        self.dialog = Some(match library.selected() {
            Some(name) => Dialog::Choose(name.to_owned()),
            None => new_preset(),
        });
    }

    pub fn toolbar(&mut self, ui: &mut Ui, library: &Library) -> Option<Action> {
        let mut action = None;
        let hint = library.path().display().to_string();
        ui.menu_button("Saved presets", |ui| {
            if library.names().next().is_none() {
                ui.label("Use Save preset to create your first preset.");
            }
            ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                for name in library.names() {
                    ui.horizontal(|ui| {
                        let selected = library.selected() == Some(name);
                        if ui
                            .add_sized([170., 24.], Button::selectable(selected, name).truncate())
                            .on_hover_text(name)
                            .clicked()
                        {
                            action = Some(Action::Select(name.to_owned()));
                            ui.close();
                        }
                        if ui.small_button("Rename").clicked() {
                            self.dialog = Some(Dialog::Name {
                                mode: NameMode::Rename(name.to_owned()),
                                name: name.to_owned(),
                            });
                            ui.close();
                        }
                        if ui.small_button("Delete").clicked() {
                            self.dialog = Some(Dialog::Delete(name.to_owned()));
                            ui.close();
                        }
                    });
                }
            });
        })
        .response
        .on_hover_text(&hint);
        if let Some(name) = library.selected() {
            ui.add_sized(
                [100., 22.],
                egui::Label::new(RichText::new(name).color(ACCENT)).truncate(),
            )
            .on_hover_text(name);
        }
        if ui
            .button("Save preset")
            .on_hover_text(format!("Save preset (Ctrl+S)\n{hint}"))
            .clicked()
        {
            self.open_save(library);
        }
        action
    }

    pub fn show(&mut self, ctx: &Context, library: &Library) -> Option<Action> {
        let dialog = self.dialog.as_mut()?;
        let mut next = None;
        let mut action = None;
        let response = Modal::new(egui::Id::new("preset_dialog")).show(ctx, |ui| {
            ui.set_width(320.);
            match dialog {
                Dialog::Choose(selected) => {
                    ui.heading("Save preset");
                    ui.label(format!("Replace “{selected}” or create a new preset?"));
                    ui.horizontal(|ui| {
                        if ui.button("Overwrite").clicked() {
                            next = Some(Dialog::Name {
                                mode: NameMode::Overwrite(selected.clone()),
                                name: selected.clone(),
                            });
                        }
                        if ui.button("Create new").clicked() {
                            next = Some(new_preset());
                        }
                        cancel(ui);
                    });
                }
                Dialog::Name { mode, name } => {
                    let mode = &*mode;
                    let (title, label, previous) = match mode {
                        NameMode::New => ("New preset", "Save", None),
                        NameMode::Overwrite(old) => {
                            ("Overwrite preset", "Overwrite", Some(old.as_str()))
                        }
                        NameMode::Rename(old) => ("Rename preset", "Rename", Some(old.as_str())),
                    };
                    ui.heading(title);
                    if let NameMode::Overwrite(old) = mode {
                        ui.label(format!("Replace the saved settings for “{old}”."));
                    }
                    let field = ui.add(
                        TextEdit::singleline(name)
                            .id(egui::Id::new(NAME_FIELD))
                            .hint_text("Preset name")
                            .char_limit(MAX_PRESET_NAME)
                            .desired_width(300.),
                    );
                    if field.changed() {
                        self.error = None;
                    }
                    let submit =
                        field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                    if !field.has_focus() && !submit {
                        field.request_focus();
                    }
                    let validation = library.check_name(name, previous);
                    if let Err(error) = &validation
                        && !name.is_empty()
                    {
                        ui.label(RichText::new(error.to_string()).color(MUTED_TEXT));
                    }
                    ui.horizontal(|ui| {
                        let clicked = ui
                            .add_enabled(validation.is_ok(), Button::new(label))
                            .clicked();
                        if validation.is_ok() && (clicked || submit) {
                            let name = name.trim().to_owned();
                            action = Some(if let NameMode::Rename(old) = mode {
                                Action::Rename {
                                    previous: old.clone(),
                                    name,
                                }
                            } else {
                                Action::Save {
                                    previous: previous.map(str::to_owned),
                                    name,
                                }
                            });
                        }
                        cancel(ui);
                    });
                }
                Dialog::Delete(name) => {
                    ui.heading("Delete preset");
                    ui.label(format!("Delete “{name}” from Saved presets?"));
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Delete").color(WARNING)).clicked() {
                            action = Some(Action::Delete(name.clone()));
                        }
                        cancel(ui);
                    });
                }
            }
            if let Some(error) = &self.error {
                ui.colored_label(WARNING, error);
            }
        });
        if response.should_close() {
            self.close();
            return None;
        }
        if let Some(next) = next {
            self.dialog = Some(next);
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(NAME_FIELD)));
            ctx.request_repaint();
        }
        action
    }

    pub fn close(&mut self) {
        self.dialog = None;
        self.error = None;
    }

    pub fn error(&mut self, message: String) {
        self.error = self.dialog.as_ref().map(|_| message);
    }
}

fn new_preset() -> Dialog {
    Dialog::Name {
        mode: NameMode::New,
        name: String::new(),
    }
}

fn cancel(ui: &mut Ui) {
    if ui.button("Cancel").clicked() {
        ui.close();
    }
}
