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
    dsp::{Gain, Levels, db_to_gain},
    mixer::{ChannelConfig, MAX_CHANNELS, Signal},
};

pub const SAMPLE_RATE: u32 = 48_000;
const BLOCK_INTERVAL: Duration = Duration::from_millis(10);
const BLOCK_SIZE: usize = SAMPLE_RATE as usize / 100;

#[derive(Default)]
pub struct ChannelAudio {
    gain: AtomicU32,
    signal: AtomicUsize,
    levels: AtomicU64,
}

impl ChannelAudio {
    pub fn set_controls(&self, config: &ChannelConfig) {
        let target = if config.muted {
            0.0
        } else {
            db_to_gain(config.gain_db)
        };
        self.gain.store(target.to_bits(), Relaxed);
        self.signal.store(config.signal as usize, Relaxed);
    }

    pub fn levels(&self) -> Levels {
        let bits = self.levels.load(Relaxed);
        Levels {
            peak: f32::from_bits((bits >> 32) as u32),
            rms: f32::from_bits(bits as u32),
        }
    }

    pub fn target_gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Relaxed))
    }

    pub fn publish_levels(&self, levels: Levels) {
        // Publish both measurements from the same block in a single atomic store.
        let bits = u64::from(levels.peak.to_bits()) << 32 | u64::from(levels.rms.to_bits());
        self.levels.store(bits, Relaxed);
    }
}

struct Track<I> {
    controls: Arc<ChannelAudio>,
    input: I,
    gain: Gain,
}

impl<I: AudioInput> Track<I> {
    fn process(&mut self, samples: &mut [f32]) {
        let gain = self.controls.target_gain();
        self.input.read_block(samples);
        self.controls
            .publish_levels(self.gain.process(samples, gain));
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
                        gain: Gain::new(SAMPLE_RATE),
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
            gain: Gain::new(SAMPLE_RATE),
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
}
