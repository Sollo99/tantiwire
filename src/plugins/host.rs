mod ladspa;
mod lv2;

use std::{collections::HashSet, ffi::c_void, rc::Rc};

use super::{PluginId, PluginSettings};
use crate::{audio::SAMPLE_RATE, dsp::Gain};

pub const BLOCK: usize = 256;

#[derive(Clone)]
pub struct Control {
    pub port: u32,
    pub key: String,
    pub name: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub integer: bool,
    pub toggle: bool,
    pub logarithmic: bool,
}

impl Control {
    pub fn value(&self, settings: &PluginSettings) -> f32 {
        let value = settings
            .controls
            .get(&self.key)
            .copied()
            .unwrap_or(self.default);
        let value = if self.toggle {
            f32::from(u8::from(value > 0.))
        } else if self.integer {
            value.round()
        } else {
            value
        };
        value.clamp(self.min, self.max)
    }
}

pub struct Plugin {
    pub id: PluginId,
    pub name: String,
    pub controls: Vec<Control>,
    pub model: bool,
}

struct Ports {
    input: u32,
    output: u32,
    controls: Vec<Control>,
    control_outputs: Vec<u32>,
}

trait Instance {
    // The caller keeps connected allocations stable and alive until destruction.
    unsafe fn connect(&mut self, port: u32, data: *mut c_void);
    fn activate(&mut self);
    fn run(&mut self, frames: u32);
    fn configure(&mut self, _settings: &PluginSettings) -> Result<(), String> {
        Ok(())
    }
}

struct Hosted {
    instance: Box<dyn Instance>,
    input: Box<[f32; BLOCK]>,
    output: Box<[f32; BLOCK]>,
    _controls: Box<[f32]>,
}

impl Hosted {
    fn new(
        mut instance: Box<dyn Instance>,
        ports: Ports,
        settings: &PluginSettings,
    ) -> Result<Self, String> {
        let mut input = Box::new([0.; BLOCK]);
        let mut output = Box::new([0.; BLOCK]);
        let mut values: Box<[f32]> = ports
            .controls
            .iter()
            .map(|control| control.value(settings))
            .chain(ports.control_outputs.iter().map(|_| 0.))
            .collect();
        let indices = ports
            .controls
            .iter()
            .map(|control| control.port)
            .chain(ports.control_outputs);
        // SAFETY: The buffers are distinct heap allocations, sized for all runs.
        // Drop order keeps them alive through plugin cleanup, including on error.
        unsafe {
            instance.connect(ports.input, input.as_mut_ptr().cast());
            instance.connect(ports.output, output.as_mut_ptr().cast());
            for (port, value) in indices.zip(&mut values) {
                instance.connect(port, std::ptr::from_mut(value).cast());
            }
        }
        let mut hosted = Self {
            instance,
            input,
            output,
            _controls: values,
        };
        hosted.instance.activate();
        hosted.instance.configure(settings)?;
        Ok(hosted)
    }

    fn run(&mut self, samples: &mut [f32]) {
        self.input[..samples.len()].copy_from_slice(samples);
        self.instance.run(samples.len() as u32);
        for (sample, output) in samples.iter_mut().zip(&*self.output) {
            *sample = if output.is_finite() { *output } else { 0. };
        }
    }
}

pub struct Rack {
    plugins: Vec<Hosted>,
    wet: Gain,
    dry: [f32; BLOCK],
}

impl Default for Rack {
    fn default() -> Self {
        Self {
            plugins: Vec::new(),
            wet: Gain::new(SAMPLE_RATE),
            dry: [0.; BLOCK],
        }
    }
}

impl Rack {
    pub fn prepare(&mut self, rate: u32, bypass: bool) -> bool {
        if self.plugins.is_empty() {
            return false;
        }
        self.wet.set_sample_rate(rate);
        self.wet.set_target(if bypass { 0. } else { 1. });
        !self.wet.is_silent()
    }

    pub fn run(&mut self, samples: &mut [f32]) {
        self.dry[..samples.len()].copy_from_slice(samples);
        for plugin in &mut self.plugins {
            plugin.run(samples);
        }
        for (sample, &dry) in samples.iter_mut().zip(&self.dry) {
            let wet = self.wet.next_gain();
            *sample = dry * (1. - wet) + *sample * wet;
        }
    }
}

pub struct Catalog {
    ladspa: ladspa::Catalog,
    lv2: Result<Rc<lv2::World>, String>,
}

impl Catalog {
    pub fn scan() -> Self {
        Self {
            ladspa: ladspa::Catalog::scan(),
            lv2: lv2::World::new().map(Rc::new),
        }
    }

    pub fn plugins(&self, rate: u32) -> (Vec<Plugin>, Option<String>) {
        let mut plugins = self.ladspa.plugins(rate);
        let error = match &self.lv2 {
            Ok(world) => {
                plugins.extend(world.plugins(rate));
                None
            }
            Err(error) => Some(error.clone()),
        };
        let mut seen = HashSet::new();
        plugins.retain(|plugin| seen.insert(plugin.id.clone()));
        plugins.sort_by_cached_key(|plugin| plugin.name.to_lowercase());
        (plugins, error)
    }

    pub fn prepare(&self, chain: &[PluginSettings], rate: u32) -> (Rack, Vec<String>) {
        let mut rack = Rack::default();
        let mut errors = Vec::new();
        for settings in chain.iter().filter(|plugin| plugin.enabled) {
            let result = match &settings.id {
                PluginId::Ladspa(id) => self.ladspa.instantiate(*id, rate),
                PluginId::Lv2(uri) => self
                    .lv2
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|world| world.instantiate(uri, rate)),
            };
            match result.and_then(|(instance, ports)| Hosted::new(instance, ports, settings)) {
                Ok(plugin) => rack.plugins.push(plugin),
                Err(error) => errors.push(error),
            }
        }
        (rack, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ptr, slice};

    struct Arithmetic {
        input: *const f32,
        output: *mut f32,
        factor: f32,
        offset: f32,
    }

    impl Instance for Arithmetic {
        unsafe fn connect(&mut self, port: u32, data: *mut c_void) {
            match port {
                0 => self.input = data.cast(),
                1 => self.output = data.cast(),
                _ => unreachable!(),
            }
        }

        fn activate(&mut self) {}

        fn run(&mut self, frames: u32) {
            // SAFETY: Hosted connects independent buffers of at least frames elements.
            let (input, output) = unsafe {
                (
                    slice::from_raw_parts(self.input, frames as usize),
                    slice::from_raw_parts_mut(self.output, frames as usize),
                )
            };
            for (input, output) in input.iter().zip(output) {
                *output = input * self.factor + self.offset;
            }
        }
    }

    #[test]
    fn external_chain_runs_in_order_and_ramps_to_dry_on_bypass() {
        let stage = |factor, offset| {
            Hosted::new(
                Box::new(Arithmetic {
                    input: ptr::null(),
                    output: ptr::null_mut(),
                    factor,
                    offset,
                }),
                Ports {
                    input: 0,
                    output: 1,
                    controls: Vec::new(),
                    control_outputs: Vec::new(),
                },
                &PluginSettings {
                    id: PluginId::Ladspa(1),
                    enabled: true,
                    controls: Default::default(),
                    model: None,
                },
            )
            .unwrap()
        };
        let mut rack = Rack {
            plugins: vec![stage(2., 0.), stage(1., 1.)],
            ..Rack::default()
        };
        let mut block = [1.; BLOCK];
        assert!(rack.prepare(48_000, false));
        rack.run(&mut block);
        assert!((1.0..3.0).contains(&block[0]));
        assert_eq!(block[BLOCK - 1], 3.);
        block.fill(1.);
        assert!(rack.prepare(48_000, true));
        rack.run(&mut block);
        assert!((1.0..3.0).contains(&block[0]));
        assert_eq!(block[BLOCK - 1], 1.);
        assert!(!rack.prepare(48_000, true));
    }
}
