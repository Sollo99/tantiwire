pub mod demo;
#[cfg(target_os = "linux")]
pub mod pipewire;

/// A mono input that fills an entire preallocated block of normalized samples.
pub trait AudioInput {
    fn read_block(&mut self, samples: &mut [f32]);
}
