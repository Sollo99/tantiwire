use super::{
    Ramp, Stage,
    dynamics::{coefficient, follow},
    mix,
};
use crate::dsp::db_to_gain;

// 4095 delay frames cover 10 ms at rates through 384 kHz.
pub(super) const RING: usize = 4096;
const MASK: usize = RING - 1;

pub fn lookahead_samples(ms: f32, rate: u32) -> usize {
    ((ms * rate as f32 / 1000.).round() as usize).clamp(1, MASK)
}

pub(super) struct Limiter {
    samples: Box<[f32]>,
    peaks: Box<[f32]>,
    write: usize,
    known: usize,
    delay: usize,
    previous_delay: usize,
    target_delay: usize,
    tap_mix: Ramp,
    wet: Ramp,
    ceiling: Ramp,
    ramp_frames: usize,
    gain: f32,
    attack: f32,
    release: f32,
}

impl Limiter {
    pub fn new() -> Self {
        Self {
            samples: vec![0.; RING].into_boxed_slice(),
            peaks: vec![0.; RING * 2].into_boxed_slice(),
            write: 0,
            known: 0,
            delay: 0,
            previous_delay: 0,
            target_delay: 0,
            tap_mix: Ramp::new(1.),
            wet: Ramp::new(0.),
            ceiling: Ramp::new(db_to_gain(-1.)),
            ramp_frames: 1,
            gain: 1.,
            attack: 0.,
            release: 0.,
        }
    }

    pub fn update(&mut self, stage: Stage, rate: u32, frames: usize) {
        let [ceiling, delay, attack, release, ..] = stage.values;
        self.target_delay = lookahead_samples(delay, rate);
        self.ramp_frames = frames;
        if self.wet.settled_at(0.) {
            self.delay = self.target_delay;
            self.previous_delay = self.delay;
            self.tap_mix = Ramp::new(1.);
            self.ceiling = Ramp::new(db_to_gain(ceiling));
        }
        self.wet.set(f32::from(u8::from(stage.enabled)), frames);
        self.ceiling.set(db_to_gain(ceiling), frames);
        self.attack = coefficient(attack, rate);
        self.release = coefficient(release, rate);
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        let index = self.write;
        self.samples[index] = sample;
        self.write = (index + 1) & MASK;
        if self.wet.settled_at(0.) {
            self.known = 0;
            self.gain = 1.;
            return sample;
        }
        if self.tap_mix.settled_at(1.) && self.delay != self.target_delay {
            self.previous_delay = self.delay;
            self.delay = self.target_delay;
            self.tap_mix = Ramp::new(0.);
            self.tap_mix.set(1., self.ramp_frames);
        }
        self.known = (self.known + 1).min(RING);
        self.insert_peak(index, sample.abs());
        let tap_mix = self.tap_mix.next();
        let span = if tap_mix == 1. {
            self.delay
        } else {
            self.delay.max(self.previous_delay)
        };
        let start = index.wrapping_sub(span.min(self.known - 1)) & MASK;
        let peak = if start <= index {
            self.range_peak(start, index + 1)
        } else {
            self.range_peak(start, RING)
                .max(self.range_peak(0, index + 1))
        };
        let ceiling = self.ceiling.next();
        let target = if peak > ceiling { ceiling / peak } else { 1. };
        let coefficient = if target < self.gain {
            self.attack
        } else {
            self.release
        };
        self.gain = follow(self.gain, target, coefficient);
        let delayed = self.samples[index.wrapping_sub(self.delay) & MASK];
        let delayed = if tap_mix == 1. {
            delayed
        } else {
            mix(
                self.samples[index.wrapping_sub(self.previous_delay) & MASK],
                delayed,
                tap_mix,
            )
        };
        // The final sample guard covers peaks whose onset is faster than the chosen attack.
        let limited = (delayed * self.gain).clamp(-ceiling, ceiling);
        mix(sample, limited, self.wet.next())
    }

    // The segment tree is preallocated and bounds both operations to log2(RING) steps.
    fn insert_peak(&mut self, index: usize, value: f32) {
        let mut node = RING + index;
        self.peaks[node] = value;
        while node > 1 {
            node /= 2;
            let peak = self.peaks[node * 2].max(self.peaks[node * 2 + 1]);
            if peak == self.peaks[node] {
                break;
            }
            self.peaks[node] = peak;
        }
    }

    fn range_peak(&self, start: usize, end: usize) -> f32 {
        let mut left = RING + start;
        let mut right = RING + end;
        let mut peak = 0.0_f32;
        while left < right {
            if left & 1 != 0 {
                peak = peak.max(self.peaks[left]);
                left += 1;
            }
            if right & 1 != 0 {
                right -= 1;
                peak = peak.max(self.peaks[right]);
            }
            left /= 2;
            right /= 2;
        }
        peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::rack::Effect;

    #[test]
    fn lookahead_delays_and_reduces_gain_before_a_peak_across_ring_wrap() {
        let mut limiter = Limiter::new();
        let mut stage = Stage::new(Effect::Limiter);
        stage.enabled = true;
        stage.values[0] = -6.0206;
        limiter.update(stage, 48_000, 1);
        let delay = lookahead_samples(5., 48_000);
        assert_eq!(delay, 240);
        let impulse = RING - 4;
        let mut before = 0.;
        for frame in 0..impulse + delay + 3 {
            let input = if frame == impulse { 2. } else { 0.1 };
            let output = limiter.apply(input);
            assert!(output.abs() <= 0.500_001);
            if frame < delay {
                assert_eq!(output, 0.);
            }
            if frame == impulse + delay - 1 {
                before = output;
            }
            if frame == impulse + delay {
                assert!((output - 0.5).abs() < 0.001);
            }
        }
        assert!(before < 0.035 && before > 0.023);
    }

    #[test]
    fn fully_bypassed_limiter_passes_the_current_sample_without_latency() {
        let mut limiter = Limiter::new();
        let mut stage = Stage::new(Effect::Limiter);
        stage.enabled = true;
        limiter.update(stage, 48_000, 1);
        limiter.apply(0.1);
        stage.enabled = false;
        limiter.update(stage, 48_000, 1);
        assert_eq!(limiter.apply(0.7), 0.7);
        assert_eq!(limiter.apply(-0.5), -0.5);
    }
}
