use std::{
    env,
    ffi::{CStr, c_char, c_int, c_ulong, c_void},
    fs,
    path::{Path, PathBuf},
    ptr::NonNull,
    rc::Rc,
    slice,
};

use libloading::Library;

use super::{Control, Instance, Plugin, PluginId, Ports};
use crate::plugins::MAX_CONTROLS;

const INPUT: c_int = 1;
const OUTPUT: c_int = 2;
const CONTROL: c_int = 4;
const AUDIO: c_int = 8;
const HARD_RT: c_int = 4;
const BOUNDED_BELOW: c_int = 1;
const BOUNDED_ABOVE: c_int = 2;
const TOGGLED: c_int = 4;
const SAMPLE_RATE: c_int = 8;
const LOGARITHMIC: c_int = 16;
const INTEGER: c_int = 32;
const DEFAULT_MASK: c_int = 0x3c0;

type Handle = *mut c_void;
type Run = unsafe extern "C" fn(Handle, c_ulong);
type Action = unsafe extern "C" fn(Handle);
type DescriptorFn = unsafe extern "C" fn(c_ulong) -> *const Descriptor;

#[repr(C)]
struct RangeHint {
    flags: c_int,
    lower: f32,
    upper: f32,
}

// Layout from ladspa.h. Functions not used by the host retain their ABI slots.
#[repr(C)]
struct Descriptor {
    id: c_ulong,
    label: *const c_char,
    properties: c_int,
    name: *const c_char,
    maker: *const c_char,
    copyright: *const c_char,
    port_count: c_ulong,
    port_descriptors: *const c_int,
    port_names: *const *const c_char,
    port_hints: *const RangeHint,
    implementation: *mut c_void,
    instantiate: Option<unsafe extern "C" fn(*const Descriptor, c_ulong) -> Handle>,
    connect: Option<unsafe extern "C" fn(Handle, c_ulong, *mut f32)>,
    activate: Option<Action>,
    run: Option<Run>,
    run_adding: Option<Run>,
    set_run_adding_gain: Option<unsafe extern "C" fn(Handle, f32)>,
    deactivate: Option<Action>,
    cleanup: Option<Action>,
}

#[derive(Default)]
pub struct Catalog(Vec<Entry>);

struct Entry {
    descriptor: NonNull<Descriptor>,
    library: Rc<Library>,
}

fn paths() -> Vec<PathBuf> {
    if let Some(path) = env::var_os("LADSPA_PATH") {
        return env::split_paths(&path)
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
    }
    let mut paths = Vec::new();
    if let Some(home) = directories::BaseDirs::new() {
        paths.push(home.home_dir().join(".ladspa"));
    }
    paths.extend(
        [
            "/usr/local/lib/ladspa",
            "/usr/lib/ladspa",
            "/usr/lib64/ladspa",
        ]
        .into_iter()
        .map(PathBuf::from),
    );
    #[cfg(target_arch = "x86_64")]
    paths.push("/usr/lib/x86_64-linux-gnu/ladspa".into());
    #[cfg(target_arch = "aarch64")]
    paths.push("/usr/lib/aarch64-linux-gnu/ladspa".into());
    paths
}

impl Catalog {
    pub fn scan() -> Self {
        let mut entries = Vec::new();
        for dir in paths() {
            let Ok(entries_in_dir) = fs::read_dir(dir) else {
                continue;
            };
            let mut libraries: Vec<_> =
                entries_in_dir.flatten().map(|entry| entry.path()).collect();
            libraries.sort_unstable();
            for path in libraries
                .iter()
                .filter(|path| path.extension().is_some_and(|ext| ext == "so"))
            {
                load(path, &mut entries);
            }
        }
        Self(entries)
    }

    pub fn plugins(&self, rate: u32) -> Vec<Plugin> {
        self.0
            .iter()
            .filter_map(|entry| {
                let descriptor = entry.descriptor();
                Some(Plugin {
                    id: PluginId::Ladspa(entry.id()),
                    name: c_string(descriptor.name),
                    controls: entry.ports(rate)?.controls,
                    model: false,
                })
            })
            .collect()
    }

    pub fn instantiate(&self, id: u64, rate: u32) -> Result<(Box<dyn Instance>, Ports), String> {
        let (entry, ports) = self
            .0
            .iter()
            .filter(|entry| entry.id() == id)
            .find_map(|entry| Some((entry, entry.ports(rate)?)))
            .ok_or_else(|| format!("LADSPA plugin {id} is unavailable or incompatible"))?;
        // SAFETY: The descriptor is live and the callback accepts this descriptor and rate.
        let handle = unsafe {
            entry.descriptor().instantiate.unwrap()(entry.descriptor.as_ptr(), rate.into())
        };
        let handle = NonNull::new(handle)
            .ok_or_else(|| format!("Could not instantiate LADSPA plugin {id}"))?;
        Ok((
            Box::new(Ladspa {
                descriptor: entry.descriptor,
                handle,
                _library: Rc::clone(&entry.library),
            }),
            ports,
        ))
    }
}

fn load(path: &Path, entries: &mut Vec<Entry>) {
    // SAFETY: LADSPA libraries are native code installed in the configured plugin directories.
    let Ok(library) = (unsafe { Library::new(path) }) else {
        return;
    };
    let library = Rc::new(library);
    // SAFETY: LADSPA defines the signature of this exported entry point.
    let Ok(lookup) = (unsafe { library.get::<DescriptorFn>(b"ladspa_descriptor\0") }) else {
        return;
    };
    for index in 0..4096 {
        // SAFETY: Plugins provide descriptors by index and return null at the end.
        let Some(descriptor) = NonNull::new(unsafe { lookup(index) }.cast_mut()) else {
            break;
        };
        entries.push(Entry {
            descriptor,
            library: Rc::clone(&library),
        });
    }
}

impl Entry {
    fn descriptor(&self) -> &Descriptor {
        // SAFETY: The library owns this immutable descriptor and stays loaded.
        unsafe { self.descriptor.as_ref() }
    }

    fn id(&self) -> u64 {
        #[allow(clippy::useless_conversion)] // C unsigned long can be 32 or 64 bits.
        u64::from(self.descriptor().id)
    }

    fn ports(&self, rate: u32) -> Option<Ports> {
        let desc = self.descriptor();
        let count = usize::try_from(desc.port_count).ok()?;
        if !(2..=MAX_CONTROLS + 2).contains(&count)
            || desc.id == 0
            || desc.properties & HARD_RT == 0
            || desc.port_descriptors.is_null()
            || desc.port_hints.is_null()
            || desc.port_names.is_null()
        {
            return None;
        }
        desc.instantiate?;
        desc.connect?;
        desc.run?;
        desc.cleanup?;
        // SAFETY: The LADSPA descriptor guarantees each array has port_count elements.
        let (kinds, hints, names) = unsafe {
            (
                slice::from_raw_parts(desc.port_descriptors, count),
                slice::from_raw_parts(desc.port_hints, count),
                slice::from_raw_parts(desc.port_names, count),
            )
        };
        let mut input = None;
        let mut output = None;
        let mut controls = Vec::new();
        let mut control_outputs = Vec::new();
        for (index, &kind) in kinds.iter().enumerate() {
            let port = index as u32;
            match kind {
                x if x == AUDIO | INPUT && input.is_none() => input = Some(port),
                x if x == AUDIO | OUTPUT && output.is_none() => output = Some(port),
                x if x == CONTROL | INPUT => {
                    controls.push(control(port, c_string(names[index]), &hints[index], rate))
                }
                x if x == CONTROL | OUTPUT => control_outputs.push(port),
                _ => return None,
            }
        }
        Some(Ports {
            input: input?,
            output: output?,
            controls,
            control_outputs,
        })
    }
}

fn c_string(value: *const c_char) -> String {
    if value.is_null() {
        return String::new();
    }
    // SAFETY: LADSPA exposes null-terminated descriptor strings.
    unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned()
}

fn control(port: u32, name: String, hint: &RangeHint, rate: u32) -> Control {
    let flags = hint.flags;
    let scale = if flags & SAMPLE_RATE != 0 {
        rate as f32
    } else {
        1.
    };
    let toggle = flags & TOGGLED != 0;
    let mut min = if flags & BOUNDED_BELOW != 0 {
        hint.lower * scale
    } else {
        -f32::MAX
    };
    let mut max = if flags & BOUNDED_ABOVE != 0 {
        hint.upper * scale
    } else {
        f32::MAX
    };
    if toggle {
        (min, max) = (0., 1.);
    } else if !min.is_finite() || !max.is_finite() || min > max {
        (min, max) = (-f32::MAX, f32::MAX);
    }
    let logarithmic = flags & LOGARITHMIC != 0 && min > 0.;
    let interpolate = |a: f32| {
        if flags & (BOUNDED_BELOW | BOUNDED_ABOVE) != BOUNDED_BELOW | BOUNDED_ABOVE {
            0.
        } else if logarithmic {
            (min.ln() * (1. - a) + max.ln() * a).exp()
        } else {
            min * (1. - a) + max * a
        }
    };
    let default = match flags & DEFAULT_MASK {
        0x40 => min,
        0x80 => interpolate(0.25),
        0xc0 => interpolate(0.5),
        0x100 => interpolate(0.75),
        0x140 => max,
        0x240 => 1.,
        0x280 => 100.,
        0x2c0 => 440.,
        _ => 0.,
    }
    .clamp(min, max);
    Control {
        port,
        key: port.to_string(),
        name,
        min,
        max,
        default,
        integer: flags & INTEGER != 0,
        toggle,
        logarithmic,
    }
}

struct Ladspa {
    descriptor: NonNull<Descriptor>,
    handle: NonNull<c_void>,
    _library: Rc<Library>,
}

impl Instance for Ladspa {
    unsafe fn connect(&mut self, port: u32, data: *mut c_void) {
        // SAFETY: The host connects valid ports to buffers of the advertised type.
        unsafe {
            self.descriptor.as_ref().connect.unwrap()(
                self.handle.as_ptr(),
                port.into(),
                data.cast(),
            )
        };
    }

    fn activate(&mut self) {
        // SAFETY: Port buffers are connected and this is the instance's only activation.
        unsafe {
            if let Some(activate) = self.descriptor.as_ref().activate {
                activate(self.handle.as_ptr());
            }
        }
    }

    fn run(&mut self, frames: u32) {
        // SAFETY: The instance is activated with buffers large enough for frames.
        unsafe { self.descriptor.as_ref().run.unwrap()(self.handle.as_ptr(), frames.into()) };
    }
}

impl Drop for Ladspa {
    fn drop(&mut self) {
        // SAFETY: This instance owns the handle, which is cleaned up once outside processing.
        unsafe {
            let desc = self.descriptor.as_ref();
            if let Some(deactivate) = desc.deactivate {
                deactivate(self.handle.as_ptr());
            }
            desc.cleanup.unwrap()(self.handle.as_ptr());
        }
    }
}
