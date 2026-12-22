use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering::SeqCst},
    },
};

use rustfft::{Fft, FftPlanner, num_complex::Complex32};

pub const WIDTH: usize = 2048;
pub const BINS: usize = WIDTH / 2 + 1;

// Zero is off, 1 and 2 are the bus taps, and channel taps use the channel ID plus 3.
pub fn channel_tap(id: u64) -> u64 {
    id + 3
}

pub struct SpectrumInput {
    selection: AtomicU64,
    revision: AtomicU64,
    tap: AtomicU64,
    rate: AtomicU32,
    samples: Box<[AtomicU32]>,
}

impl Default for SpectrumInput {
    fn default() -> Self {
        Self {
            selection: AtomicU64::new(0),
            revision: AtomicU64::new(0),
            tap: AtomicU64::new(0),
            rate: AtomicU32::new(0),
            samples: (0..WIDTH).map(|_| AtomicU32::new(0)).collect(),
        }
    }
}

impl SpectrumInput {
    pub fn select(&self, tap: u64) {
        self.selection.store(tap, SeqCst);
    }

    pub fn selection(&self) -> u64 {
        self.selection.load(SeqCst)
    }

    fn publish(&self, tap: u64, rate: u32, samples: &[f32; WIDTH]) {
        self.revision.fetch_add(1, SeqCst);
        self.tap.store(tap, SeqCst);
        self.rate.store(rate, SeqCst);
        for (dest, &sample) in self.samples.iter().zip(samples) {
            dest.store(sample.to_bits(), SeqCst);
        }
        self.revision.fetch_add(1, SeqCst);
    }

    pub fn clear(&self) {
        // Called by the owner when no producer is running.
        self.revision.fetch_add(1, SeqCst);
        self.rate.store(0, SeqCst);
        self.tap.store(0, SeqCst);
        self.revision.fetch_add(1, SeqCst);
    }
}

pub struct SpectrumTap {
    tap: u64,
    rate: u32,
    length: usize,
    samples: Box<[f32; WIDTH]>,
}

impl Default for SpectrumTap {
    fn default() -> Self {
        Self {
            tap: 0,
            rate: 0,
            length: 0,
            samples: Box::new([0.; WIDTH]),
        }
    }
}

impl SpectrumTap {
    pub fn begin(&mut self, input: &SpectrumInput, rate: u32) -> u64 {
        let tap = input.selection();
        if self.tap != tap || self.rate != rate {
            self.length = 0;
            self.tap = tap;
            self.rate = rate;
        }
        tap
    }

    pub fn push(&mut self, input: &SpectrumInput, sample: f32) {
        self.samples[self.length] = if sample.is_finite() { sample } else { 0. };
        self.length += 1;
        if self.length == WIDTH {
            input.publish(self.tap, self.rate, &self.samples);
            self.length = 0;
        }
    }
}

pub struct Analyzer {
    revision: u64,
    tap: u64,
    pub rate: u32,
    pub db: [f32; BINS],
    fft: Arc<dyn Fft<f32>>,
    window: Box<[f32]>,
    normalization: f32,
    data: Box<[Complex32]>,
    scratch: Box<[Complex32]>,
}

impl Analyzer {
    pub fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(WIDTH);
        let window: Box<[f32]> = (0..WIDTH)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / WIDTH as f32).cos())
            .collect();
        let normalization = 1. / window.iter().sum::<f32>();
        Self {
            revision: 0,
            tap: 0,
            rate: 0,
            db: [-100.; BINS],
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()].into_boxed_slice(),
            fft,
            window,
            normalization,
            data: vec![Complex32::default(); WIDTH].into_boxed_slice(),
        }
    }

    pub fn update(&mut self, input: &SpectrumInput, tap: u64) -> bool {
        let revision = input.revision.load(SeqCst);
        if revision & 1 != 0 || revision == self.revision {
            return self.rate != 0 && self.tap == tap;
        }
        let source = input.tap.load(SeqCst);
        let rate = input.rate.load(SeqCst);
        if source != tap || rate == 0 {
            return false;
        }
        for (i, bin) in self.data.iter_mut().enumerate() {
            *bin = Complex32::new(
                f32::from_bits(input.samples[i].load(SeqCst)) * self.window[i],
                0.,
            );
        }
        if input.revision.load(SeqCst) != revision {
            return false;
        }
        self.revision = revision;
        self.rate = rate;
        self.tap = tap;
        self.fft
            .process_with_scratch(&mut self.data, &mut self.scratch);
        for (i, db) in self.db.iter_mut().enumerate() {
            let weight = if i == 0 || i == BINS - 1 { 1. } else { 2. };
            let amplitude = self.data[i].norm() * self.normalization * weight;
            *db = 20. * amplitude.max(1e-5).log10();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hann_fft_reports_the_frequency_and_level_of_a_known_tone() {
        let input = SpectrumInput::default();
        let mut producer = SpectrumTap::default();
        let mut analyzer = Analyzer::new();
        let id = channel_tap(17);
        input.select(id);
        assert_eq!(producer.begin(&input, 48_000), id);
        assert!(!analyzer.update(&input, id));
        for i in 0..WIDTH {
            producer.push(&input, 0.5 * (TAU * 32. * i as f32 / WIDTH as f32).sin());
        }
        assert!(analyzer.update(&input, id));
        let peak = analyzer
            .db
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        assert_eq!(peak.0, 32);
        assert!((peak.1 + 6.0206).abs() < 0.001);
        assert!(!analyzer.update(&input, channel_tap(18)));
        input.clear();
        assert!(!analyzer.update(&input, id));
    }
}
