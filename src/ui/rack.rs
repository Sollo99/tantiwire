use eframe::egui::{
    self, Align2, Button, Color32, FontId, Rect, RichText, Sense, Shape, Slider, Stroke, Ui, pos2,
    vec2,
};

use crate::{
    audio::SAMPLE_RATE,
    dsp::rack::{Effect, FILTERS, RackSettings, Response, Stage, lookahead_samples, max_frequency},
};

use super::{ACCENT, BACKGROUND, MUTED_TEXT};

const MIN_DB: f32 = -36.;
const MAX_DB: f32 = 18.;
const MIN_HZ: f32 = 20.;
const FILTER_COLORS: [Color32; 3] = [
    ACCENT,
    Color32::from_rgb(249, 176, 98),
    Color32::from_rgb(142, 182, 255),
];

pub fn editor(
    ui: &mut Ui,
    rack: &mut RackSettings,
    selected: &mut Effect,
    active_rate: Option<u32>,
) {
    let rate = active_rate.unwrap_or(SAMPLE_RATE);
    ui.horizontal(|ui| {
        ui.checkbox(&mut rack.bypass, "Bypass rack");
        let limiter = rack.stage(Effect::Limiter);
        let frames = if limiter.enabled && !rack.bypass {
            lookahead_samples(limiter.values[1], rate)
        } else {
            0
        };
        ui.label(
            RichText::new(format!(
                "Lookahead {:.2} ms",
                1000. * frames as f32 / rate as f32
            ))
            .monospace()
            .color(MUTED_TEXT),
        )
        .on_hover_text(if active_rate.is_some() {
            format!("{frames} frames at {rate} Hz")
        } else {
            format!("Preview at {rate} Hz · graph rate unavailable")
        });
    });
    ui.add_space(8.);
    response_plot(ui, rack, selected, rate);
    ui.add_space(10.);
    ui.columns(2, |columns| {
        let order = rack.order;
        let mut swap = None;
        columns[0].vertical(|ui| {
            for (index, effect) in order.into_iter().enumerate() {
                if let Some(direction) =
                    effect_row(ui, rack, selected, effect, Some((index, order.len())))
                {
                    swap = Some((index, (index as isize + direction) as usize));
                }
            }
            effect_row(ui, rack, selected, Effect::Limiter, None);
        });
        if let Some((from, to)) = swap {
            rack.order.swap(from, to);
        }
        columns[1].vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(selected.label()).strong());
                if ui.small_button("Reset").clicked() {
                    let enabled = rack.stage(*selected).enabled;
                    *rack.stage_mut(*selected) = Stage {
                        enabled,
                        ..Stage::new(*selected)
                    };
                }
            });
            let stage = rack.stage_mut(*selected);
            for (index, parameter) in selected.parameters().iter().enumerate() {
                if index == 1 && matches!(selected, Effect::HighPass | Effect::LowPass) {
                    ui.horizontal(|ui| {
                        ui.label("Slope");
                        ui.selectable_value(&mut stage.values[index], 12., "12 dB/oct");
                        ui.selectable_value(&mut stage.values[index], 24., "24 dB/oct");
                    });
                    continue;
                }
                let label = ui.label(parameter.name);
                let suffix = if parameter.unit.is_empty() || parameter.unit == ":1" {
                    parameter.unit.to_owned()
                } else {
                    format!(" {}", parameter.unit)
                };
                ui.add(
                    Slider::new(&mut stage.values[index], parameter.min..=parameter.max)
                        .logarithmic(parameter.unit == "Hz" || parameter.name == "Q")
                        .max_decimals(if parameter.unit == "Hz" { 0 } else { 2 })
                        .suffix(suffix),
                )
                .labelled_by(label.id);
            }
            if *selected == Effect::Limiter {
                ui.label(
                    RichText::new("Sample-peak ceiling · final stage")
                        .small()
                        .color(MUTED_TEXT),
                );
            }
        });
    });
}

fn effect_row(
    ui: &mut Ui,
    rack: &mut RackSettings,
    selected: &mut Effect,
    effect: Effect,
    position: Option<(usize, usize)>,
) -> Option<isize> {
    ui.push_id(effect as usize, |ui| {
        ui.horizontal(|ui| {
            let toggle = ui
                .checkbox(&mut rack.stage_mut(effect).enabled, "")
                .on_hover_text(format!("Enable {}", effect.label()));
            let label = ui.selectable_value(selected, effect, effect.label());
            toggle.labelled_by(label.id);
            if let Some((index, count)) = position {
                if ui
                    .add_enabled(index > 0, Button::new("Up").small())
                    .on_hover_text("Move effect up")
                    .clicked()
                {
                    return Some(-1);
                }
                if ui
                    .add_enabled(index + 1 < count, Button::new("Down").small())
                    .on_hover_text("Move effect down")
                    .clicked()
                {
                    return Some(1);
                }
            }
            None
        })
        .inner
    })
    .inner
}

fn response_plot(ui: &mut Ui, rack: &mut RackSettings, selected: &mut Effect, rate: u32) {
    let width = ui.available_width();
    let (outer, _) = ui.allocate_exact_size(vec2(width, 173.), Sense::hover());
    let rect = Rect::from_min_max(outer.min + vec2(29., 7.), outer.max - vec2(8., 20.));
    let max_hz = max_frequency(rate);
    let log_span = (max_hz / MIN_HZ).ln();
    let x_for =
        |hz: f32| rect.left() + rect.width() * (hz.clamp(MIN_HZ, max_hz) / MIN_HZ).ln() / log_span;
    let hz_for =
        |x: f32| MIN_HZ * (log_span * ((x - rect.left()) / rect.width()).clamp(0., 1.)).exp();
    let y_for = |db: f32| egui::remap_clamp(db, MIN_DB..=MAX_DB, rect.bottom()..=rect.top());
    let db_for = |y: f32| egui::remap_clamp(y, rect.top()..=rect.bottom(), MAX_DB..=MIN_DB);
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 5, BACKGROUND);
    let thin = Stroke::new(1.0_f32, Color32::from_rgb(48, 60, 67));
    let zero = Stroke::new(1.0_f32, Color32::from_rgb(85, 105, 112));
    for db in [-36., -24., -12., 0., 12.] {
        let y = y_for(db);
        painter.hline(rect.x_range(), y, if db == 0. { zero } else { thin });
        painter.text(
            pos2(rect.left() - 4., y),
            Align2::RIGHT_CENTER,
            format!("{db:.0}"),
            FontId::monospace(9.),
            MUTED_TEXT,
        );
    }
    for (frequency, label) in [
        (20., "20"),
        (50., "50"),
        (100., "100"),
        (200., "200"),
        (500., "500"),
        (1000., "1k"),
        (2000., "2k"),
        (5000., "5k"),
        (10_000., "10k"),
        (20_000., "20k"),
    ] {
        if frequency <= max_hz {
            let x = x_for(frequency);
            painter.vline(x, rect.y_range(), thin);
            painter.text(
                pos2(x, rect.bottom() + 4.),
                Align2::CENTER_TOP,
                label,
                FontId::monospace(9.),
                MUTED_TEXT,
            );
        }
    }
    for effect in FILTERS {
        let stage = rack.stage_mut(effect);
        if !stage.enabled {
            continue;
        }
        let marker_db = if effect == Effect::Bell {
            stage.values[1]
        } else {
            -3.
        };
        let point = pos2(x_for(stage.values[0]), y_for(marker_db));
        let handle = ui.interact(
            Rect::from_center_size(point, vec2(20., 20.)),
            ui.id().with(("response", effect as u8)),
            Sense::click_and_drag(),
        );
        if (handle.dragged() || handle.clicked())
            && let Some(pointer) = handle.interact_pointer_pos()
        {
            *selected = effect;
            if handle.dragged() {
                stage.values[0] = hz_for(pointer.x).round().clamp(MIN_HZ, max_hz);
                if effect == Effect::Bell {
                    stage.values[1] = db_for(pointer.y).clamp(-18., 18.);
                }
            }
        }
        handle.on_hover_text(format!("{} · {:.0} Hz", effect.label(), stage.values[0]));
    }
    let response = Response::new(rack, rate);
    let points = (0..=180)
        .map(|i| {
            let x = rect.left() + rect.width() * i as f32 / 180.;
            pos2(x, y_for(response.db(hz_for(x))))
        })
        .collect();
    painter.add(Shape::line(
        points,
        Stroke::new(2.0_f32, if rack.bypass { MUTED_TEXT } else { ACCENT }),
    ));
    for (effect, color) in FILTERS.into_iter().zip(FILTER_COLORS) {
        let stage = rack.stage(effect);
        if stage.enabled {
            let db = if effect == Effect::Bell {
                stage.values[1]
            } else {
                -3.
            };
            let point = pos2(x_for(stage.values[0]), y_for(db));
            painter.circle_filled(
                point,
                if effect == *selected { 5.5 } else { 4.5 },
                if rack.bypass { MUTED_TEXT } else { color },
            );
        }
    }
}
