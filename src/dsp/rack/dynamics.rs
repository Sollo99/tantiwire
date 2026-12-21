use super::{Ramp, Stage, clean, mix};
use crate::dsp::db_to_gain;

pub(super) fn coefficient(ms: f32, rate: u32) -> f32 {
    (-1000. / (ms * rate as f32)).exp()
}

pub(super) fn follow(current: f32, target: f32, coefficient: f32) -> f32 {
    clean(target + coefficient * (current - target))
}

pub(super) struct Gate {
    wet: Ramp,
    threshold: Ramp,
    floor: Ramp,
    detector: f32,
    gain: f32,
    hold_left: usize,
    hold: usize,
    attack: f32,
    release: f32,
    detection: f32,
}

impl Gate {
    pub fn new() -> Self {
        Self {
            wet: Ramp::new(0.),
            threshold: Ramp::new(db_to_gain(-40.)),
            floor: Ramp::new(db_to_gain(-20.)),
            detector: 0.,
            gain: 1.,
            hold_left: 0,
            hold: 0,
            attack: 0.,
            release: 0.,
            detection: 0.,
        }
    }

    pub fn update(&mut self, stage: Stage, rate: u32, frames: usize) {
        let [threshold, attack, hold, release, floor, detection] = stage.values;
        if self.wet.settled_at(0.) && stage.enabled {
            self.detector = 0.;
            self.hold_left = 0;
            self.gain = db_to_gain(floor);
        }
        self.wet.set(f32::from(u8::from(stage.enabled)), frames);
        self.threshold.set(db_to_gain(threshold), frames);
        self.floor.set(db_to_gain(floor), frames);
        self.attack = coefficient(attack, rate);
        self.release = coefficient(release, rate);
        self.detection = coefficient(detection, rate);
        self.hold = (hold * rate as f32 / 1000.).round() as usize;
        self.hold_left = self.hold_left.min(self.hold);
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        if self.wet.settled_at(0.) {
            return sample;
        }
        self.detector = follow(self.detector, sample.abs(), self.detection);
        let floor = self.floor.next();
        let open = self.detector >= self.threshold.next();
        let hold = self.hold_left != 0;
        self.hold_left = if open {
            self.hold
        } else {
            self.hold_left.saturating_sub(1)
        };
        let (target, coefficient) = if open || hold {
            (1., self.attack)
        } else {
            (floor, self.release)
        };
        self.gain = follow(self.gain, target, coefficient);
        sample * mix(1., self.gain, self.wet.next())
    }
}

pub(super) struct Compressor {
    wet: Ramp,
    threshold: Ramp,
    exponent: Ramp,
    makeup: Ramp,
    detector: f32,
    gain: f32,
    attack: f32,
    release: f32,
    detection: f32,
}

impl Compressor {
    pub fn new() -> Self {
        Self {
            wet: Ramp::new(0.),
            threshold: Ramp::new(db_to_gain(-18.)),
            exponent: Ramp::new(1. - 1. / 3.),
            makeup: Ramp::new(1.),
            detector: 0.,
            gain: 1.,
            attack: 0.,
            release: 0.,
            detection: 0.,
        }
    }

    pub fn update(&mut self, stage: Stage, rate: u32, frames: usize) {
        let [threshold, ratio, attack, release, makeup, detection] = stage.values;
        if self.wet.settled_at(0.) && stage.enabled {
            self.detector = 0.;
            self.gain = 1.;
        }
        self.wet.set(f32::from(u8::from(stage.enabled)), frames);
        self.threshold.set(db_to_gain(threshold), frames);
        self.exponent.set(1. - 1. / ratio, frames);
        self.makeup.set(db_to_gain(makeup), frames);
        self.attack = coefficient(attack, rate);
        self.release = coefficient(release, rate);
        self.detection = coefficient(detection, rate);
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        if self.wet.settled_at(0.) {
            return sample;
        }
        self.detector = follow(self.detector, sample.abs(), self.detection);
        let threshold = self.threshold.next();
        let exponent = self.exponent.next();
        let target = if self.detector > threshold {
            (threshold / self.detector).powf(exponent)
        } else {
            1.
        };
        let coefficient = if target < self.gain {
            self.attack
        } else {
            self.release
        };
        self.gain = follow(self.gain, target, coefficient);
        sample * mix(1., self.gain * self.makeup.next(), self.wet.next())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{gain_to_db, rack::Effect};

    #[test]
    fn gate_attacks_holds_and_releases_to_the_configured_floor() {
        let mut stage = Stage::new(Effect::Gate);
        stage.enabled = true;
        let mut gate = Gate::new();
        gate.update(stage, 48_000, 1);
        assert!(gate.apply(0.1) < 0.02);
        for _ in 0..1_000 {
            gate.apply(0.1);
        }
        assert!(gate.apply(0.1) > 0.099);
        for _ in 0..2_400 {
            assert!(gate.apply(0.001) > 0.00099);
        }
        for _ in 0..65_000 {
            gate.apply(0.001);
        }
        assert!((gate.apply(0.001) - 0.0001).abs() < 0.000001);
    }

    #[test]
    fn compressor_reduces_twelve_db_above_threshold_to_four_db() {
        let mut stage = Stage::new(Effect::Compressor);
        stage.enabled = true;
        stage.values[4] = 0.;
        let mut compressor = Compressor::new();
        compressor.update(stage, 48_000, 1);
        assert!(compressor.apply(db_to_gain(-6.)) > 0.49);
        for _ in 0..48_000 {
            compressor.apply(db_to_gain(-6.));
        }
        assert!((gain_to_db(compressor.apply(db_to_gain(-6.))) + 14.).abs() < 0.01);
        let first_release = compressor.apply(0.01);
        for _ in 0..48_000 {
            compressor.apply(0.01);
        }
        assert!(first_release < 0.007);
        assert!(compressor.apply(0.01) > 0.0099);
    }
}
