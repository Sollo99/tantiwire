use std::{io, sync::Arc, time::Duration};

use eframe::egui::{
    self, Button, CentralPanel, Frame, Key, Modifiers, Panel, RichText, ScrollArea, Ui,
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

// Local development only. Linux release builds always start PipeWire.
#[cfg(target_os = "linux")]
const LINUX_DEV_DEMO: bool = false;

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
    fn start(audio: Arc<MixerAudio>) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        if !cfg!(debug_assertions) || !LINUX_DEV_DEMO {
            return pipewire::Engine::start(audio).map(Self::PipeWire);
        }
        Engine::start(audio).map(Self::Demo)
    }

    fn is_demo(&self) -> bool {
        matches!(self, Self::Demo(_))
    }
}

pub struct MixerApp {
    backend: Backend,
    expert: bool,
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
    monitor_bus: usize,
    #[cfg(target_os = "linux")]
    monitor_sink: Option<String>,
    library: Option<presets::Library>,
    preset_editor: ui::presets::Editor,
    notice: Option<(String, bool)>,
}

impl MixerApp {
    pub fn new() -> io::Result<Self> {
        Self::with_library(presets::Library::open())
    }

    fn with_library(library: io::Result<presets::Library>) -> io::Result<Self> {
        let audio = Arc::new(MixerAudio::default());
        let mut app = Self {
            backend: Backend::start(Arc::clone(&audio))?,
            expert: false,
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
            monitor_bus: 0,
            #[cfg(target_os = "linux")]
            monitor_sink: None,
            library: None,
            preset_editor: ui::presets::Editor::default(),
            notice: None,
        };
        match library {
            Ok(library) => app.library = Some(library),
            Err(error) => {
                app.notice = Some((format!("Could not open saved presets: {error}"), true))
            }
        }
        if let Some(preset) = app
            .library
            .as_ref()
            .and_then(presets::Library::current)
            .cloned()
        {
            app.restore_preset(preset);
        } else if app.backend.is_demo() {
            app.replace_channels(vec![
                ChannelConfig::new("Reference tone", Signal::Sine440),
                ChannelConfig::new("Low tone", Signal::Sine110),
                ChannelConfig::new("Noise floor", Signal::WhiteNoise),
            ]);
        } else {
            app.replace_channels(vec![
                ChannelConfig::new("Channel 1", Signal::default()),
                ChannelConfig::new("Channel 2", Signal::default()),
            ]);
        }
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

    fn replace_channels(&mut self, configs: Vec<ChannelConfig>) {
        self.effects_channel = None;
        self.channels.clear();
        for config in configs {
            self.push_channel(config);
        }
        self.publish_channels();
    }

    fn add_channel(&mut self) {
        if self.channels.len() < MAX_CHANNELS {
            let id = self.push_channel(ChannelConfig::new(
                format!("Channel {}", self.next_id),
                Signal::default(),
            ));
            self.reveal_channel = Some(id);
            self.publish_channels();
        }
    }

    fn open_effects(&mut self, index: usize) {
        let Some(channel) = self.channels.get(index) else {
            return;
        };
        if self.effects_channel == Some(channel.id) {
            return;
        }
        #[cfg(target_os = "linux")]
        self.plugin_editor.open(&channel.config.plugins);
        self.effects_channel = Some(channel.id);
        self.reveal_channel = Some(channel.id);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.preset_editor.is_open() || ctx.text_edit_focused() || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        let key = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.matches_exact(Modifiers::CTRL) => Some(*key),
                _ => None,
            })
        });
        match key {
            Some(Key::N) => self.add_channel(),
            Some(Key::S) => {
                if let Some(library) = &self.library {
                    self.preset_editor.open_save(library);
                }
            }
            Some(Key::R) => self.routing_open = !self.routing_open,
            Some(Key::P) if self.expert => self.spectrum_open = !self.spectrum_open,
            Some(key) if self.expert => {
                let numbers = [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ];
                if let Some(index) = numbers.iter().position(|&number| number == key) {
                    self.open_effects(index);
                }
            }
            _ => {}
        }
    }

    fn set_expert(&mut self, expert: bool) {
        self.expert = expert;
        if !expert {
            self.effects_channel = None;
            self.spectrum_open = false;
            self.spectrum_analyzer = None;
            self.audio.spectrum.select(0);
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let narrow = ui.available_width() < 740.;
        ui.horizontal_wrapped(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(APP_NAME).size(20.0).strong());
                ui.add_space(8.0);
                if ui.selectable_label(!self.expert, "Easy").clicked() {
                    self.set_expert(false);
                }
                if ui.selectable_label(self.expert, "Expert").clicked() {
                    self.set_expert(true);
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let routing = if self.expert { "Routing" } else { "Monitor" };
                if ui
                    .add(Button::selectable(self.routing_open, routing).frame_when_inactive(true))
                    .on_hover_text(format!("{routing} (Ctrl+R)"))
                    .clicked()
                {
                    self.routing_open = !self.routing_open;
                }
                if self.expert
                    && ui
                        .add(
                            Button::selectable(self.spectrum_open, "Spectrum")
                                .frame_when_inactive(true),
                        )
                        .on_hover_text("Toggle spectrum (Ctrl+P)")
                        .clicked()
                {
                    self.spectrum_open = !self.spectrum_open;
                }
            });
            if narrow {
                ui.end_row();
            } else {
                ui.add_space(10.0);
            }
            ui.horizontal(|ui| {
                let add = Button::new(RichText::new("+ Add channel").color(ui::ACCENT));
                if ui
                    .add_enabled(self.channels.len() < MAX_CHANNELS, add)
                    .on_hover_text("Add channel (Ctrl+N)")
                    .on_disabled_hover_text(format!("Limit: {MAX_CHANNELS} channels"))
                    .clicked()
                {
                    self.add_channel();
                }
                if let Some(library) = &self.library {
                    if let Some(action) = self.preset_editor.toolbar(ui, library) {
                        self.preset_action(action);
                    }
                } else {
                    ui.label("Saved presets unavailable");
                }
            });
        });
    }

    fn status(&self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if self.backend.is_demo() {
                ui.colored_label(ui::MUTED_TEXT, "Test inputs");
            }
            #[cfg(target_os = "linux")]
            if let Backend::PipeWire(engine) = &self.backend {
                let snapshot = engine.snapshot();
                let color = if snapshot.connected {
                    ui::MUTED_TEXT
                } else {
                    ui::WARNING
                };
                ui.add(egui::Label::new(RichText::new(&snapshot.message).color(color)).truncate())
                    .on_hover_text(&snapshot.message);
            }
            if self.expert {
                ui.separator();
                ui::routing::timing_labels(ui, self.audio.timing(), self.backend.is_demo());
                ui.separator();
                ui.label(format!("{} channels", self.channels.len()));
            }
            if let Some((message, is_error)) = &self.notice {
                ui.separator();
                let color = if *is_error { ui::WARNING } else { ui::ACCENT };
                ui.add(egui::Label::new(RichText::new(message).color(color)).truncate())
                    .on_hover_text(message);
            }
        });
    }

    fn restore_preset(&mut self, preset: presets::MixerPreset) {
        self.mixer_settings = preset.mixer;
        self.audio.set_controls(preset.mixer);
        self.replace_channels(preset.channels);
        self.reveal_channel = self.channels.first().map(|channel| channel.id);
    }

    fn preset_action(&mut self, action: ui::presets::Action) {
        use ui::presets::Action;
        let Some(library) = self.library.as_mut() else {
            return;
        };
        let result = match action {
            Action::Select(name) => library.select(&name).map(|preset| {
                self.restore_preset(preset);
                "Preset loaded"
            }),
            Action::Save { previous, name } => {
                let preset = presets::MixerPreset {
                    channels: self
                        .channels
                        .iter()
                        .map(|channel| channel.config.clone())
                        .collect(),
                    mixer: self.mixer_settings,
                };
                library
                    .save(&name, previous.as_deref(), preset)
                    .map(|_| "Preset saved")
            }
            Action::Rename { previous, name } => {
                library.rename(&previous, &name).map(|_| "Preset renamed")
            }
            Action::Delete(name) => library.delete(&name).map(|_| "Preset deleted"),
        };
        self.notice = Some(match result {
            Ok(message) => {
                self.preset_editor.close();
                (message.into(), false)
            }
            Err(error) => {
                self.preset_editor.error(error.to_string());
                (format!("Preset error: {error}"), true)
            }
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
                                self.expert,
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
            Some((index, ChannelAction::Effects)) => self.open_effects(index),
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
                        ui,
                        rate.unwrap_or(SAMPLE_RATE),
                        self.backend.is_demo(),
                        &channel.config.plugins,
                    ) {
                        plugins_changed = channel.config.plugins != plugins;
                        channel.config.plugins = plugins;
                    }
                }
                #[cfg(not(target_os = "linux"))]
                if !channel.config.plugins.is_empty() {
                    ui.label(
                        "External plugins are preserved in presets and run on Linux with PipeWire.",
                    );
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
        let bus = &mut self.monitor_bus;
        let title = if self.expert { "Routing" } else { "Monitor" };
        egui::Window::new(title)
            .id(egui::Id::new("routing"))
            .default_width(if self.expert { 650. } else { 360. })
            .vscroll(true)
            .open(&mut self.routing_open)
            .show(ctx, |ui| {
                #[cfg(target_os = "linux")]
                if let Some(snapshot) = &snapshot {
                    if self.expert {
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
                    }
                    publish |= ui::routing::monitor(
                        ui,
                        bus,
                        &mut self.monitor_sink,
                        &snapshot.sinks,
                        &snapshot.monitor,
                    );
                }
                if demo && !self.expert {
                    ui::routing::select_bus(ui, bus);
                }
                ui::routing::bus_controls(
                    ui,
                    &mut self.mixer_settings,
                    &self.audio,
                    (!self.expert).then_some(*bus),
                );
                ui.separator();
                ScrollArea::both().max_height(390.).show(ui, |ui| {
                    egui::Grid::new("routing_matrix")
                        .striped(true)
                        .show(ui, |ui| {
                            if self.expert {
                                for label in
                                    ["Input", "Channel", "Direct", "Bus A", "Bus B", "Bus pan"]
                                {
                                    ui.label(RichText::new(label).strong());
                                }
                            } else {
                                ui.label("Channel");
                                ui.label(BUS_NAMES[*bus]);
                            }
                            ui.end_row();
                            for (index, channel) in self.channels.iter_mut().enumerate() {
                                let config = &mut channel.config;
                                let sends = config.sends;
                                let pan = config.pan;
                                if self.expert {
                                    let source = if demo {
                                        config.signal.label().into()
                                    } else {
                                        config.input.as_ref().map_or("Unassigned".into(), |key| {
                                            format!("{} / {}", key.node, key.port)
                                        })
                                    };
                                    ui::routing::route_row(ui, config, &source, index);
                                } else {
                                    ui::routing::monitor_row(ui, config, *bus);
                                }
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

    fn draw(&mut self, ui: &mut Ui) {
        self.shortcuts(ui.ctx());
        Panel::top("mixer_toolbar")
            .resizable(false)
            .frame(Frame::new().fill(ui::SURFACE).inner_margin(12))
            .show_inside(ui, |ui| self.header(ui));
        Panel::bottom("mixer_status")
            .resizable(false)
            .frame(Frame::new().fill(ui::SURFACE).inner_margin(8))
            .show_inside(ui, |ui| self.status(ui));
        CentralPanel::default()
            .frame(Frame::new().fill(ui::BACKGROUND).inner_margin(12))
            .show_inside(ui, |ui| self.mixer(ui));
        if self.expert {
            self.effects(ui.ctx());
            self.spectrum(ui.ctx());
        }
        self.routing(ui.ctx());
        if let Some(library) = &self.library
            && let Some(action) = self.preset_editor.show(ui.ctx(), library)
        {
            self.preset_action(action);
        }
        if (!self.channels.is_empty() || !self.backend.is_demo())
            && ui.input(|input| input.viewport().minimized != Some(true))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
}

impl eframe::App for MixerApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> MixerApp {
        let dir = tempfile::tempdir().unwrap();
        let library = presets::Library::open_at(dir.path().join("presets.json"), None);
        MixerApp::with_library(library).unwrap()
    }

    #[test]
    fn shortcuts_respect_channel_limits_and_keyboard_focus() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.replace_channels(vec![ChannelConfig::new("Voice", Signal::Sine440)]);
        let press = |app: &mut MixerApp, key| {
            let input = egui::RawInput {
                events: [true, false]
                    .into_iter()
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::CTRL,
                    })
                    .collect(),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                app.shortcuts(ui.ctx());
                ui.text_edit_singleline(&mut app.channels[0].config.name);
            });
        };
        press(&mut app, Key::N);
        assert_eq!(app.channels.len(), 2);
        assert!(!app.expert);
        press(&mut app, Key::Num2);
        press(&mut app, Key::P);
        assert!(app.effects_channel.is_none() && !app.spectrum_open);
        app.set_expert(true);
        press(&mut app, Key::Num2);
        assert_eq!(app.effects_channel, Some(app.channels[1].id));
        press(&mut app, Key::Num9);
        assert_eq!(app.effects_channel, Some(app.channels[1].id));
        press(&mut app, Key::R);
        press(&mut app, Key::P);
        assert!(app.routing_open && app.spectrum_open);
        app.channels[0].config.invert_polarity = true;
        app.channels[0].config.sends[1] = true;
        let config = app.channels[0].config.clone();
        let audio = Arc::clone(&app.channels[0].audio);
        app.audio.spectrum.select(channel_tap(app.channels[0].id));
        app.set_expert(false);
        assert_eq!(app.audio.spectrum.selection(), 0);
        assert!(app.effects_channel.is_none() && !app.spectrum_open && app.routing_open);
        assert!(Arc::ptr_eq(&app.channels[0].audio, &audio));
        assert_eq!(app.channels[0].config, config);
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.text_edit_singleline(&mut app.channels[0].config.name)
                .request_focus();
        });
        press(&mut app, Key::N);
        assert_eq!(app.channels.len(), 2);
        app.replace_channels(vec![
            ChannelConfig::new("Tone", Signal::Sine440);
            MAX_CHANNELS
        ]);
        app.add_channel();
        assert_eq!(app.channels.len(), MAX_CHANNELS);
    }

    #[test]
    fn startup_uses_the_build_backend() {
        let app = test_app();
        #[cfg(target_os = "linux")]
        {
            assert_eq!(
                app.backend.is_demo(),
                cfg!(debug_assertions) && LINUX_DEV_DEMO
            );
            if !app.backend.is_demo() {
                assert!(
                    app.channels
                        .iter()
                        .all(|channel| channel.config.input.is_none())
                );
            }
        }
        #[cfg(not(target_os = "linux"))]
        assert!(app.backend.is_demo());
    }

    #[test]
    fn views_show_their_controls_at_the_minimum_window_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = presets::Library::open_at(dir.path().join("presets.json"), None).unwrap();
        library
            .save(
                "Studio mix",
                None,
                presets::MixerPreset {
                    channels: vec![ChannelConfig::new("Voice", Signal::Sine440)],
                    mixer: MixerSettings::default(),
                },
            )
            .unwrap();
        let mut app = MixerApp::with_library(Ok(library)).unwrap();
        assert_eq!(app.channels[0].config.name, "Voice");
        for size in [egui::vec2(550., 450.), egui::vec2(880., 610.)] {
            let ctx = egui::Context::default();
            ctx.set_visuals(ui::visuals());
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for expert in [false, true] {
                app.set_expert(expert);
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| app.draw(ui));
                let labels: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| {
                        if let egui::epaint::Shape::Text(text) = &clipped.shape {
                            Some((text.galley.text(), text.visual_bounding_rect()))
                        } else {
                            None
                        }
                    })
                    .collect();
                let visible = |name: &str| {
                    labels
                        .iter()
                        .any(|(text, rect)| text.starts_with(name) && screen.contains_rect(*rect))
                };
                for label in [
                    "Easy",
                    "Expert",
                    "+ Add channel",
                    "Save preset",
                    "Mute",
                    "Solo",
                    "Voice",
                ] {
                    assert!(visible(label), "{size:?} {label}: {labels:?}");
                }
                for label in ["Routing", "Spectrum", "Invert", "Effects", "Remove"] {
                    assert_eq!(visible(label), expert, "{size:?} {label}: {labels:?}");
                }
                assert_eq!(visible("Monitor"), !expert);
                assert!(!visible("Demo"));
            }
        }
    }

    #[test]
    fn toolbar_leaves_room_for_mixer_channels() {
        let ctx = egui::Context::default();
        let mut app = test_app();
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
                panel.response.rect.height() < 78.,
                "{:?}",
                panel.response.rect
            );
        });
    }
}
