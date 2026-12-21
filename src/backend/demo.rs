use std::f32::consts::TAU;

use crate::mixer::Signal;

use super::AudioInput;

pub struct DemoInput {
    pub signal: Signal,
    sample_rate: f32,
    phase: f32,
    noise: u32,
}

impl DemoInput {
    pub fn new(sample_rate: u32, seed: u32) -> Self {
        Self {
            signal: Signal::default(),
            sample_rate: sample_rate as f32,
            phase: 0.0,
            noise: seed.max(1),
        }
    }

    fn sine(&mut self, frequency: f32, samples: &mut [f32]) {
        let step = TAU * frequency / self.sample_rate;
        for sample in samples {
            *sample = self.phase.sin() * 0.25;
            self.phase += step;
            if self.phase >= TAU {
                self.phase -= TAU;
            }
        }
    }
}

impl AudioInput for DemoInput {
    fn read_block(&mut self, samples: &mut [f32]) {
        match self.signal {
            Signal::Sine440 => self.sine(440.0, samples),
            Signal::Sine110 => self.sine(110.0, samples),
            Signal::WhiteNoise => {
                for sample in samples {
                    self.noise ^= self.noise << 13;
                    self.noise ^= self.noise >> 17;
                    self.noise ^= self.noise << 5;
                    let unit = (self.noise >> 8) as f32 / 16_777_216.0;
                    *sample = (2.0 * unit - 1.0) * 0.16;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_noise_is_deterministic_nonconstant_and_bounded() {
        let mut input = DemoInput::new(48_000, 12345);
        input.signal = Signal::WhiteNoise;
        let mut first = [0.0; 480];
        let mut second = [0.0; 480];
        input.read_block(&mut first);
        input.read_block(&mut second);
        assert_ne!(first, second);
        assert!(first.iter().all(|sample| sample.abs() <= 0.16));
        let mut replay = DemoInput::new(48_000, 12345);
        replay.signal = Signal::WhiteNoise;
        replay.read_block(&mut second);
        assert_eq!(first, second);
    }
}
