use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    backend::{AudioInput, demo::DemoInput},
    dsp::{
        Gain, Levels, Meter, db_to_gain,
        rack::{Processor, RackControls, RackSettings},
    },
    mixer::{ChannelConfig, MAX_CHANNELS, Signal},
};

pub const SAMPLE_RATE: u32 = 48_000;
const BLOCK_INTERVAL: Duration = Duration::from_millis(10);
const BLOCK_SIZE: usize = SAMPLE_RATE as usize / 100;

#[derive(Default)]
pub struct ChannelAudio {
    gain: AtomicU32,
    muted: AtomicBool,
    signal: AtomicUsize,
    levels: AtomicU64,
    rack: RackControls,
}

impl ChannelAudio {
    pub fn set_controls(&self, config: &ChannelConfig) {
        self.gain
            .store(db_to_gain(config.gain_db).to_bits(), Relaxed);
        self.muted.store(config.muted, Relaxed);
        self.signal.store(config.signal as usize, Relaxed);
    }

    pub fn set_rack(&self, rack: &RackSettings) {
        self.rack.publish(rack);
    }

    pub fn levels(&self) -> Levels {
        let bits = self.levels.load(Relaxed);
        Levels {
            peak: f32::from_bits((bits >> 32) as u32),
            rms: f32::from_bits(bits as u32),
        }
    }

    pub fn publish_levels(&self, levels: Levels) {
        // Publish both measurements from the same block in a single atomic store.
        let bits = u64::from(levels.peak.to_bits()) << 32 | u64::from(levels.rms.to_bits());
        self.levels.store(bits, Relaxed);
    }
}

pub struct ChannelProcessor {
    rack: Processor,
    settings: RackSettings,
    revision: u64,
    rate: u32,
    gain: Gain,
    mute: Gain,
}

impl ChannelProcessor {
    pub fn new() -> Self {
        Self {
            rack: Processor::new(SAMPLE_RATE),
            settings: RackSettings::default(),
            revision: 0,
            rate: 0,
            gain: Gain::new(SAMPLE_RATE),
            mute: Gain::with_initial(SAMPLE_RATE, 1.),
        }
    }

    pub fn prepare(&mut self, controls: &ChannelAudio, rate: u32) {
        let mute = f32::from(u8::from(!controls.muted.load(Relaxed)));
        if self.rate == 0 {
            self.mute = Gain::with_initial(rate, mute);
        }
        self.gain
            .set_target(f32::from_bits(controls.gain.load(Relaxed)));
        self.mute.set_target(mute);
        let changed = controls.rack.read(&mut self.revision);
        if let Some(settings) = changed {
            self.settings = settings;
        }
        if rate != self.rate || changed.is_some() {
            self.rate = rate;
            self.gain.set_sample_rate(rate);
            self.mute.set_sample_rate(rate);
            self.rack.update(&self.settings, rate);
        }
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        let filtered = self.rack.apply(sample);
        let amplified = self.gain.apply(filtered);
        self.mute.apply(self.rack.limit(amplified))
    }
}

struct Track<I> {
    controls: Arc<ChannelAudio>,
    input: I,
    processor: ChannelProcessor,
}

impl<I: AudioInput> Track<I> {
    fn process(&mut self, samples: &mut [f32]) {
        self.input.read_block(samples);
        self.processor.prepare(&self.controls, SAMPLE_RATE);
        let mut meter = Meter::default();
        for sample in samples.iter_mut() {
            *sample = self.processor.apply(*sample);
            meter.push(*sample);
        }
        self.controls.publish_levels(meter.levels(samples.len()));
    }
}

#[derive(Default)]
struct Shared {
    shutdown: AtomicBool,
    pending: Mutex<Option<Vec<Arc<ChannelAudio>>>>,
}

pub struct Engine {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start() -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("demo-audio".into())
            .spawn(move || run_demo(&worker_shared))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn set_channels(&self, channels: Vec<Arc<ChannelAudio>>) {
        *self.shared.pending.lock().expect("channel list lock") = Some(channels);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn run_demo(shared: &Shared) {
    let mut tracks: Vec<Track<DemoInput>> = Vec::with_capacity(MAX_CHANNELS);
    let mut samples = [0.0; BLOCK_SIZE];
    let mut seed = 0x9E37_79B9_u32;
    let mut deadline = Instant::now();

    while !shared.shutdown.load(Relaxed) {
        // Apply topology changes between blocks. The sample loop uses only local state and atomics.
        let pending = shared
            .pending
            .try_lock()
            .ok()
            .and_then(|mut list| list.take());
        if let Some(channels) = pending {
            tracks.retain(|track| {
                channels
                    .iter()
                    .any(|channel| Arc::ptr_eq(channel, &track.controls))
            });
            for controls in channels {
                if !tracks
                    .iter()
                    .any(|track| Arc::ptr_eq(&track.controls, &controls))
                {
                    tracks.push(Track {
                        controls,
                        input: DemoInput::new(SAMPLE_RATE, seed),
                        processor: ChannelProcessor::new(),
                    });
                    seed = seed.wrapping_add(0x9E37_79B9);
                }
            }
        }
        for track in &mut tracks {
            track.input.signal = Signal::ALL[track.controls.signal.load(Relaxed)];
            track.process(&mut samples);
        }

        deadline += BLOCK_INTERVAL;
        let now = Instant::now();
        if deadline <= now {
            // Resume normal pacing after a late block instead of spinning to catch up.
            deadline = now + BLOCK_INTERVAL;
        }
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if shared.shutdown.load(Relaxed) {
                return;
            }
            thread::park_timeout(remaining);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_samples_reach_post_gain_meters_and_mute() {
        let mut config = ChannelConfig::new("Tone", Signal::Sine440);
        let controls = Arc::new(ChannelAudio::default());
        controls.set_controls(&config);
        let mut track = Track {
            controls: controls.clone(),
            input: DemoInput::new(SAMPLE_RATE, 1),
            processor: ChannelProcessor::new(),
        };
        let mut block = [0.0; BLOCK_SIZE];
        track.process(&mut block);
        track.process(&mut block);
        let levels = controls.levels();
        assert!((levels.peak - 0.25).abs() < 0.001);
        assert!((levels.rms - 0.25 / 2.0_f32.sqrt()).abs() < 0.01);
        config.muted = true;
        controls.set_controls(&config);
        track.process(&mut block);
        track.process(&mut block);
        assert_eq!(controls.levels(), Levels::default());
    }

    #[test]
    fn worker_processes_channels_added_after_startup() {
        let engine = Engine::start().unwrap();
        let channel = Arc::new(ChannelAudio::default());
        channel.set_controls(&ChannelConfig::new("Live tone", Signal::Sine110));
        engine.set_channels(vec![Arc::clone(&channel)]);

        let deadline = Instant::now() + Duration::from_secs(3);
        while channel.levels().peak < 0.24 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!((channel.levels().peak - 0.25).abs() < 0.01);
    }

    #[test]
    fn rack_updates_only_its_channel_and_limits_after_the_fader() {
        use crate::dsp::rack::Effect;

        let plain = ChannelAudio::default();
        let limited = ChannelAudio::default();
        let mut config = ChannelConfig::new("Tone", Signal::Sine440);
        config.gain_db = 18.;
        plain.set_controls(&config);
        limited.set_controls(&config);
        let stage = config.rack.stage_mut(Effect::Limiter);
        stage.enabled = true;
        stage.values[0] = -6.0206;
        limited.set_rack(&config.rack);
        let mut wet = ChannelProcessor::new();
        let mut dry = ChannelProcessor::new();
        wet.prepare(&limited, SAMPLE_RATE);
        dry.prepare(&plain, SAMPLE_RATE);
        for _ in 0..960 {
            wet.apply(0.25);
            dry.apply(0.25);
        }
        assert!(dry.apply(0.25) > 1.9);
        assert!((wet.apply(0.25) - 0.5).abs() < 0.001);

        config.rack.bypass = true;
        limited.set_rack(&config.rack);
        wet.prepare(&limited, SAMPLE_RATE);
        for _ in 0..240 {
            wet.apply(0.25);
        }
        assert_eq!(wet.apply(0.25), dry.apply(0.25));
    }

    #[test]
    fn saved_mute_is_silent_from_the_first_sample() {
        let controls = ChannelAudio::default();
        let mut config = ChannelConfig::new("Muted", Signal::Sine440);
        config.muted = true;
        controls.set_controls(&config);
        let mut processor = ChannelProcessor::new();
        processor.prepare(&controls, SAMPLE_RATE);
        assert!((0..480).all(|_| processor.apply(0.25) == 0.));
    }
}
