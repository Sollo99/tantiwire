use std::{io, path::PathBuf, sync::Arc, time::Duration};

use eframe::egui::{
    self, Align, Button, CentralPanel, Frame, Layout, Panel, RichText, ScrollArea, Ui,
};

use crate::{
    audio::{ChannelAudio, Engine, SAMPLE_RATE},
    mixer::{ChannelConfig, MAX_CHANNELS, Signal},
    presets,
    ui::{self, ChannelAction},
};

struct Channel {
    id: u64,
    config: ChannelConfig,
    audio: Arc<ChannelAudio>,
}

pub struct MixerApp {
    engine: Engine,
    channels: Vec<Channel>,
    next_id: u64,
    reveal_channel: Option<u64>,
    preset_path: Option<PathBuf>,
    notice: Option<(String, bool)>,
}

impl MixerApp {
    pub fn new() -> io::Result<Self> {
        let mut app = Self {
            engine: Engine::start()?,
            channels: Vec::new(),
            next_id: 1,
            reveal_channel: None,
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
        self.channels.push(Channel { id, config, audio });
        id
    }

    fn publish_channels(&self) {
        self.engine.set_channels(
            self.channels
                .iter()
                .map(|channel| Arc::clone(&channel.audio))
                .collect(),
        );
    }

    fn replace_channels(&mut self, configs: Vec<ChannelConfig>) {
        self.channels.clear();
        for config in configs {
            self.push_channel(config);
        }
        self.publish_channels();
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Linux Studio Mixer").size(24.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("DEMO MODE")
                        .monospace()
                        .strong()
                        .color(ui::ACCENT),
                );
            });
        });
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
            ui.centered_and_justified(|ui| ui.label("Add a channel to meter a demo signal."));
            return;
        }
        let mut action = None;
        let count = self.channels.len();
        let reveal = self.reveal_channel.take();
        ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for (index, channel) in self.channels.iter_mut().enumerate() {
                        let response = ui.push_id(channel.id, |ui| {
                            ui::channel_strip(ui, &mut channel.config, &channel.audio, index, count)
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
                self.channels.remove(index);
                self.publish_channels();
            }
            Some((index, ChannelAction::MoveLeft)) => {
                self.channels.swap(index, index - 1);
                self.reveal_channel = Some(self.channels[index - 1].id);
            }
            Some((index, ChannelAction::MoveRight)) => {
                self.channels.swap(index, index + 1);
                self.reveal_channel = Some(self.channels[index + 1].id);
            }
            None => {}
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
                    ui.label(RichText::new(format!("{} kHz", SAMPLE_RATE / 1000)).monospace());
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
        if !self.channels.is_empty() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
}
