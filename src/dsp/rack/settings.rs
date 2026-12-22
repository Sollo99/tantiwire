use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};

use serde::{Deserialize, Serialize};

pub const PARAM_COUNT: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum Effect {
    HighPass,
    LowPass,
    Bell,
    Gate,
    Compressor,
    Limiter,
}

pub const ORDER: [Effect; 5] = [
    Effect::HighPass,
    Effect::LowPass,
    Effect::Bell,
    Effect::Gate,
    Effect::Compressor,
];

pub const EFFECTS: [Effect; 6] = [
    Effect::HighPass,
    Effect::LowPass,
    Effect::Bell,
    Effect::Gate,
    Effect::Compressor,
    Effect::Limiter,
];

#[derive(Clone, Copy)]
pub struct Parameter {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

const fn param(
    name: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
    default: f32,
) -> Parameter {
    Parameter {
        name,
        unit,
        min,
        max,
        default,
    }
}

impl Effect {
    pub fn label(self) -> &'static str {
        match self {
            Self::HighPass => "High-pass",
            Self::LowPass => "Low-pass",
            Self::Bell => "Parametric EQ",
            Self::Gate => "Noise gate",
            Self::Compressor => "Compressor",
            Self::Limiter => "Lookahead limiter",
        }
    }

    pub fn parameters(self) -> &'static [Parameter] {
        const PARAMETERS: [&[Parameter]; EFFECTS.len()] = [
            &[
                param("Cutoff", "Hz", 20., 20_000., 80.),
                param("Slope", "dB/oct", 12., 24., 24.),
            ],
            &[
                param("Cutoff", "Hz", 20., 20_000., 12_000.),
                param("Slope", "dB/oct", 12., 24., 24.),
            ],
            &[
                param("Frequency", "Hz", 20., 20_000., 1000.),
                param("Gain", "dB", -18., 18., 0.),
                param("Q", "", 0.15, 12., 0.707),
            ],
            &[
                param("Threshold", "dBFS", -80., 0., -40.),
                param("Attack", "ms", 0.1, 100., 1.),
                param("Hold", "ms", 0., 500., 50.),
                param("Release", "ms", 1., 1000., 150.),
                param("Reduction", "dB", -80., 0., -20.),
                param("Detection", "ms", 0.1, 50., 5.),
            ],
            &[
                param("Threshold", "dBFS", -80., 0., -18.),
                param("Ratio", ":1", 1., 20., 3.),
                param("Attack", "ms", 0.1, 100., 15.),
                param("Release", "ms", 1., 1000., 100.),
                param("Makeup", "dB", 0., 24., 0.),
                param("Detection", "ms", 0.1, 50., 5.),
            ],
            &[
                param("Ceiling", "dBFS", -30., 0., -1.),
                param("Lookahead", "ms", 0.5, 10., 5.),
                param("Attack", "ms", 0.1, 10., 2.),
                param("Release", "ms", 1., 500., 10.),
            ],
        ];
        PARAMETERS[self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub enabled: bool,
    pub values: [f32; PARAM_COUNT],
}

impl Stage {
    pub fn new(effect: Effect) -> Self {
        let mut values = [0.; PARAM_COUNT];
        for (value, parameter) in values.iter_mut().zip(effect.parameters()) {
            *value = parameter.default;
        }
        Self {
            enabled: false,
            values,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RackSettings {
    pub bypass: bool,
    pub order: [Effect; ORDER.len()],
    // The fixed slot order is part of preset schema 3. Processing order is stored separately.
    stages: [Stage; EFFECTS.len()],
}

impl Default for RackSettings {
    fn default() -> Self {
        Self {
            bypass: false,
            order: ORDER,
            stages: EFFECTS.map(Stage::new),
        }
    }
}

impl RackSettings {
    pub fn stage(&self, effect: Effect) -> &Stage {
        &self.stages[effect as usize]
    }

    pub fn stage_mut(&mut self, effect: Effect) -> &mut Stage {
        &mut self.stages[effect as usize]
    }

    pub fn enabled_count(&self) -> usize {
        self.stages.iter().filter(|stage| stage.enabled).count()
    }

    pub fn latency_frames(&self, rate: u32) -> usize {
        let stage = self.stage(Effect::Limiter);
        if self.bypass || !stage.enabled {
            0
        } else {
            super::lookahead_samples(stage.values[1], rate)
        }
    }

    pub fn valid(&self) -> bool {
        ORDER.iter().all(|effect| self.order.contains(effect))
            && EFFECTS.iter().all(|&effect| {
                let values = self.stage(effect).values;
                let parameters = effect.parameters();
                values
                    .iter()
                    .zip(parameters)
                    .all(|(value, p)| (p.min..=p.max).contains(value))
                    && values[parameters.len()..].iter().all(|&value| value == 0.)
                    && (!matches!(effect, Effect::HighPass | Effect::LowPass)
                        || matches!(values[1], 12. | 24.))
            })
    }
}

pub struct RackControls {
    revision: AtomicU64,
    layout: AtomicU32,
    values: [[AtomicU32; PARAM_COUNT]; EFFECTS.len()],
}

impl Default for RackControls {
    fn default() -> Self {
        Self {
            revision: AtomicU64::new(0),
            layout: AtomicU32::new(0),
            values: Default::default(),
        }
    }
}

impl RackControls {
    // The GUI is the sole writer. An odd revision marks an update in progress.
    pub fn publish(&self, rack: &RackSettings) {
        self.revision.fetch_add(1, SeqCst);
        let mut layout = u32::from(rack.bypass);
        for (position, effect) in rack.order.iter().enumerate() {
            layout |= (*effect as u32) << (7 + 3 * position);
        }
        for (index, stage) in rack.stages.iter().enumerate() {
            layout |= u32::from(stage.enabled) << (1 + index);
            for (field, value) in self.values[index].iter().zip(stage.values) {
                field.store(value.to_bits(), SeqCst);
            }
        }
        self.layout.store(layout, SeqCst);
        self.revision.fetch_add(1, SeqCst);
    }

    pub fn read(&self, last: &mut u64) -> Option<RackSettings> {
        let before = self.revision.load(SeqCst);
        if before == *last || before & 1 != 0 {
            return None;
        }
        let layout = self.layout.load(SeqCst);
        let stages = std::array::from_fn(|index| Stage {
            enabled: layout & (1 << (1 + index)) != 0,
            values: std::array::from_fn(|field| {
                f32::from_bits(self.values[index][field].load(SeqCst))
            }),
        });
        // Take at most one snapshot per block. On collision the processor keeps the last one.
        if self.revision.load(SeqCst) != before {
            return None;
        }
        *last = before;
        Some(RackSettings {
            bypass: layout & 1 != 0,
            order: std::array::from_fn(|position| {
                EFFECTS[((layout >> (7 + 3 * position)) & 7) as usize]
            }),
            stages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_bypass_order_and_parameters_together() {
        let controls = RackControls::default();
        let mut last = 0;
        assert!(controls.read(&mut last).is_none());
        let mut settings = RackSettings {
            bypass: true,
            ..RackSettings::default()
        };
        settings.order.swap(0, 3);
        settings.stage_mut(Effect::Bell).enabled = true;
        settings.stage_mut(Effect::Bell).values[1] = 9.;
        controls.publish(&settings);
        assert_eq!(controls.read(&mut last), Some(settings));
        assert!(controls.read(&mut last).is_none());
    }
}
