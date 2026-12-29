use eframe::egui::{
    self, Align2, Color32, FontId, RichText, Sense, Shape, Slider, Stroke, Ui, pos2, vec2,
};

use crate::{
    audio::{MixerAudio, Timing},
    dsp::{
        gain_to_db,
        spectrum::{Analyzer, WIDTH},
    },
    mixer::{BUS_NAMES, ChannelConfig, MAX_BUS_GAIN_DB, MIN_BUS_GAIN_DB, MixerSettings},
};

use super::{ACCENT, BACKGROUND, MUTED_TEXT, WARNING};

#[cfg(target_os = "linux")]
use crate::backend::pipewire::{RouteState, StereoSink};

pub fn bus_controls(
    ui: &mut Ui,
    mixer: &mut MixerSettings,
    audio: &MixerAudio,
    monitor_only: Option<usize>,
) {
    if monitor_only.is_none() {
        ui.checkbox(&mut mixer.align_latency, "Align channel latency")
            .on_hover_text("Delay shorter paths to match the longest active DSP path.");
    }
    ui.horizontal_wrapped(|ui| {
        for (index, name) in BUS_NAMES.into_iter().enumerate() {
            if monitor_only.is_some_and(|bus| bus != index) {
                continue;
            }
            ui.push_id(index, |ui| {
                let peak = gain_to_db(audio.bus_levels(index).peak);
                let color = if peak >= 0. { WARNING } else { ACCENT };
                let label = ui.label(RichText::new(name).strong());
                ui.add(
                    Slider::new(
                        &mut mixer.bus_gain_db[index],
                        MIN_BUS_GAIN_DB..=MAX_BUS_GAIN_DB,
                    )
                    .fixed_decimals(1)
                    .suffix(" dB"),
                )
                .labelled_by(label.id);
                let label = if peak.is_finite() {
                    format!("{peak:.1} dBFS")
                } else {
                    "-inf dBFS".into()
                };
                ui.label(RichText::new(label).monospace().color(color));
            });
        }
    });
}

pub fn monitor_row(ui: &mut Ui, config: &mut ChannelConfig, bus: usize) {
    let label = channel_name(ui, config);
    ui.checkbox(&mut config.sends[bus], "")
        .labelled_by(label)
        .on_hover_text(BUS_NAMES[bus]);
    ui.end_row();
}

pub fn route_row(ui: &mut Ui, config: &mut ChannelConfig, source: &str, index: usize) {
    ui.add_sized([160., 19.], egui::Label::new(source).truncate())
        .on_hover_text(source);
    channel_name(ui, config);
    ui.label(RichText::new(format!("Out {}", index + 1)).monospace());
    for (bus, send) in config.sends.iter_mut().enumerate() {
        ui.checkbox(send, "").on_hover_text(BUS_NAMES[bus]);
    }
    let pan = |value: f64, _: std::ops::RangeInclusive<usize>| {
        if value.abs() < 0.005 {
            "C".to_owned()
        } else {
            format!(
                "{:.0}{}",
                value.abs() * 100.,
                if value < 0. { "L" } else { "R" }
            )
        }
    };
    ui.add(
        Slider::new(&mut config.pan, -1.0..=1.0)
            .step_by(0.01)
            .custom_formatter(pan)
            .custom_parser(|value| {
                let value = value.trim().to_ascii_uppercase();
                if value == "C" {
                    return Some(0.);
                }
                let pan = if let Some(amount) = value.strip_suffix('L') {
                    -amount.trim().parse::<f64>().ok()? / 100.
                } else {
                    value.strip_suffix('R')?.trim().parse::<f64>().ok()? / 100.
                };
                pan.is_finite().then_some(pan.clamp(-1., 1.))
            }),
    )
    .on_hover_text("Stereo pan on both bus sends");
    ui.end_row();
}

fn channel_name(ui: &mut Ui, config: &ChannelConfig) -> egui::Id {
    let name = if config.name.is_empty() {
        "Untitled channel"
    } else {
        &config.name
    };
    ui.add_sized([125., 19.], egui::Label::new(name).truncate())
        .on_hover_text(name)
        .id
}

pub fn select_bus(ui: &mut Ui, bus: &mut usize) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt("monitor_bus")
        .selected_text(BUS_NAMES[*bus])
        .show_ui(ui, |ui| {
            for (index, name) in BUS_NAMES.into_iter().enumerate() {
                changed |= ui.selectable_value(bus, index, name).changed();
            }
        });
    changed
}

#[cfg(target_os = "linux")]
pub fn monitor(
    ui: &mut Ui,
    bus: &mut usize,
    sink: &mut Option<String>,
    choices: &[StereoSink],
    status: &RouteState,
) -> bool {
    let choice = sink
        .as_ref()
        .and_then(|id| choices.iter().find(|candidate| &candidate.name == id));
    let label = choice.map_or_else(
        || {
            if sink.is_some() {
                "Output unavailable"
            } else {
                "Monitoring off"
            }
        },
        |choice| choice.label.as_str(),
    );
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        changed |= select_bus(ui, bus);
        egui::ComboBox::from_id_salt("monitor_sink")
            .width(190.)
            .truncate()
            .selected_text(label)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(sink.is_none(), "Monitoring off")
                    .clicked()
                {
                    changed |= sink.take().is_some();
                }
                for choice in choices {
                    let selected = sink.as_ref() == Some(&choice.name);
                    if ui
                        .selectable_label(selected, &choice.label)
                        .on_hover_text(&choice.name)
                        .clicked()
                        && !selected
                    {
                        *sink = Some(choice.name.clone());
                        changed = true;
                    }
                }
            })
            .response
            .on_hover_text("Selecting a stereo output sends the chosen bus to that output.");
        if sink.is_some() {
            let (label, color) = match status {
                RouteState::Linked => ("Monitoring", ACCENT),
                RouteState::Paused => ("Monitor paused", MUTED_TEXT),
                RouteState::Missing => ("Stereo output unavailable", WARNING),
                RouteState::Failed(error) => {
                    ui.colored_label(WARNING, "Monitor route failed")
                        .on_hover_text(error);
                    return;
                }
                _ => ("Connecting", MUTED_TEXT),
            };
            ui.colored_label(color, label);
        }
    });
    changed
}

pub fn timing_labels(ui: &mut Ui, stats: Option<Timing>, demo: bool) {
    let Some(stats) = stats else {
        ui.label("Audio timing unavailable");
        return;
    };
    let ms = |frames: f64| 1000. * frames / f64::from(stats.rate);
    ui.label(RichText::new(format!("{:.1} kHz", f64::from(stats.rate) / 1000.)).monospace());
    ui.separator();
    ui.label(format!("Quantum {}", stats.quantum));
    ui.separator();
    ui.label(format!("DSP {:.2} ms", ms(stats.dsp_frames as f64)))
        .on_hover_text("Longest configured DSP path, including lookahead.");
    if !demo {
        ui.separator();
        let label = stats
            .graph_delay
            .map_or("Graph delay unavailable".into(), |frames| {
                format!("Graph {:.2} ms", ms(frames as f64))
            });
        ui.label(label).on_hover_text(
            "PipeWire driver clock delay. This is separate from end-to-end monitoring latency.",
        );
        ui.separator();
        ui.label(stats.xruns.map_or("XRUNs unavailable".into(), |xruns| {
            format!("XRUN recoveries {xruns}")
        }))
        .on_hover_text("Recovery transitions observed while this mixer node ran.");
    }
}

pub fn spectrum_view(
    ui: &mut Ui,
    analyzer: &mut Analyzer,
    input: &crate::dsp::spectrum::SpectrumInput,
    selected: u64,
) {
    if !analyzer.update(input, selected) {
        ui.label("Waiting for audio samples");
        return;
    }
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), 220.), Sense::hover());
    let rect = egui::Rect::from_min_max(outer.min + vec2(35., 12.), outer.max - vec2(12., 21.));
    let min_hz = 20.;
    let hz_per_bin = analyzer.rate as f32 / WIDTH as f32;
    let max_hz = (analyzer.rate as f32 * 0.5).min(20_000.).max(min_hz + 1.);
    let log_span = (max_hz / min_hz).ln();
    let x_at = |hz: f32| rect.left() + rect.width() * (hz / min_hz).ln() / log_span;
    let y_at = |db: f32| egui::remap_clamp(db, -96.0..=6., rect.bottom()..=rect.top());
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 5, BACKGROUND);
    let line = Stroke::new(1.0_f32, Color32::from_rgb(48, 60, 67));
    for db in [0., -24., -48., -72., -96.] {
        let y = y_at(db);
        painter.hline(rect.x_range(), y, line);
        painter.text(
            pos2(rect.left() - 4., y),
            Align2::RIGHT_CENTER,
            format!("{db:.0}"),
            FontId::monospace(10.),
            MUTED_TEXT,
        );
    }
    for (hz, label) in [
        (20., "20"),
        (50., "50"),
        (100., "100"),
        (250., "250"),
        (500., "500"),
        (1000., "1k"),
        (2500., "2.5k"),
        (5000., "5k"),
        (10_000., "10k"),
        (20_000., "20k"),
    ] {
        if hz <= max_hz {
            let x = x_at(hz);
            painter.vline(x, rect.y_range(), line);
            painter.text(
                pos2(x, rect.bottom() + 4.),
                Align2::CENTER_TOP,
                label,
                FontId::monospace(9.),
                MUTED_TEXT,
            );
        }
    }
    let points = analyzer
        .db
        .iter()
        .enumerate()
        .filter_map(|(bin, &db)| {
            let hz = bin as f32 * hz_per_bin;
            (hz >= min_hz && hz <= max_hz).then(|| pos2(x_at(hz), y_at(db)))
        })
        .collect::<Vec<_>>();
    if points.len() >= 2 {
        painter.add(Shape::line(points, Stroke::new(1.5_f32, ACCENT)));
    }
    if let Some((bin, &peak)) = analyzer
        .db
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|a, b| a.1.total_cmp(b.1))
        && peak > -96.
    {
        ui.label(format!(
            "Peak {:.0} Hz · {:.1} dBFS",
            bin as f32 * hz_per_bin,
            peak
        ));
    } else {
        ui.label("Silence");
    }
}
