mod dynamics;
mod filter;
mod limiter;
mod settings;

pub use filter::{FILTERS, Response, max_frequency};
pub use limiter::lookahead_samples;
#[cfg(test)]
pub use settings::EFFECTS;
pub use settings::{Effect, RackControls, RackSettings, Stage};

use dynamics::{Compressor, Gate};
use filter::FilterStage;
use limiter::Limiter;
use settings::ORDER;

pub const MAX_LATENCY_FRAMES: usize = limiter::RING - 1;

struct Ramp {
    value: f32,
    target: f32,
    step: f32,
    remaining: usize,
}

impl Ramp {
    const fn new(value: f32) -> Self {
        Self {
            value,
            target: value,
            step: 0.,
            remaining: 0,
        }
    }

    fn set(&mut self, target: f32, frames: usize) {
        if target != self.target {
            self.target = target;
            if target == self.value {
                self.remaining = 0;
            } else {
                self.remaining = frames.max(1);
                self.step = (target - self.value) / self.remaining as f32;
            }
        }
    }

    fn next(&mut self) -> f32 {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.value = if self.remaining == 0 {
                self.target
            } else {
                self.value + self.step
            };
        }
        self.value
    }

    fn settled_at(&self, target: f32) -> bool {
        self.remaining == 0 && self.value == target
    }
}

fn clean(value: f32) -> f32 {
    if value.is_normal() { value } else { 0. }
}

fn mix(dry: f32, wet: f32, amount: f32) -> f32 {
    dry * (1. - amount) + wet * amount
}

pub struct Processor {
    filters: [FilterStage; 3],
    gate: Gate,
    compressor: Compressor,
    limiter: Limiter,
    order: [Effect; ORDER.len()],
    target_order: [Effect; ORDER.len()],
    wet: Ramp,
    bypass: bool,
    ramp_frames: usize,
}

impl Processor {
    pub fn new(rate: u32) -> Self {
        Self {
            filters: FILTERS.map(|effect| FilterStage::new(effect, rate)),
            gate: Gate::new(),
            compressor: Compressor::new(),
            limiter: Limiter::new(),
            order: ORDER,
            target_order: ORDER,
            wet: Ramp::new(1.),
            bypass: false,
            ramp_frames: (rate as usize / 200).max(1),
        }
    }

    pub fn update(&mut self, rack: &RackSettings, rate: u32) {
        self.ramp_frames = (rate as usize / 200).max(1);
        self.bypass = rack.bypass;
        self.target_order = rack.order;
        self.update_mix();
        for (filter, effect) in self.filters.iter_mut().zip(FILTERS) {
            filter.update(effect, *rack.stage(effect), rate, self.ramp_frames);
        }
        self.gate
            .update(*rack.stage(Effect::Gate), rate, self.ramp_frames);
        self.compressor
            .update(*rack.stage(Effect::Compressor), rate, self.ramp_frames);
        let mut limiter = *rack.stage(Effect::Limiter);
        limiter.enabled &= !rack.bypass;
        self.limiter.update(limiter, rate, self.ramp_frames);
    }

    fn update_mix(&mut self) {
        // Reordering at zero wet gain avoids discontinuities between different signal paths.
        if self.wet.settled_at(0.) {
            self.order = self.target_order;
        }
        self.wet.set(
            f32::from(u8::from(!self.bypass && self.order == self.target_order)),
            self.ramp_frames,
        );
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        let input = clean(sample);
        if self.wet.settled_at(0.) {
            if self.order != self.target_order {
                self.update_mix();
            }
            if self.wet.settled_at(0.) {
                return input;
            }
        }
        let mut processed = input;
        for effect in self.order {
            processed = match effect {
                Effect::HighPass | Effect::LowPass | Effect::Bell => {
                    self.filters[effect as usize].apply(processed)
                }
                Effect::Gate => self.gate.apply(processed),
                Effect::Compressor => self.compressor.apply(processed),
                Effect::Limiter => processed, // Preset validation keeps the limiter last.
            };
        }
        clean(mix(input, processed, self.wet.next()))
    }

    pub fn limit(&mut self, sample: f32) -> f32 {
        self.limiter.apply(sample)
    }
}
