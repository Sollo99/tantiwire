use std::f32::consts::PI;

use super::{Effect, RackSettings, Ramp, Stage, clean, mix};

pub const FILTERS: [Effect; 3] = [Effect::HighPass, Effect::LowPass, Effect::Bell];

pub fn max_frequency(rate: u32) -> f32 {
    (rate as f32 * 0.48).clamp(21., 20_000.)
}

#[derive(Clone, Copy, PartialEq)]
struct Design {
    g: f32,
    damping: f32,
    band_mix: f32,
    a: [f32; 3],
    kind: Effect,
}

impl Design {
    fn new(kind: Effect, frequency: f32, q: f32, bell_gain: f32, rate: u32) -> Self {
        let g = (PI * frequency.clamp(20., max_frequency(rate)) / rate.max(100) as f32).tan();
        let damping = 1. / (q * bell_gain.sqrt());
        let a1 = 1. / (1. + g * (g + damping));
        let a2 = g * a1;
        Self {
            kind,
            g,
            damping,
            band_mix: damping * (bell_gain - 1.),
            a: [a1, a2, g * a2],
        }
    }

    fn magnitude_squared(self, warped_frequency: f32) -> f32 {
        let t = warped_frequency / self.g;
        let t_squared = t * t;
        let real = 1. - t_squared;
        let imaginary = t * self.damping;
        let denominator = real * real + imaginary * imaginary;
        let numerator = match self.kind {
            Effect::HighPass => t_squared * t_squared,
            Effect::LowPass => 1.,
            _ => real * real + (t * (self.damping + self.band_mix)).powi(2),
        };
        numerator / denominator
    }
}

fn design(effect: Effect, stage: Stage, rate: u32) -> (Design, Option<Design>) {
    let [freq, slope_or_gain, q, ..] = stage.values;
    match effect {
        Effect::Bell => (
            Design::new(
                effect,
                freq,
                q,
                super::super::db_to_gain(slope_or_gain),
                rate,
            ),
            None,
        ),
        _ if slope_or_gain == 24. => (
            Design::new(effect, freq, 0.541_196, 1., rate),
            Some(Design::new(effect, freq, 1.306_563, 1., rate)),
        ),
        _ => (
            Design::new(effect, freq, std::f32::consts::FRAC_1_SQRT_2, 1., rate),
            None,
        ),
    }
}

// A topology-preserving state-variable realization of the same second-order
// transfer functions keeps low cutoffs well behaved in f32.
#[derive(Clone, Copy, Default)]
struct State {
    integrator_1: f32,
    integrator_2: f32,
}

impl State {
    fn apply(&mut self, input: f32, design: Design) -> f32 {
        let [a1, a2, a3] = design.a;
        let residual = input - self.integrator_2;
        let band = a1 * self.integrator_1 + a2 * residual;
        let low = self.integrator_2 + a2 * self.integrator_1 + a3 * residual;
        self.integrator_1 = clean(2. * band - self.integrator_1);
        self.integrator_2 = clean(2. * low - self.integrator_2);
        clean(match design.kind {
            Effect::HighPass => input - design.damping * band - low,
            Effect::LowPass => low,
            _ => input + design.band_mix * band,
        })
    }
}

#[derive(Clone, Copy)]
struct FilterPair {
    design: (Design, Option<Design>),
    states: [State; 2],
}

impl FilterPair {
    fn apply(&mut self, sample: f32) -> f32 {
        let sample = self.states[0].apply(sample, self.design.0);
        if let Some(design) = self.design.1 {
            self.states[1].apply(sample, design)
        } else {
            sample
        }
    }
}

pub(super) struct FilterStage {
    current: FilterPair,
    previous: Option<FilterPair>,
    target: (Design, Option<Design>),
    fade: Ramp,
    wet: Ramp,
    ramp_frames: usize,
}

impl FilterStage {
    pub fn new(effect: Effect, rate: u32) -> Self {
        let design = design(effect, Stage::new(effect), rate);
        Self {
            current: FilterPair {
                design,
                states: Default::default(),
            },
            previous: None,
            target: design,
            fade: Ramp::new(1.),
            wet: Ramp::new(0.),
            ramp_frames: 1,
        }
    }

    pub fn update(&mut self, effect: Effect, stage: Stage, rate: u32, frames: usize) {
        self.target = design(effect, stage, rate);
        self.ramp_frames = frames;
        if self.wet.settled_at(0.) {
            self.current = FilterPair {
                design: self.target,
                states: Default::default(),
            };
            self.previous = None;
        }
        self.wet.set(f32::from(u8::from(stage.enabled)), frames);
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        if self.wet.settled_at(0.) {
            return sample;
        }
        if self.previous.is_none() && self.current.design != self.target {
            self.previous = Some(self.current);
            if self.current.design.1.is_none() {
                self.current.states[1] = State::default();
            }
            self.current.design = self.target;
            self.fade = Ramp::new(0.);
            self.fade.set(1., self.ramp_frames);
        }
        let filtered = self.current.apply(sample);
        let filtered = if let Some(previous) = &mut self.previous {
            let blended = mix(previous.apply(sample), filtered, self.fade.next());
            if self.fade.settled_at(1.) {
                self.previous = None;
            }
            blended
        } else {
            filtered
        };
        mix(sample, filtered, self.wet.next())
    }
}

pub struct Response {
    stages: [(Design, Option<Design>); 3],
    enabled: [bool; 3],
    rate: u32,
}

impl Response {
    pub fn new(rack: &RackSettings, rate: u32) -> Self {
        Self {
            stages: FILTERS.map(|effect| design(effect, *rack.stage(effect), rate)),
            enabled: FILTERS.map(|effect| !rack.bypass && rack.stage(effect).enabled),
            rate,
        }
    }

    pub fn db(&self, frequency: f32) -> f32 {
        let warped =
            (PI * frequency.min(max_frequency(self.rate)) / self.rate.max(100) as f32).tan();
        let mut response = 1.;
        for (&(first, second), enabled) in self.stages.iter().zip(self.enabled) {
            if enabled {
                response *= first.magnitude_squared(warped);
                if let Some(second) = second {
                    response *= second.magnitude_squared(warped);
                }
            }
        }
        10. * response.max(1e-12).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_sine_response_matches_the_graph() {
        let rate = 48_000;
        for (effect, frequencies) in [
            (Effect::HighPass, [20., 35., 200.]),
            (Effect::LowPass, [80., 250., 1000.]),
            (Effect::Bell, [100., 1000., 4000.]),
        ] {
            let mut rack = RackSettings::default();
            let stage = rack.stage_mut(effect);
            stage.enabled = true;
            match effect {
                Effect::HighPass => stage.values[0] = 35.,
                Effect::LowPass => stage.values[0] = 250.,
                _ => stage.values[1] = 12.,
            }
            let mut filter = FilterStage::new(effect, rate);
            filter.update(effect, *stage, rate, 240);
            let response = Response::new(&rack, rate);
            for frequency in frequencies {
                let mut in_power = 0.;
                let mut out_power = 0.;
                for frame in 0..rate {
                    let sample = (2. * PI * frequency * frame as f32 / rate as f32).sin();
                    let filtered = filter.apply(sample);
                    if frame >= rate / 2 {
                        in_power += sample * sample;
                        out_power += filtered * filtered;
                    }
                }
                let measured = 10. * (out_power / in_power).log10();
                assert!(
                    (response.db(frequency) - measured).abs() < 0.1,
                    "{effect:?} {frequency}: {measured}"
                );
            }
        }
    }

    #[test]
    fn fourth_order_filters_have_a_three_db_cutoff() {
        let mut rack = RackSettings::default();
        for (effect, cutoff) in [(Effect::HighPass, 35.), (Effect::LowPass, 250.)] {
            rack.stage_mut(effect).enabled = true;
            rack.stage_mut(effect).values[0] = cutoff;
            assert!((Response::new(&rack, 48_000).db(cutoff) + 3.0103).abs() < 0.01);
            rack.stage_mut(effect).enabled = false;
        }
    }

    #[test]
    fn extreme_eq_changes_remain_finite_across_sample_rates() {
        for rate in [8_000, 48_000, 192_000, 384_000] {
            let effect = Effect::Bell;
            let mut filter = FilterStage::new(effect, rate);
            let mut stage = Stage::new(effect);
            stage.enabled = true;
            let frames = rate as usize / 200;
            for frame in 0..16_000 {
                if frame % 64 == 0 {
                    stage.values = if frame % 128 == 0 {
                        [20., 18., 12., 0., 0., 0.]
                    } else {
                        [20_000., -18., 0.15, 0., 0., 0.]
                    };
                    filter.update(effect, stage, rate, frames);
                }
                let sample = (frame as f32 * 0.117).sin() * 0.25;
                let result = filter.apply(sample);
                assert!(
                    result.is_finite() && result.abs() < 8.,
                    "{rate} Hz, frame {frame}: {result}"
                );
            }
        }
    }
}
