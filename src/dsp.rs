pub mod rack;
pub mod spectrum;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levels {
    pub peak: f32,
    pub rms: f32,
}

#[derive(Default)]
pub struct Meter {
    peak: f32,
    sum_squared: f64,
}

impl Meter {
    pub fn push(&mut self, sample: f32) {
        self.peak = self.peak.max(sample.abs());
        let sample = f64::from(sample);
        self.sum_squared += sample * sample;
    }

    pub fn levels(self, frames: usize) -> Levels {
        Levels {
            peak: self.peak,
            rms: (self.sum_squared / frames.max(1) as f64).sqrt() as f32,
        }
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

pub fn gain_to_db(gain: f32) -> f32 {
    20.0 * gain.log10()
}

pub struct Gain {
    current: f32,
    target: f32,
    step: f32,
    remaining: usize,
    ramp_samples: usize,
}

impl Gain {
    pub fn new(sample_rate: u32) -> Self {
        Self::with_initial(sample_rate, 0.0)
    }

    pub fn with_initial(sample_rate: u32, initial: f32) -> Self {
        Self {
            current: initial,
            target: initial,
            step: 0.0,
            remaining: 0,
            ramp_samples: (sample_rate as usize / 200).max(1),
        }
    }

    #[cfg(test)]
    fn process(&mut self, samples: &mut [f32], target: f32) -> Levels {
        self.set_target(target);
        let mut meter = Meter::default();
        for sample in samples.iter_mut() {
            *sample = self.apply(*sample);
            meter.push(*sample);
        }
        meter.levels(samples.len())
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let ramp_samples = (sample_rate as usize / 200).max(1);
        if ramp_samples != self.ramp_samples {
            self.ramp_samples = ramp_samples;
            if self.remaining != 0 {
                self.begin_ramp();
            }
        }
    }

    pub fn set_target(&mut self, target: f32) {
        if self.target != target {
            self.target = target;
            self.begin_ramp();
        }
    }

    fn begin_ramp(&mut self) {
        self.remaining = self.ramp_samples;
        self.step = (self.target - self.current) / self.remaining as f32;
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        let gain = self.next_gain();
        let output = if sample.is_normal() {
            sample * gain
        } else {
            0.0
        };
        if output.is_normal() { output } else { 0.0 }
    }

    pub fn next_gain(&mut self) -> f32 {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.current = if self.remaining == 0 {
                self.target
            } else {
                self.current + self.step
            };
        }
        self.current
    }

    pub fn is_silent(&self) -> bool {
        self.current == 0. && self.remaining == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_peak_and_rms_after_gain() {
        let mut gain = Gain::new(48_000);
        let target = db_to_gain(-6.0206);
        assert!((target - 0.5).abs() < 1e-6);
        assert!((gain_to_db(target) + 6.0206).abs() < 1e-5);
        gain.process(&mut [0.0; 240], target);
        let mut samples = [1.0, -1.0, 0.0, 0.0];
        let levels = gain.process(&mut samples, target);
        assert_eq!(samples, [0.5, -0.5, 0.0, 0.0]);
        assert_eq!(levels.peak, 0.5);
        assert!((levels.rms - 0.5 / 2.0_f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn mute_ramp_continues_across_blocks_and_reaches_silence() {
        let mut gain = Gain::new(48_000);
        gain.process(&mut [0.0; 240], 1.0);
        let mut first = [1.0; 120];
        let mut second = [1.0; 120];
        gain.process(&mut first, 0.0);
        gain.process(&mut second, 0.0);
        assert!(first[0] < 1.0 && first[0] > 0.99);
        assert!((first[119] - 0.5).abs() < 1e-5);
        assert!(second[0] < first[119]);
        assert_eq!(second[119], 0.0);
        assert_eq!(gain.process(&mut [1.0; 480], 0.0), Levels::default());
    }

    #[test]
    fn ignores_nonfinite_and_subnormal_input() {
        let mut gain = Gain::new(48_000);
        gain.process(&mut [0.0; 240], 1.0);
        let mut samples = [f32::NAN, f32::INFINITY, f32::from_bits(1)];
        assert_eq!(gain.process(&mut samples, 1.0), Levels::default());
        assert_eq!(samples, [0.0; 3]);
        assert_eq!(gain.process(&mut [], 1.0), Levels::default());
    }
}
