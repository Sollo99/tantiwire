mod mix;

use std::{
    f32::consts::FRAC_PI_4,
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
    mixer::{BUS_COUNT, ChannelConfig, MAX_CHANNELS, Signal},
};

use mix::{Delay, StereoBuses};
pub use mix::{MixFrame, MixProcessor, MixerAudio, Timing};

pub const SAMPLE_RATE: u32 = 48_000;
const BLOCK_INTERVAL: Duration = Duration::from_millis(10);
const BLOCK_SIZE: usize = SAMPLE_RATE as usize / 100;
const MUTED: u32 = 1;
const SOLO: u32 = 1 << 1;
const INVERT: u32 = 1 << 2;
const FIRST_SEND: u32 = 1 << 3;

#[derive(Default)]
pub struct ChannelAudio {
    pub id: u64,
    gain: AtomicU32,
    routing: AtomicU32,
    pan: AtomicU32,
    signal: AtomicUsize,
    levels: AtomicU64,
    rack: RackControls,
}

impl ChannelAudio {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            ..Default::default()
        }
    }

    pub fn set_controls(&self, config: &ChannelConfig) {
        self.gain
            .store(db_to_gain(config.gain_db).to_bits(), Relaxed);
        let flags = (u32::from(config.muted) * MUTED)
            | (u32::from(config.solo) * SOLO)
            | (u32::from(config.invert_polarity) * INVERT)
            | (u32::from(config.sends[0]) * FIRST_SEND)
            | (u32::from(config.sends[1]) * (FIRST_SEND << 1));
        self.pan.store(config.pan.to_bits(), Relaxed);
        self.routing.store(flags, Relaxed);
        self.signal.store(config.signal as usize, Relaxed);
    }

    pub fn set_rack(&self, rack: &RackSettings) {
        self.rack.publish(rack);
    }

    pub fn levels(&self) -> Levels {
        unpack_levels(self.levels.load(Relaxed))
    }

    pub fn publish_levels(&self, levels: Levels) {
        // Publish both measurements from the same block in a single atomic store.
        self.levels.store(pack_levels(levels), Relaxed);
    }
}

fn pack_levels(levels: Levels) -> u64 {
    u64::from(levels.peak.to_bits()) << 32 | u64::from(levels.rms.to_bits())
}

fn unpack_levels(bits: u64) -> Levels {
    Levels {
        peak: f32::from_bits((bits >> 32) as u32),
        rms: f32::from_bits(bits as u32),
    }
}

#[derive(Default)]
pub struct StripTiming {
    pub solo: bool,
    pub latency: usize,
}

pub struct ChannelProcessor {
    rack: Processor,
    settings: RackSettings,
    revision: u64,
    rate: u32,
    gain: Gain,
    mute: Gain,
    polarity: Gain,
    delay: Delay,
    route: u32,
    pan: f32,
    balance: [f32; 2],
    sends: [[Gain; 2]; BUS_COUNT],
    mixing_sends: bool,
    initialized: bool,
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
            polarity: Gain::with_initial(SAMPLE_RATE, 1.),
            delay: Delay::new(),
            route: 0,
            pan: 0.,
            balance: [std::f32::consts::FRAC_1_SQRT_2; 2],
            sends: std::array::from_fn(|_| std::array::from_fn(|_| Gain::new(SAMPLE_RATE))),
            mixing_sends: false,
            initialized: false,
        }
    }

    pub fn prepare(&mut self, controls: &ChannelAudio, rate: u32) -> StripTiming {
        self.route = controls.routing.load(Relaxed);
        let pan = f32::from_bits(controls.pan.load(Relaxed));
        if pan != self.pan {
            let angle = (pan + 1.) * FRAC_PI_4;
            self.pan = pan;
            self.balance = [angle.cos().max(0.), angle.sin()];
        }
        let polarity = if self.route & INVERT == 0 { 1. } else { -1. };
        if !self.initialized {
            self.polarity = Gain::with_initial(rate, polarity);
        }
        self.polarity.set_target(polarity);
        self.gain
            .set_target(f32::from_bits(controls.gain.load(Relaxed)));
        let changed = controls.rack.read(&mut self.revision);
        if let Some(settings) = changed {
            self.settings = settings;
        }
        if rate != self.rate {
            self.gain.set_sample_rate(rate);
            self.mute.set_sample_rate(rate);
            self.polarity.set_sample_rate(rate);
            for send in self.sends.iter_mut().flatten() {
                send.set_sample_rate(rate);
            }
        }
        if rate != self.rate || changed.is_some() {
            self.rack.update(&self.settings, rate);
        }
        self.rate = rate;
        for (i, send) in self.sends.iter_mut().enumerate() {
            let enabled = self.route & (FIRST_SEND << i) != 0;
            for (gain, balance) in send.iter_mut().zip(self.balance) {
                gain.set_target(if enabled { balance } else { 0. });
            }
        }
        self.mixing_sends = self.sends.iter().flatten().any(|gain| !gain.is_silent());
        StripTiming {
            solo: self.route & SOLO != 0,
            latency: self.settings.latency_frames(rate),
        }
    }

    pub fn finish_prepare(&mut self, solo_active: bool, max_latency: usize) {
        let audible = self.route & MUTED == 0 && (!solo_active || self.route & SOLO != 0);
        let target = f32::from(u8::from(audible));
        if !self.initialized {
            self.mute = Gain::with_initial(self.rate, target);
            self.initialized = true;
        }
        self.mute.set_target(target);
        self.delay.set(
            max_latency.saturating_sub(self.settings.latency_frames(self.rate)),
            self.rate,
        );
    }

    pub fn apply(&mut self, sample: f32) -> f32 {
        let filtered = self.apply_rack(sample);
        self.apply_fader(filtered)
    }

    pub fn apply_rack(&mut self, sample: f32) -> f32 {
        self.rack.apply(self.polarity.apply(sample))
    }

    pub fn apply_fader(&mut self, filtered: f32) -> f32 {
        let amplified = self.gain.apply(filtered);
        self.mute
            .apply(self.delay.apply(self.rack.limit(amplified)))
    }

    #[cfg(target_os = "linux")]
    pub fn rack_bypassed(&self) -> bool {
        self.settings.bypass
    }

    pub fn sends(&mut self, sample: f32) -> Option<StereoBuses> {
        self.mixing_sends.then(|| {
            self.sends
                .each_mut()
                .map(|stereo| stereo.each_mut().map(|gain| sample * gain.next_gain()))
        })
    }
}

struct Track<I> {
    controls: Arc<ChannelAudio>,
    input: I,
    processor: ChannelProcessor,
    samples: Box<[f32; BLOCK_SIZE]>,
    meter: Meter,
}

#[cfg(test)]
impl<I: AudioInput> Track<I> {
    fn process(&mut self, samples: &mut [f32]) {
        self.input.read_block(samples);
        self.processor.prepare(&self.controls, SAMPLE_RATE);
        self.processor.finish_prepare(false, 0);
        let mut meter = Meter::default();
        for sample in samples.iter_mut() {
            *sample = self.processor.apply(*sample);
            meter.push(*sample);
        }
        self.controls.publish_levels(meter.levels(samples.len()));
    }
}

struct Shared {
    shutdown: AtomicBool,
    pending: Mutex<Option<Vec<Arc<ChannelAudio>>>>,
    mix: Arc<MixerAudio>,
}

pub struct Engine {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(mix: Arc<MixerAudio>) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            shutdown: AtomicBool::new(false),
            pending: Mutex::new(None),
            mix,
        });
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
    let mut mix = MixProcessor::new();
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
                        samples: Box::new([0.; BLOCK_SIZE]),
                        meter: Meter::default(),
                    });
                    seed = seed.wrapping_add(0x9E37_79B9);
                }
            }
        }
        if tracks.is_empty() {
            if shared.mix.timing().is_some() {
                shared.mix.clear();
            }
        } else {
            process_demo_block(&mut tracks, &mut mix, &shared.mix);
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

fn process_demo_block(
    tracks: &mut [Track<DemoInput>],
    mix: &mut MixProcessor,
    shared: &MixerAudio,
) {
    let mut any_solo = false;
    let mut max_latency = 0;
    for track in tracks.iter_mut() {
        track.input.signal = Signal::ALL[track.controls.signal.load(Relaxed)];
        track.input.read_block(track.samples.as_mut_slice());
        let timing = track.processor.prepare(&track.controls, SAMPLE_RATE);
        any_solo |= timing.solo;
        max_latency = max_latency.max(timing.latency);
    }
    let compensation = if shared.aligned() { max_latency } else { 0 };
    for track in tracks.iter_mut() {
        track.processor.finish_prepare(any_solo, compensation);
    }
    let tap = mix.begin(shared, SAMPLE_RATE);
    for index in 0..BLOCK_SIZE {
        let mut frame = MixFrame::default();
        for track in tracks.iter_mut() {
            let sample = track.processor.apply(track.samples[index]);
            track.meter.push(sample);
            frame.add_strip(
                tap,
                track.controls.id,
                sample,
                track.processor.sends(sample),
            );
        }
        mix.render_frame(shared, tap, frame);
    }
    for track in tracks {
        track
            .controls
            .publish_levels(std::mem::take(&mut track.meter).levels(BLOCK_SIZE));
    }
    mix.finish(shared, BLOCK_SIZE);
    shared.publish_timing(Timing {
        rate: SAMPLE_RATE,
        quantum: BLOCK_SIZE as u32,
        dsp_frames: max_latency,
        graph_delay: None,
        xruns: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::MixerSettings;

    #[test]
    #[ignore = "run in release mode to measure DSP block times"]
    fn benchmark_demo_blocks() {
        const BLOCKS: usize = 500;
        for count in [1, 8, MAX_CHANNELS] {
            let shared = MixerAudio::default();
            let mut mix = MixProcessor::new();
            let mut config = ChannelConfig::new("Test", Signal::WhiteNoise);
            config.sends = [true, true];
            for effect in crate::dsp::rack::EFFECTS {
                config.rack.stage_mut(effect).enabled = true;
            }
            let mut tracks: Vec<_> = (0..count)
                .map(|index| {
                    let controls = Arc::new(ChannelAudio::new(index as u64 + 1));
                    controls.set_controls(&config);
                    controls.set_rack(&config.rack);
                    Track {
                        controls,
                        input: DemoInput::new(SAMPLE_RATE, index as u32 + 1),
                        processor: ChannelProcessor::new(),
                        samples: Box::new([0.; BLOCK_SIZE]),
                        meter: Meter::default(),
                    }
                })
                .collect();
            for _ in 0..20 {
                process_demo_block(&mut tracks, &mut mix, &shared);
            }
            let mut times = [Duration::ZERO; BLOCKS];
            for duration in &mut times {
                let started = Instant::now();
                process_demo_block(&mut tracks, &mut mix, &shared);
                *duration = started.elapsed();
            }
            times.sort_unstable();
            let late = times.iter().filter(|&&time| time > BLOCK_INTERVAL).count();
            println!(
                "{count} strips, {BLOCKS} blocks of {BLOCK_SIZE} frames at {SAMPLE_RATE} Hz, median {:?}, p95 {:?}, max {:?}, over {BLOCK_INTERVAL:?}: {late}",
                times[BLOCKS / 2],
                times[BLOCKS * 95 / 100 - 1],
                times[BLOCKS - 1]
            );
        }
    }

    #[test]
    fn demo_samples_reach_post_gain_meters_and_mute() {
        let mut config = ChannelConfig::new("Tone", Signal::Sine440);
        let controls = Arc::new(ChannelAudio::default());
        controls.set_controls(&config);
        let mut track = Track {
            controls: controls.clone(),
            input: DemoInput::new(SAMPLE_RATE, 1),
            processor: ChannelProcessor::new(),
            samples: Box::new([0.; BLOCK_SIZE]),
            meter: Meter::default(),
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
        let engine = Engine::start(Arc::new(MixerAudio::default())).unwrap();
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
        wet.finish_prepare(false, 0);
        dry.finish_prepare(false, 0);
        for _ in 0..960 {
            wet.apply(0.25);
            dry.apply(0.25);
        }
        assert!(dry.apply(0.25) > 1.9);
        assert!((wet.apply(0.25) - 0.5).abs() < 0.001);

        config.rack.bypass = true;
        limited.set_rack(&config.rack);
        wet.prepare(&limited, SAMPLE_RATE);
        wet.finish_prepare(false, 0);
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
        processor.finish_prepare(false, 0);
        assert!((0..480).all(|_| processor.apply(0.25) == 0.));
    }

    #[test]
    fn solo_polarity_and_pan_apply_to_the_bus_and_direct_output() {
        let controls = ChannelAudio::default();
        let mut config = ChannelConfig::new("Monitor", Signal::Sine440);
        config.invert_polarity = true;
        config.pan = -1.;
        config.sends[0] = true;
        controls.set_controls(&config);
        let mut strip = ChannelProcessor::new();
        assert!(!strip.prepare(&controls, SAMPLE_RATE).solo);
        strip.finish_prepare(true, 0);
        for _ in 0..480 {
            let sample = strip.apply(0.25);
            assert_eq!(sample, 0.);
            assert_eq!(strip.sends(sample), Some([[0., 0.], [0., 0.]]));
        }
        config.solo = true;
        controls.set_controls(&config);
        assert!(strip.prepare(&controls, SAMPLE_RATE).solo);
        strip.finish_prepare(true, 0);
        for _ in 0..240 {
            strip.apply(0.25);
        }
        let direct = strip.apply(0.25);
        assert_eq!(direct, -0.25);
        assert_eq!(strip.sends(direct), Some([[-0.25, 0.], [0., 0.]]));
    }

    #[test]
    fn compensation_aligns_a_dry_impulse_with_a_lookahead_path() {
        use crate::dsp::rack::Effect;

        let dry = ChannelAudio::default();
        let wet = ChannelAudio::default();
        let mut config = ChannelConfig::new("Impulse", Signal::Sine440);
        dry.set_controls(&config);
        wet.set_controls(&config);
        config.rack.stage_mut(Effect::Limiter).enabled = true;
        wet.set_rack(&config.rack);
        let mut a = ChannelProcessor::new();
        let mut b = ChannelProcessor::new();
        let latency = a
            .prepare(&dry, SAMPLE_RATE)
            .latency
            .max(b.prepare(&wet, SAMPLE_RATE).latency);
        assert_eq!(latency, 240);
        a.finish_prepare(false, latency);
        b.finish_prepare(false, latency);
        for _ in 0..480 {
            a.apply(0.);
            b.apply(0.);
        }
        for i in 0..=latency {
            let input = if i == 0 { 0.5 } else { 0. };
            let expected = if i == latency { 0.5 } else { 0. };
            assert_eq!(a.apply(input), expected);
            assert_eq!(b.apply(input), expected);
        }
    }

    #[test]
    fn bus_master_gain_is_applied_to_the_stereo_sum() {
        let shared = MixerAudio::default();
        shared.set_controls(MixerSettings {
            align_latency: true,
            bus_gain_db: [-6.0206, 0.],
        });
        let mut processor = MixProcessor::new();
        let tap = processor.begin(&shared, SAMPLE_RATE);
        let mut result = [[0.; 2]; BUS_COUNT];
        for _ in 0..240 {
            let mut frame = MixFrame::default();
            frame.add_strip(tap, 1, 0.5, Some([[0.5, 0.], [0., 0.5]]));
            frame.add_strip(tap, 2, -0.25, Some([[-0.25, 0.25], [0., 0.]]));
            result = processor.render_frame(&shared, tap, frame);
        }
        assert!((result[0][0] - 0.125).abs() < 1e-6);
        assert!((result[0][1] - 0.125).abs() < 1e-6);
        assert_eq!(result[1], [0., 0.5]);
        processor.finish(&shared, 240);
        assert_eq!(shared.bus_levels(1).peak, 0.5);
    }
}
