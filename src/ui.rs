#[cfg(target_os = "linux")]
pub mod plugins;
pub mod presets;
pub mod rack;
pub mod routing;

use eframe::egui::{
    self, Align, Button, Color32, ComboBox, Frame, InnerResponse, Layout, Rect, RichText, Sense,
    Slider, Stroke, TextEdit, Ui, Visuals, pos2, vec2,
};

use crate::{
    audio::ChannelAudio,
    dsp::{Levels, gain_to_db},
    mixer::{ChannelConfig, MAX_GAIN_DB, MAX_NAME_LENGTH, MIN_GAIN_DB, Signal},
};

#[cfg(target_os = "linux")]
use crate::backend::pipewire::{InputPort, RouteState};

pub const BACKGROUND: Color32 = Color32::from_rgb(16, 20, 24);
pub const SURFACE: Color32 = Color32::from_rgb(23, 29, 34);
pub const ACCENT: Color32 = Color32::from_rgb(94, 228, 206);
pub const MUTED_TEXT: Color32 = Color32::from_rgb(157, 176, 184);
pub const WARNING: Color32 = Color32::from_rgb(255, 117, 111);
const BORDER: Color32 = Color32::from_rgb(46, 60, 66);
const STRIP_WIDTH: f32 = 174.0;
const METER_FLOOR: f32 = -60.0;

pub fn visuals() -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = BACKGROUND;
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 48, 54);
    visuals.widgets.inactive.bg_fill = visuals.widgets.inactive.weak_bg_fill;
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 68, 73);
    visuals.widgets.hovered.bg_fill = visuals.widgets.hovered.weak_bg_fill;
    visuals.selection.bg_fill = Color32::from_rgb(21, 79, 73);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals
}

pub enum ChannelAction {
    Remove,
    MoveLeft,
    MoveRight,
    Effects,
    #[cfg(target_os = "linux")]
    RouteChanged,
}

pub enum InputOptions<'a> {
    Demo(&'a [Signal]),
    #[cfg(target_os = "linux")]
    PipeWire {
        available: &'a [InputPort],
        state: Option<&'a RouteState>,
    },
}

pub fn channel_strip(
    ui: &mut Ui,
    config: &mut ChannelConfig,
    audio: &ChannelAudio,
    index: usize,
    count: usize,
    input: InputOptions<'_>,
    expert: bool,
) -> InnerResponse<Option<ChannelAction>> {
    Frame::new()
        .fill(SURFACE)
        .inner_margin(12)
        .corner_radius(6)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(STRIP_WIDTH);
                let mut action = None;
                let channel_label = ui
                    .horizontal(|ui| {
                        let label = ui.label(
                            RichText::new(format!("{:02}", index + 1))
                                .monospace()
                                .color(MUTED_TEXT),
                        );
                        let name_width = if expert {
                            STRIP_WIDTH - 82.
                        } else {
                            STRIP_WIDTH - 26.
                        };
                        ui.add(
                            TextEdit::singleline(&mut config.name)
                                .desired_width(name_width)
                                .char_limit(MAX_NAME_LENGTH)
                                .frame(Frame::NONE)
                                .hint_text("Channel name"),
                        )
                        .labelled_by(label.id)
                        .on_hover_text("Channel name");
                        if expert {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(index + 1 < count, Button::new(">"))
                                    .labelled_by(label.id)
                                    .on_hover_text("Move channel right")
                                    .clicked()
                                {
                                    action = Some(ChannelAction::MoveRight);
                                }
                                if ui
                                    .add_enabled(index > 0, Button::new("<"))
                                    .labelled_by(label.id)
                                    .on_hover_text("Move channel left")
                                    .clicked()
                                {
                                    action = Some(ChannelAction::MoveLeft);
                                }
                            });
                        }
                        label.id
                    })
                    .inner;
                ui.add_space(4.0);
                let previous_signal = config.signal;
                match input {
                    InputOptions::Demo(signals) => {
                        ComboBox::from_id_salt("input")
                            .width(STRIP_WIDTH)
                            .selected_text(config.signal.label())
                            .show_ui(ui, |ui| {
                                for &signal in signals {
                                    ui.selectable_value(&mut config.signal, signal, signal.label());
                                }
                            })
                            .response
                            .labelled_by(channel_label)
                            .on_hover_text("Test input");
                    }
                    #[cfg(target_os = "linux")]
                    InputOptions::PipeWire { available, state } => {
                        if pipewire_input(ui, config, available, state, channel_label, expert) {
                            action = Some(ChannelAction::RouteChanged);
                        }
                    }
                }
                ui.add_space(12.0);
                let levels = audio.levels();
                let mut gain_changed = false;
                let height =
                    (ui.available_height() - if expert { 130. } else { 86. }).clamp(150., 360.);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(104.0);
                        ui.label(RichText::new("dBFS").small().color(MUTED_TEXT));
                        meter(ui, levels, height);
                    });
                    ui.vertical_centered(|ui| {
                        ui.set_width(58.0);
                        let gain_label = ui.label(RichText::new("GAIN").small().color(MUTED_TEXT));
                        ui.spacing_mut().slider_width = height;
                        let thickness = ui
                            .text_style_height(&egui::TextStyle::Body)
                            .max(ui.spacing().interact_size.y);
                        gain_changed = ui
                            .add_sized(
                                [thickness, height],
                                Slider::new(&mut config.gain_db, MIN_GAIN_DB..=MAX_GAIN_DB)
                                    .vertical()
                                    .trailing_fill(true)
                                    .fixed_decimals(1)
                                    .show_value(false),
                            )
                            .labelled_by(gain_label.id)
                            .labelled_by(channel_label)
                            .on_hover_text("Channel gain")
                            .changed();
                        ui.label(
                            RichText::new(format!("{:+.1} dB", config.gain_db))
                                .monospace()
                                .small(),
                        );
                    });
                });
                ui.add_space(8.0);
                let mut strip_changed = false;
                ui.horizontal(|ui| {
                    let width = (STRIP_WIDTH - ui.spacing().item_spacing.x) / 2.;
                    let mute = if config.muted {
                        RichText::new("Muted").color(WARNING)
                    } else {
                        RichText::new("Mute")
                    };
                    if ui
                        .add_sized(
                            [width, 28.],
                            Button::selectable(config.muted, mute).frame_when_inactive(true),
                        )
                        .labelled_by(channel_label)
                        .clicked()
                    {
                        config.muted = !config.muted;
                        strip_changed = true;
                    }
                    if ui
                        .add_sized(
                            [width, 28.],
                            Button::selectable(config.solo, "Solo").frame_when_inactive(true),
                        )
                        .labelled_by(channel_label)
                        .clicked()
                    {
                        config.solo = !config.solo;
                        strip_changed = true;
                    }
                });
                if expert {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                Button::selectable(config.invert_polarity, "Invert")
                                    .frame_when_inactive(true),
                            )
                            .labelled_by(channel_label)
                            .on_hover_text("Invert input polarity")
                            .clicked()
                        {
                            config.invert_polarity = !config.invert_polarity;
                            strip_changed = true;
                        }
                        let label = if config.rack.bypass {
                            "FX bypassed".to_owned()
                        } else {
                            format!("Effects ({})", config.rack.enabled_count())
                        };
                        let effects = ui.button(label).labelled_by(channel_label);
                        let effects = if index < 9 {
                            effects.on_hover_text(format!("Channel effects (Ctrl+{})", index + 1))
                        } else {
                            effects
                        };
                        if effects.clicked() {
                            action = Some(ChannelAction::Effects);
                        }
                        if ui
                            .add(
                                Button::new(RichText::new("Remove").small().color(MUTED_TEXT))
                                    .frame(false),
                            )
                            .labelled_by(channel_label)
                            .clicked()
                        {
                            action = Some(ChannelAction::Remove);
                        }
                    });
                }
                if gain_changed || strip_changed || previous_signal != config.signal {
                    audio.set_controls(config);
                }
                action
            })
            .inner
        })
}

#[cfg(target_os = "linux")]
fn pipewire_input(
    ui: &mut Ui,
    config: &mut ChannelConfig,
    available: &[InputPort],
    state: Option<&RouteState>,
    input_label: egui::Id,
    expert: bool,
) -> bool {
    let label = config.input.as_ref().map_or_else(
        || "No input".into(),
        |key| {
            available
                .iter()
                .find(|input| &input.key == key)
                .map_or_else(
                    || format!("{} / {}", key.node, key.port),
                    |input| input.label.clone(),
                )
        },
    );
    let mut changed = false;
    ComboBox::from_id_salt("input")
        .width(STRIP_WIDTH)
        .truncate()
        .selected_text(&label)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(config.input.is_none(), "No input")
                .clicked()
            {
                changed = config.input.take().is_some();
            }
            for input in available {
                let selected = config.input.as_ref() == Some(&input.key);
                if ui
                    .selectable_label(selected, &input.label)
                    .on_hover_text(&input.key.node)
                    .clicked()
                    && !selected
                {
                    config.input = Some(input.key.clone());
                    changed = true;
                }
            }
        })
        .response
        .labelled_by(input_label)
        .on_hover_text(label);
    if !expert && (config.input.is_none() || matches!(state, Some(RouteState::Linked)) && !changed)
    {
        return changed;
    }
    let (message, color) = match state {
        _ if config.input.is_none() => ("Unassigned", MUTED_TEXT),
        Some(RouteState::Linked) if !changed => ("Linked to virtual source", ACCENT),
        Some(RouteState::Paused) if !changed => ("Route paused", MUTED_TEXT),
        Some(RouteState::Missing) if !changed => ("Input unavailable", WARNING),
        Some(RouteState::Failed(error)) if !changed => {
            ui.label(
                RichText::new("Route failed · retrying")
                    .small()
                    .color(WARNING),
            )
            .on_hover_text(error);
            return changed;
        }
        _ => ("Waiting for route", MUTED_TEXT),
    };
    ui.label(RichText::new(message).small().color(color));
    changed
}

fn meter(ui: &mut Ui, levels: Levels, height: f32) {
    let peak = gain_to_db(levels.peak);
    let rms = gain_to_db(levels.rms);
    let (rect, _) = ui.allocate_exact_size(vec2(96.0, height), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_meter(ui, rect, peak, rms);
    }
    ui.add_space(2.0);
    ui.label(level_label(
        "PK ",
        peak,
        if peak >= 0.0 { WARNING } else { ACCENT },
    ));
    ui.label(level_label("RMS", rms, MUTED_TEXT));
}

fn paint_meter(ui: &Ui, rect: Rect, peak: f32, rms: f32) {
    let painter = ui.painter();
    let y = |db: f32| egui::remap_clamp(db, METER_FLOOR..=0.0, rect.bottom()..=rect.top());
    for tick in [0.0, -12.0, -24.0, -36.0, -48.0, -60.0] {
        painter.text(
            pos2(rect.left(), y(tick)),
            egui::Align2::LEFT_CENTER,
            format!("{tick:.0}"),
            egui::FontId::monospace(9.0),
            MUTED_TEXT,
        );
        painter.hline(
            rect.left() + 22.0..=rect.left() + 37.0,
            y(tick),
            Stroke::new(1.0_f32, BORDER),
        );
    }

    for (x, value) in [(rect.left() + 40.0, peak), (rect.left() + 66.0, rms)] {
        let width = 18.0;
        painter.rect_filled(
            Rect::from_min_max(pos2(x, rect.top()), pos2(x + width, rect.bottom())),
            2,
            BACKGROUND,
        );
        for (low, high, color) in [
            (METER_FLOOR, -12.0, Color32::from_rgb(60, 196, 147)),
            (-12.0, -3.0, Color32::from_rgb(245, 191, 97)),
            (-3.0, 0.0, WARNING),
        ] {
            let top = value.min(high);
            if top > low {
                painter.rect_filled(
                    Rect::from_min_max(pos2(x, y(top)), pos2(x + width, y(low))),
                    0,
                    color,
                );
            }
        }
    }
}

fn level_label(label: &str, db: f32, color: Color32) -> RichText {
    let value = if db.is_finite() {
        format!("{db:.1}")
    } else {
        "-inf".into()
    };
    RichText::new(format!("{label} {value}"))
        .monospace()
        .small()
        .color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_channel_strips_fit_in_a_single_row() {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(880.0, 580.0))),
            ..Default::default()
        };
        let _ = context.run_ui(input, |ui| {
            egui::ScrollArea::both().show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for index in 0..3 {
                        let rect = ui
                            .push_id(index, |ui| {
                                let mut config =
                                    ChannelConfig::new("Reference tone", Signal::Sine440);
                                channel_strip(
                                    ui,
                                    &mut config,
                                    &ChannelAudio::default(),
                                    index,
                                    3,
                                    InputOptions::Demo(&Signal::ALL),
                                    true,
                                )
                                .response
                                .rect
                            })
                            .inner;
                        assert!(rect.width() <= STRIP_WIDTH + 36.0, "{rect:?}");
                        assert!(rect.right() < 880.0, "{rect:?}");
                    }
                });
            });
        });
    }
}
