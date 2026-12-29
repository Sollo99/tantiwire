use std::thread::{self, JoinHandle};

use eframe::egui::{self, Button, DragValue, Slider, Ui};

use crate::plugins::{
    MAX_PATH, MAX_PLUGINS, PluginId, PluginSettings,
    host::{Catalog, Plugin},
    valid_chain,
};

struct Scan {
    rate: u32,
    plugins: Vec<Plugin>,
    error: Option<String>,
}

#[derive(Default)]
pub struct Editor {
    draft: Vec<PluginSettings>,
    catalog: Option<Scan>,
    pending: Option<JoinHandle<Scan>>,
    selected: Option<usize>,
}

impl Editor {
    pub fn open(&mut self, current: &[PluginSettings]) {
        self.draft = current.to_vec();
        self.selected = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        rate: u32,
        demo: bool,
        current: &[PluginSettings],
    ) -> Option<Vec<PluginSettings>> {
        ui.heading("External plugins");
        if demo {
            ui.label("External plugins require a live PipeWire session.");
        }
        if self.pending.as_ref().is_some_and(JoinHandle::is_finished) {
            self.catalog = Some(
                self.pending
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Scan {
                        rate,
                        plugins: Vec::new(),
                        error: Some("Plugin discovery failed".into()),
                    }),
            );
        }
        let rescan = ui
            .add_enabled(
                self.pending.is_none(),
                Button::new("Scan installed plugins"),
            )
            .clicked();
        if self.pending.is_none()
            && (rescan || self.catalog.as_ref().is_some_and(|scan| scan.rate != rate))
        {
            match thread::Builder::new()
                .name("plugin-discovery".into())
                .spawn(move || {
                    let (plugins, error) = Catalog::scan().plugins(rate);
                    Scan {
                        rate,
                        plugins,
                        error,
                    }
                }) {
                Ok(worker) => self.pending = Some(worker),
                Err(error) => {
                    self.catalog = Some(Scan {
                        rate,
                        plugins: Vec::new(),
                        error: Some(format!("Could not start plugin discovery: {error}")),
                    })
                }
            }
        }
        if self.pending.is_some() {
            ui.label("Scanning installed plugins…");
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
            return None;
        }
        let available = self
            .catalog
            .as_ref()
            .map_or(&[][..], |scan| scan.plugins.as_slice());
        if let Some(error) = self.catalog.as_ref().and_then(|scan| scan.error.as_ref()) {
            ui.label(error);
        }
        if self.catalog.is_some() && available.is_empty() {
            ui.label("No compatible mono plugins found.");
        }
        ui.label("Runs after the native effects and before the fader and limiter.");
        if self.draft.len() < MAX_PLUGINS && !available.is_empty() {
            ui.menu_button("Add plugin", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(250.)
                    .show(ui, |ui| {
                        for info in available {
                            let format = match info.id {
                                PluginId::Ladspa(_) => "LADSPA",
                                PluginId::Lv2(_) => "LV2",
                            };
                            if ui.button(format!("{} · {format}", info.name)).clicked() {
                                self.draft.push(PluginSettings {
                                    id: info.id.clone(),
                                    enabled: true,
                                    controls: Default::default(),
                                    model: None,
                                });
                                self.selected = Some(self.draft.len() - 1);
                                ui.close();
                            }
                        }
                    });
            });
        }
        let count = self.draft.len();
        let mut reorder = None;
        let mut remove = None;
        for (index, plugin) in self.draft.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    let toggle = ui
                        .checkbox(&mut plugin.enabled, "")
                        .on_hover_text("Enable plugin");
                    let info = available.iter().find(|info| info.id == plugin.id);
                    let label =
                        info.map_or_else(|| plugin_id(&plugin.id), |info| info.name.clone());
                    let label = ui.selectable_value(&mut self.selected, Some(index), label);
                    toggle.labelled_by(label.id);
                    if ui
                        .add_enabled(index > 0, Button::new("Up").small())
                        .clicked()
                    {
                        reorder = Some((index, index - 1));
                    }
                    if ui
                        .add_enabled(index + 1 < count, Button::new("Down").small())
                        .clicked()
                    {
                        reorder = Some((index, index + 1));
                    }
                    if ui.small_button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some((source, target)) = reorder {
            self.draft.swap(source, target);
            self.selected = Some(target);
        }
        if let Some(index) = remove {
            self.draft.remove(index);
            self.selected = None;
        }
        if let Some(plugin) = self.selected.and_then(|index| self.draft.get_mut(index)) {
            if let Some(info) = available.iter().find(|info| info.id == plugin.id) {
                show_controls(ui, plugin, info);
            } else {
                ui.label("Scan for installed plugins to edit this plugin’s controls.");
            }
        }
        if self.draft == current {
            return None;
        }
        ui.horizontal(|ui| {
            if ui.small_button("Discard changes").clicked() {
                self.open(current);
            }
            ui.add_enabled(
                valid_chain(&self.draft),
                Button::new("Apply plugin changes"),
            )
            .on_hover_text("Rebuilds the PipeWire source and briefly interrupts connected apps")
            .clicked()
            .then(|| self.draft.clone())
        })
        .inner
    }
}

fn plugin_id(id: &PluginId) -> String {
    match id {
        PluginId::Ladspa(id) => format!("LADSPA {id}"),
        PluginId::Lv2(uri) => uri.clone(),
    }
}

fn show_controls(ui: &mut Ui, plugin: &mut PluginSettings, info: &Plugin) {
    for control in &info.controls {
        let mut value = control.value(plugin);
        let changed = if control.toggle {
            let mut checked = value > 0.;
            let changed = ui.checkbox(&mut checked, &control.name).changed();
            value = f32::from(u8::from(checked));
            changed
        } else if control.min == -f32::MAX || control.max == f32::MAX {
            ui.horizontal(|ui| {
                ui.label(&control.name);
                ui.add(
                    DragValue::new(&mut value)
                        .range(control.min..=control.max)
                        .max_decimals(if control.integer { 0 } else { 4 }),
                )
                .changed()
            })
            .inner
        } else {
            ui.add(
                Slider::new(&mut value, control.min..=control.max)
                    .text(&control.name)
                    .logarithmic(control.logarithmic)
                    .step_by(if control.integer { 1. } else { 0. }),
            )
            .changed()
        };
        if changed {
            plugin.controls.insert(control.key.clone(), value);
        }
    }
    if info.model {
        let mut path = plugin.model.clone().unwrap_or_default();
        let label = ui.label("NAM model file");
        if ui
            .add(
                egui::TextEdit::singleline(&mut path)
                    .hint_text("/path/to/model.nam")
                    .char_limit(MAX_PATH),
            )
            .labelled_by(label.id)
            .changed()
        {
            plugin.model = (!path.is_empty()).then_some(path);
        }
    }
}
