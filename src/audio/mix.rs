use std::sync::atomic::{
    AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

use crate::{
    dsp::{
        Gain, Levels, Meter, db_to_gain,
        rack::MAX_LATENCY_FRAMES,
        spectrum::{SpectrumInput, SpectrumTap, channel_tap},
    },
    mixer::{BUS_COUNT, MixerSettings},
};

pub struct MixerAudio {
    align: AtomicBool,
    bus_gain: [AtomicU32; BUS_COUNT],
    bus_levels: [AtomicU64; BUS_COUNT],
    format: AtomicU64,
    dsp_frames: AtomicUsize,
    graph_delay: AtomicI64,
    xruns: AtomicU64,
    pub spectrum: SpectrumInput,
}

#[derive(Clone, Copy)]
pub struct Timing {
    pub rate: u32,
    pub quantum: u32,
    pub dsp_frames: usize,
    pub graph_delay: Option<i64>,
    pub xruns: Option<u64>,
}

impl Default for MixerAudio {
    fn default() -> Self {
        let settings = MixerSettings::default();
        Self {
            align: AtomicBool::new(settings.align_latency),
            bus_gain: settings
                .bus_gain_db
                .map(|db| AtomicU32::new(db_to_gain(db).to_bits())),
            bus_levels: Default::default(),
            format: AtomicU64::new(0),
            dsp_frames: AtomicUsize::new(0),
            graph_delay: AtomicI64::new(i64::MIN),
            xruns: AtomicU64::new(u64::MAX),
            spectrum: SpectrumInput::default(),
        }
    }
}

impl MixerAudio {
    pub fn set_controls(&self, settings: MixerSettings) {
        self.align.store(settings.align_latency, Relaxed);
        for (gain, db) in self.bus_gain.iter().zip(settings.bus_gain_db) {
            gain.store(db_to_gain(db).to_bits(), Relaxed);
        }
    }

    pub fn aligned(&self) -> bool {
        self.align.load(Relaxed)
    }

    pub fn bus_levels(&self, bus: usize) -> Levels {
        super::unpack_levels(self.bus_levels[bus].load(Relaxed))
    }

    pub fn publish_timing(&self, timing: Timing) {
        self.dsp_frames.store(timing.dsp_frames, Relaxed);
        self.graph_delay
            .store(timing.graph_delay.unwrap_or(i64::MIN), Relaxed);
        self.xruns.store(timing.xruns.unwrap_or(u64::MAX), Relaxed);
        self.format.store(
            u64::from(timing.rate) << 32 | u64::from(timing.quantum),
            Release,
        );
    }

    pub fn timing(&self) -> Option<Timing> {
        let format = self.format.load(Acquire);
        if format == 0 {
            return None;
        }
        let delay = self.graph_delay.load(Relaxed);
        let xruns = self.xruns.load(Relaxed);
        Some(Timing {
            rate: (format >> 32) as u32,
            quantum: format as u32,
            dsp_frames: self.dsp_frames.load(Relaxed),
            graph_delay: (delay != i64::MIN).then_some(delay),
            xruns: (xruns != u64::MAX).then_some(xruns),
        })
    }

    pub fn clear(&self) {
        self.format.store(0, Release);
        for meter in &self.bus_levels {
            meter.store(0, Relaxed);
        }
        self.spectrum.clear();
    }
}

pub type StereoBuses = [[f32; 2]; BUS_COUNT];

#[derive(Default)]
pub struct MixFrame {
    pub buses: StereoBuses,
    sample: f32,
}

impl MixFrame {
    pub fn add_strip(
        &mut self,
        tap: u64,
        channel_id: u64,
        direct: f32,
        sends: Option<StereoBuses>,
    ) {
        if tap > BUS_COUNT as u64 && tap == channel_tap(channel_id) {
            self.sample = direct;
        }
        if let Some(sends) = sends {
            for (bus, send) in self.buses.iter_mut().zip(sends) {
                bus[0] += send[0];
                bus[1] += send[1];
            }
        }
    }
}

pub struct MixProcessor {
    gains: [Gain; BUS_COUNT],
    meters: [Meter; BUS_COUNT],
    spectrum: SpectrumTap,
    rate: u32,
}

impl MixProcessor {
    pub fn new() -> Self {
        Self {
            gains: std::array::from_fn(|_| Gain::new(super::SAMPLE_RATE)),
            meters: Default::default(),
            spectrum: SpectrumTap::default(),
            rate: super::SAMPLE_RATE,
        }
    }

    pub fn begin(&mut self, shared: &MixerAudio, rate: u32) -> u64 {
        self.meters = Default::default();
        for (gain, target) in self.gains.iter_mut().zip(&shared.bus_gain) {
            if self.rate != rate {
                gain.set_sample_rate(rate);
            }
            gain.set_target(f32::from_bits(target.load(Relaxed)));
        }
        self.rate = rate;
        self.spectrum.begin(&shared.spectrum, rate)
    }

    pub fn render_frame(
        &mut self,
        shared: &MixerAudio,
        tap: u64,
        mut frame: MixFrame,
    ) -> StereoBuses {
        for (i, stereo) in frame.buses.iter_mut().enumerate() {
            let gain = self.gains[i].next_gain();
            for sample in stereo.iter_mut() {
                *sample *= gain;
                if !sample.is_finite() {
                    *sample = 0.;
                }
                self.meters[i].push(*sample);
            }
        }
        if tap != 0 {
            let sample = if (1..=BUS_COUNT as u64).contains(&tap) {
                let [left, right] = frame.buses[tap as usize - 1];
                left * 0.5 + right * 0.5
            } else {
                frame.sample
            };
            self.spectrum.push(&shared.spectrum, sample);
        }
        frame.buses
    }

    pub fn finish(&mut self, shared: &MixerAudio, frames: usize) {
        for (meter, target) in self.meters.iter_mut().zip(&shared.bus_levels) {
            let levels = std::mem::take(meter).levels(frames * 2);
            target.store(super::pack_levels(levels), Relaxed);
        }
    }
}

const DELAY_SIZE: usize = MAX_LATENCY_FRAMES + 1;

pub(super) struct Delay {
    samples: Box<[f32; DELAY_SIZE]>,
    write: usize,
    current: usize,
    previous: usize,
    target: usize,
    remaining: usize,
    ramp: usize,
    initialized: bool,
}

impl Delay {
    pub fn new() -> Self {
        Self {
            samples: Box::new([0.; DELAY_SIZE]),
            write: 0,
            current: 0,
            previous: 0,
            target: 0,
            remaining: 0,
            ramp: 1,
            initialized: false,
        }
    }

    pub fn set(&mut self, frames: usize, rate: u32) {
        self.target = frames.min(MAX_LATENCY_FRAMES);
        self.ramp = (rate as usize / 200).max(1);
        if !self.initialized {
            self.initialized = true;
            self.current = self.target;
        }
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        self.samples[self.write] = sample;
        if self.current != self.target && self.remaining == 0 {
            self.previous = self.current;
            self.current = self.target;
            self.remaining = self.ramp;
        }
        let index = |tap| self.write.wrapping_sub(tap) & MAX_LATENCY_FRAMES;
        let mut output = self.samples[index(self.current)];
        if self.remaining != 0 {
            let mix = (self.remaining as f32 / self.ramp as f32).min(1.);
            output = self.samples[index(self.previous)] * mix + output * (1. - mix);
            self.remaining -= 1;
        }
        self.write = (self.write + 1) & MAX_LATENCY_FRAMES;
        output
    }
}
