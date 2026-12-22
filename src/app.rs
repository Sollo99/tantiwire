use std::{io, path::PathBuf, sync::Arc, time::Duration};

use eframe::egui::{
    self, Align, Button, CentralPanel, Frame, Layout, Panel, RichText, ScrollArea, Ui,
};

use crate::{
    APP_NAME,
    audio::{ChannelAudio, Engine, MixerAudio, SAMPLE_RATE},
    dsp::{
        rack::Effect,
        spectrum::{Analyzer, channel_tap},
    },
    mixer::{BUS_NAMES, ChannelConfig, MAX_CHANNELS, MixerSettings, Signal},
    presets,
    ui::{self, ChannelAction, InputOptions},
};

#[cfg(target_os = "linux")]
use crate::backend::pipewire;

struct Channel {
    id: u64,
    config: ChannelConfig,
    audio: Arc<ChannelAudio>,
}

enum Backend {
    Demo(Engine),
    #[cfg(target_os = "linux")]
    PipeWire(pipewire::Engine),
}

impl Backend {
    fn is_demo(&self) -> bool {
        matches!(self, Self::Demo(_))
    }
}

pub struct MixerApp {
    backend: Backend,
    channels: Vec<Channel>,
    next_id: u64,
    reveal_channel: Option<u64>,
    effects_channel: Option<u64>,
    selected_effect: Effect,
    #[cfg(target_os = "linux")]
    plugin_editor: ui::plugins::Editor,
    audio: Arc<MixerAudio>,
    mixer_settings: MixerSettings,
    routing_open: bool,
    spectrum_open: bool,
    spectrum_tap: u64,
    spectrum_analyzer: Option<Analyzer>,
    #[cfg(target_os = "linux")]
    monitor_bus: usize,
    #[cfg(target_os = "linux")]
    monitor_sink: Option<String>,
    preset_path: Option<PathBuf>,
    notice: Option<(String, bool)>,
}

impl MixerApp {
    pub fn new() -> io::Result<Self> {
        let audio = Arc::new(MixerAudio::default());
        let mut app = Self {
            backend: Backend::Demo(Engine::start(Arc::clone(&audio))?),
            channels: Vec::new(),
            next_id: 1,
            reveal_channel: None,
            effects_channel: None,
            selected_effect: Effect::HighPass,
            #[cfg(target_os = "linux")]
            plugin_editor: ui::plugins::Editor::default(),
            audio,
            mixer_settings: MixerSettings::default(),
            routing_open: false,
            spectrum_open: false,
            spectrum_tap: 0,
            spectrum_analyzer: None,
            #[cfg(target_os = "linux")]
            monitor_bus: 0,
            #[cfg(target_os = "linux")]
            monitor_sink: None,
            preset_path: presets::default_path(),
            notice: None,
        };
        let defaults = || {
            vec![
                ChannelConfig::new("Reference tone", Signal::Sine440),
                ChannelConfig::new("Low tone", Signal::Sine110),
                ChannelConfig::new("Noise floor", Signal::WhiteNoise),
            ]
        };
        let configs = match app.preset_path.as_deref().map(presets::load_default) {
            Some(Ok(preset)) => {
                app.mixer_settings = preset.mixer;
                app.audio.set_controls(preset.mixer);
                preset.channels
            }
            Some(Err(error)) if error.kind() == io::ErrorKind::NotFound => defaults(),
            Some(Err(error)) => {
                app.notice = Some((format!("Could not load preset: {error}"), true));
                defaults()
            }
            None => defaults(),
        };
        app.replace_channels(configs);
        Ok(app)
    }

    fn push_channel(&mut self, config: ChannelConfig) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let audio = Arc::new(ChannelAudio::new(id));
        audio.set_controls(&config);
        audio.set_rack(&config.rack);
        self.channels.push(Channel { id, config, audio });
        id
    }

    fn publish_channels(&self) {
        match &self.backend {
            Backend::Demo(engine) => engine.set_channels(
                self.channels
                    .iter()
                    .map(|channel| Arc::clone(&channel.audio))
                    .collect(),
            ),
            #[cfg(target_os = "linux")]
            Backend::PipeWire(engine) => {
                let monitor = self
                    .monitor_sink
                    .clone()
                    .map(|sink| pipewire::MonitorTarget {
                        bus: self.monitor_bus,
                        sink,
                    });
                let buses = std::array::from_fn(|bus| {
                    self.channels.iter().any(|strip| strip.config.sends[bus])
                        || monitor.as_ref().is_some_and(|target| target.bus == bus)
                });
                engine.configure(pipewire::Configuration {
                    routes: self
                        .channels
                        .iter()
                        .map(|channel| pipewire::Route {
                            channel_id: channel.id,
                            input: channel.config.input.clone(),
                            audio: Arc::clone(&channel.audio),
                            plugins: channel.config.plugins.clone(),
                        })
                        .collect(),
                    buses,
                    monitor,
                });
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn switch_backend(&mut self, demo: bool) {
        if self.backend.is_demo() == demo {
            return;
        }
        let audio = Arc::new(MixerAudio::default());
        audio.set_controls(self.mixer_settings);
        let backend = if demo {
            Engine::start(Arc::clone(&audio)).map(Backend::Demo)
        } else {
            pipewire::Engine::start(Arc::clone(&audio)).map(Backend::PipeWire)
        };
        match backend {
            Ok(backend) => {
                self.backend = backend;
                self.audio = audio;
                self.spectrum_analyzer = None;
                self.monitor_sink = None;
                for channel in &self.channels {
                    channel.audio.publish_levels(Default::default());
                }
                self.publish_channels();
                self.notice = None;
            }
            Err(error) => {
                self.notice = Some((format!("Could not start audio backend: {error}"), true))
            }
        }
    }

    fn replace_channels(&mut self, configs: Vec<ChannelConfig>) {
        self.effects_channel = None;
        self.channels.clear();
        for config in configs {
            self.push_channel(config);
        }
        self.publish_channels();
    }

    fn header(&mut self, ui: &mut Ui) {
        let demo = self.backend.is_demo();
        ui.horizontal(|ui| {
            ui.label(RichText::new(APP_NAME).size(24.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(if demo { "DEMO MODE" } else { "PIPEWIRE" })
                        .monospace()
                        .strong()
                        .color(ui::ACCENT),
                );
            });
        });
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        Button::selectable(self.spectrum_open, "Spectrum")
                            .frame_when_inactive(true),
                    )
                    .clicked()
                {
                    self.spectrum_open = !self.spectrum_open;
                }
                if ui
                    .add(Button::selectable(self.routing_open, "Routing").frame_when_inactive(true))
                    .clicked()
                {
                    self.routing_open = !self.routing_open;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    #[cfg(target_os = "linux")]
                    {
                        let mut use_demo = demo;
                        ui.selectable_value(&mut use_demo, true, "Demo");
                        ui.selectable_value(&mut use_demo, false, "PipeWire");
                        self.switch_backend(use_demo);
                        if let Backend::PipeWire(engine) = &self.backend {
                            let snapshot = engine.snapshot();
                            let color = if snapshot.connected {
                                ui::MUTED_TEXT
                            } else {
                                ui::WARNING
                            };
                            ui.add(
                                egui::Label::new(RichText::new(&snapshot.message).color(color))
                                    .truncate(),
                            )
                            .on_hover_text(&snapshot.message);
                        }
                    }
                    if self.backend.is_demo() {
                        ui.label(RichText::new("Synthetic inputs").color(ui::MUTED_TEXT));
                    }
                });
            });
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let add = Button::new(RichText::new("+ Add channel").color(ui::ACCENT))
                .min_size(egui::vec2(108.0, 28.0));
            if ui
                .add_enabled(self.channels.len() < MAX_CHANNELS, add)
                .on_disabled_hover_text(format!("Limit: {MAX_CHANNELS} channels"))
                .clicked()
            {
                let id = self.push_channel(ChannelConfig::new(
                    format!("Channel {}", self.next_id),
                    Signal::default(),
                ));
                self.reveal_channel = Some(id);
                self.publish_channels();
            }
            ui.menu_button("Factory presets", |ui| {
                if ui
                    .button("Drum Inputs (3 channels)")
                    .on_hover_text("Replace the current mixer channels")
                    .clicked()
                {
                    self.replace_channels(presets::drum_inputs());
                    self.reveal_channel = self.channels.first().map(|channel| channel.id);
                    self.notice = Some(("Drum Inputs preset loaded".into(), false));
                    ui.close();
                }
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = self.preset_path.as_ref().map_or_else(
                    || "No user configuration directory is available".to_string(),
                    |path| path.display().to_string(),
                );
                let load = ui
                    .add_enabled(self.preset_path.is_some(), Button::new("Load preset"))
                    .on_hover_text(&hint)
                    .on_disabled_hover_text(&hint)
                    .clicked();
                let save = ui
                    .add_enabled(self.preset_path.is_some(), Button::new("Save preset"))
                    .on_hover_text(&hint)
                    .on_disabled_hover_text(&hint)
                    .clicked();
                if let Some(path) = self.preset_path.as_deref() {
                    if save {
                        let configs: Vec<_> = self
                            .channels
                            .iter()
                            .map(|channel| channel.config.clone())
                            .collect();
                        self.notice =
                            Some(match presets::save(path, &configs, self.mixer_settings) {
                                Ok(()) => ("Preset saved".into(), false),
                                Err(error) => (format!("Could not save preset: {error}"), true),
                            });
                    }
                    if load {
                        match presets::load_default(path) {
                            Ok(preset) => {
                                self.mixer_settings = preset.mixer;
                                self.audio.set_controls(preset.mixer);
                                self.replace_channels(preset.channels);
                                self.reveal_channel =
                                    self.channels.first().map(|channel| channel.id);
                                self.notice = Some(("Preset loaded".into(), false));
                            }
                            Err(error) => {
                                self.notice =
                                    Some((format!("Could not load preset: {error}"), true))
                            }
                        }
                    }
                }
            });
        });
    }

    fn mixer(&mut self, ui: &mut Ui) {
        if self.channels.is_empty() {
            ui.centered_and_justified(|ui| ui.label("Add a channel to select an input."));
            return;
        }
        #[cfg(target_os = "linux")]
        let snapshot = match &self.backend {
            Backend::Demo(_) => None,
            Backend::PipeWire(engine) => Some(engine.snapshot()),
        };
        let mut action = None;
        let count = self.channels.len();
        let reveal = self.reveal_channel.take();
        ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for (index, channel) in self.channels.iter_mut().enumerate() {
                        let input = InputOptions::Demo(&Signal::ALL);
                        #[cfg(target_os = "linux")]
                        let input =
                            snapshot
                                .as_ref()
                                .map_or(input, |snapshot| InputOptions::PipeWire {
                                    available: &snapshot.inputs,
                                    state: snapshot.routes.get(&channel.id),
                                });
                        let response = ui.push_id(channel.id, |ui| {
                            ui::channel_strip(
                                ui,
                                &mut channel.config,
                                &channel.audio,
                                index,
                                count,
                                input,
                            )
                        });
                        if reveal == Some(channel.id) {
                            response.inner.response.scroll_to_me(None);
                        }
                        if let Some(request) = response.inner.inner {
                            action = Some((index, request));
                        }
                    }
                });
            });
        match action {
            Some((index, ChannelAction::Remove)) => {
                let removed = self.channels.remove(index);
                if self.effects_channel == Some(removed.id) {
                    self.effects_channel = None;
                }
                self.publish_channels();
            }
            Some((index, ChannelAction::MoveLeft)) => {
                self.channels.swap(index, index - 1);
                self.reveal_channel = Some(self.channels[index - 1].id);
                self.publish_channels();
            }
            Some((index, ChannelAction::MoveRight)) => {
                self.channels.swap(index, index + 1);
                self.reveal_channel = Some(self.channels[index + 1].id);
                self.publish_channels();
            }
            #[cfg(target_os = "linux")]
            Some((_, ChannelAction::RouteChanged)) => self.publish_channels(),
            Some((index, ChannelAction::Effects)) => {
                #[cfg(target_os = "linux")]
                self.plugin_editor
                    .open(&self.channels[index].config.plugins);
                self.effects_channel = Some(self.channels[index].id);
            }
            None => {}
        }
    }

    fn effects(&mut self, ctx: &egui::Context) {
        let Some(id) = self.effects_channel else {
            return;
        };
        let Some(channel) = self.channels.iter_mut().find(|channel| channel.id == id) else {
            return;
        };
        let rate = match &self.backend {
            Backend::Demo(_) => Some(SAMPLE_RATE),
            #[cfg(target_os = "linux")]
            Backend::PipeWire(engine) => engine.snapshot().rate,
        };
        let mut open = true;
        let old = channel.config.rack;
        #[cfg(target_os = "linux")]
        let mut plugins_changed = false;
        let name = if channel.config.name.trim().is_empty() {
            "Untitled channel"
        } else {
            &channel.config.name
        };
        egui::Window::new(format!("Effects · {name}"))
            .id(egui::Id::new("channel_effects"))
            .default_width(560.)
            .min_width(410.)
            .vscroll(true)
            .open(&mut open)
            .show(ctx, |ui| {
                ui::rack::editor(
                    ui,
                    &mut channel.config.rack,
                    &mut self.selected_effect,
                    rate,
                );
                #[cfg(target_os = "linux")]
                {
                    ui.separator();
                    if let Some(plugins) = self.plugin_editor.show(
                        ui, rate.unwrap_or(SAMPLE_RATE), self.backend.is_demo(),
                        &channel.config.plugins,
                    ) {
                        plugins_changed = channel.config.plugins != plugins;
                        channel.config.plugins = plugins;
                    }
                }
                #[cfg(not(target_os = "linux"))]
                if !channel.config.plugins.is_empty() {
                    ui.label("External plugins are preserved in presets and run in PipeWire mode on Linux.");
                }
            });
        if channel.config.rack != old {
            channel.audio.set_rack(&channel.config.rack);
        }
        if !open {
            self.effects_channel = None;
        }
        #[cfg(target_os = "linux")]
        if plugins_changed {
            self.publish_channels();
        }
    }

    fn routing(&mut self, ctx: &egui::Context) {
        if !self.routing_open {
            return;
        }
        #[cfg(target_os = "linux")]
        let snapshot = match &self.backend {
            Backend::Demo(_) => None,
            Backend::PipeWire(engine) => Some(engine.snapshot()),
        };
        let demo = self.backend.is_demo();
        let old_settings = self.mixer_settings;
        let mut publish = false;
        egui::Window::new("Routing")
            .default_width(650.)
            .open(&mut self.routing_open)
            .show(ctx, |ui| {
                ui::routing::bus_controls(ui, &mut self.mixer_settings, &self.audio);
                #[cfg(target_os = "linux")]
                if let Some(snapshot) = &snapshot {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "{} devices · {} inputs",
                            snapshot.devices,
                            snapshot.inputs.len()
                        ));
                        ui.label(
                            snapshot
                                .source_channels
                                .map_or("Virtual source unavailable".into(), |count| {
                                    format!("{APP_NAME} · {count} outputs")
                                }),
                        );
                    });
                    publish |= ui::routing::monitor(
                        ui,
                        &mut self.monitor_bus,
                        &mut self.monitor_sink,
                        &snapshot.sinks,
                        &snapshot.monitor,
                    );
                }
                ui.separator();
                ScrollArea::both().max_height(390.).show(ui, |ui| {
                    egui::Grid::new("routing_matrix")
                        .striped(true)
                        .show(ui, |ui| {
                            for label in ["Input", "Channel", "Direct", "Bus A", "Bus B", "Bus pan"]
                            {
                                ui.label(RichText::new(label).strong());
                            }
                            ui.end_row();
                            for (index, channel) in self.channels.iter_mut().enumerate() {
                                let config = &mut channel.config;
                                let source = if demo {
                                    config.signal.label().into()
                                } else {
                                    config.input.as_ref().map_or("Unassigned".into(), |key| {
                                        format!("{} / {}", key.node, key.port)
                                    })
                                };
                                let sends = config.sends;
                                let pan = config.pan;
                                ui::routing::route_row(ui, config, &source, index);
                                if config.sends != sends || config.pan != pan {
                                    channel.audio.set_controls(config);
                                    publish |= config.sends != sends;
                                }
                            }
                        });
                });
            });
        if old_settings != self.mixer_settings {
            self.audio.set_controls(self.mixer_settings);
        }
        if publish {
            self.publish_channels();
        }
    }

    fn spectrum(&mut self, ctx: &egui::Context) {
        if !self.spectrum_open {
            if self.spectrum_analyzer.take().is_some() {
                self.audio.spectrum.select(0);
            }
            return;
        }
        let choices: Vec<(u64, String)> = self
            .channels
            .iter()
            .enumerate()
            .map(|(index, channel)| {
                (
                    channel_tap(channel.id),
                    format!("CH {:02} · {}", index + 1, channel.config.name),
                )
            })
            .chain(
                BUS_NAMES
                    .into_iter()
                    .enumerate()
                    .map(|(index, name)| (index as u64 + 1, name.into())),
            )
            .collect();
        if !choices.iter().any(|(key, _)| *key == self.spectrum_tap) {
            self.spectrum_tap = choices[0].0;
        }
        let analyzer = self.spectrum_analyzer.get_or_insert_with(Analyzer::new);
        egui::Window::new("Spectrum")
            .default_width(520.)
            .open(&mut self.spectrum_open)
            .show(ctx, |ui| {
                let label = choices
                    .iter()
                    .find(|(key, _)| *key == self.spectrum_tap)
                    .map(|(_, label)| label.as_str())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt("spectrum_source")
                    .width(200.)
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (key, label) in &choices {
                            ui.selectable_value(&mut self.spectrum_tap, *key, label);
                        }
                    });
                self.audio.spectrum.select(self.spectrum_tap);
                ui::routing::spectrum_view(ui, analyzer, &self.audio.spectrum, self.spectrum_tap);
            });
        if !self.spectrum_open {
            self.audio.spectrum.select(0);
            self.spectrum_analyzer = None;
        }
    }
}

impl eframe::App for MixerApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        Panel::top("mixer_toolbar")
            .resizable(false)
            .frame(Frame::new().fill(ui::SURFACE).inner_margin(16))
            .show_inside(ui, |ui| self.header(ui));
        Panel::bottom("mixer_status")
            .resizable(false)
            .frame(Frame::new().fill(ui::SURFACE).inner_margin(12))
            .show_inside(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui::routing::timing_labels(ui, self.audio.timing(), self.backend.is_demo());
                    ui.separator();
                    ui.label(format!("{} channels", self.channels.len()));
                    if let Some((message, is_error)) = &self.notice {
                        ui.separator();
                        let color = if *is_error { ui::WARNING } else { ui::ACCENT };
                        ui.add(egui::Label::new(RichText::new(message).color(color)).truncate())
                            .on_hover_text(message);
                    }
                });
            });
        CentralPanel::default()
            .frame(Frame::new().fill(ui::BACKGROUND).inner_margin(16))
            .show_inside(ui, |ui| self.mixer(ui));
        self.effects(ui.ctx());
        self.routing(ui.ctx());
        self.spectrum(ui.ctx());
        if !self.channels.is_empty() || !self.backend.is_demo() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_leaves_room_for_mixer_channels() {
        let ctx = egui::Context::default();
        let mut app = MixerApp::new().unwrap();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(880., 610.),
            )),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let panel = Panel::top("test_toolbar")
                .resizable(false)
                .frame(Frame::new().inner_margin(16))
                .show_inside(ui, |ui| app.header(ui));
            assert!(
                panel.response.rect.height() < 170.,
                "{:?}",
                panel.response.rect
            );
        });
    }
}
