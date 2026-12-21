use std::{io, path::PathBuf, sync::Arc, time::Duration};

use eframe::egui::{
    self, Align, Button, CentralPanel, Frame, Layout, Panel, RichText, ScrollArea, Ui,
};

use crate::{
    audio::{ChannelAudio, Engine, SAMPLE_RATE},
    dsp::rack::Effect,
    mixer::{ChannelConfig, MAX_CHANNELS, Signal},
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
    preset_path: Option<PathBuf>,
    notice: Option<(String, bool)>,
}

impl MixerApp {
    pub fn new() -> io::Result<Self> {
        let mut app = Self {
            backend: Backend::Demo(Engine::start()?),
            channels: Vec::new(),
            next_id: 1,
            reveal_channel: None,
            effects_channel: None,
            selected_effect: Effect::HighPass,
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
        let configs = match app.preset_path.as_deref().map(presets::load) {
            Some(Ok(configs)) => configs,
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
        let audio = Arc::new(ChannelAudio::default());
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
            Backend::PipeWire(engine) => engine.set_channels(
                self.channels
                    .iter()
                    .map(|channel| pipewire::Route {
                        channel_id: channel.id,
                        input: channel.config.input.clone(),
                        audio: Arc::clone(&channel.audio),
                    })
                    .collect(),
            ),
        }
    }

    #[cfg(target_os = "linux")]
    fn switch_backend(&mut self, demo: bool) {
        if self.backend.is_demo() == demo {
            return;
        }
        let backend = if demo {
            Engine::start().map(Backend::Demo)
        } else {
            pipewire::Engine::start().map(Backend::PipeWire)
        };
        match backend {
            Ok(backend) => {
                self.backend = backend;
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
            ui.label(RichText::new("Linux Studio Mixer").size(24.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(if demo { "DEMO MODE" } else { "PIPEWIRE" })
                        .monospace()
                        .strong()
                        .color(ui::ACCENT),
                );
            });
        });
        #[cfg(target_os = "linux")]
        ui.horizontal(|ui| {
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
                ui.add(egui::Label::new(RichText::new(&snapshot.message).color(color)).truncate())
                    .on_hover_text(&snapshot.message);
            } else {
                ui.label(RichText::new("Synthetic inputs").color(ui::MUTED_TEXT));
            }
        });
        #[cfg(not(target_os = "linux"))]
        ui.label(RichText::new("Synthetic inputs").color(ui::MUTED_TEXT));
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
                        self.notice = Some(match presets::save(path, &configs) {
                            Ok(()) => ("Preset saved".into(), false),
                            Err(error) => (format!("Could not save preset: {error}"), true),
                        });
                    }
                    if load {
                        match presets::load(path) {
                            Ok(configs) => {
                                self.replace_channels(configs);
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
                )
            });
        if channel.config.rack != old {
            channel.audio.set_rack(&channel.config.rack);
        }
        if !open {
            self.effects_channel = None;
        }
    }

    fn backend_status(&self, ui: &mut Ui) {
        match &self.backend {
            Backend::Demo(_) => {
                ui.label(RichText::new(format!("{} kHz", SAMPLE_RATE / 1000)).monospace());
            }
            #[cfg(target_os = "linux")]
            Backend::PipeWire(engine) => {
                let snapshot = engine.snapshot();
                ui.label(
                    snapshot
                        .rate
                        .map_or_else(|| "Rate unavailable".into(), |rate| format!("{rate} Hz")),
                );
                ui.separator();
                ui.label(format!(
                    "{} devices / {} inputs",
                    snapshot.devices,
                    snapshot.inputs.len()
                ));
                ui.separator();
                ui.label(snapshot.source_channels.map_or_else(
                    || "Virtual source unavailable".into(),
                    |channels| format!("Linux Studio Mixer · {channels} out"),
                ))
                .on_hover_text(
                    "Select Linux Studio Mixer as the input in another PipeWire application",
                );
            }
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
                ui.horizontal(|ui| {
                    self.backend_status(ui);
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
        if !self.channels.is_empty() || !self.backend.is_demo() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
}
