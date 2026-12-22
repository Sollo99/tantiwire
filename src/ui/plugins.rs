use eframe::egui::{self, Button, DragValue, Slider, Ui};

use crate::plugins::{
    MAX_PATH, MAX_PLUGINS, PluginId, PluginSettings,
    host::{Catalog, Plugin},
    valid_chain,
};

#[derive(Default)]
pub struct Editor {
    draft: Vec<PluginSettings>,
    catalog: Option<(u32, Vec<Plugin>, Option<String>)>,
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
            ui.label("Switch to PipeWire to hear external plugins.");
        }
        let rescan = ui.button("Scan installed plugins").clicked();
        if rescan
            || self
                .catalog
                .as_ref()
                .is_some_and(|(previous, _, _)| *previous != rate)
        {
            let (plugins, error) = Catalog::scan().plugins(rate);
            self.catalog = Some((rate, plugins, error));
        }
        let available = self
            .catalog
            .as_ref()
            .map_or(&[][..], |(_, plugins, _)| plugins);
        if let Some((_, _, Some(error))) = &self.catalog {
            ui.label(error);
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
                    ui.checkbox(&mut plugin.enabled, "")
                        .on_hover_text("Enable plugin");
                    let info = available.iter().find(|info| info.id == plugin.id);
                    let label =
                        info.map_or_else(|| plugin_id(&plugin.id), |info| info.name.clone());
                    ui.selectable_value(&mut self.selected, Some(index), label);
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
        ui.label("NAM model file");
        if ui
            .add(
                egui::TextEdit::singleline(&mut path)
                    .hint_text("/path/to/model.nam")
                    .char_limit(MAX_PATH),
            )
            .changed()
        {
            plugin.model = (!path.is_empty()).then_some(path);
        }
    }
}
