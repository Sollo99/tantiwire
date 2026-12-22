use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    ptr::{self, NonNull},
    rc::Rc,
    slice,
};

use libloading::Library;

use super::{Control, Instance, Plugin, PluginId, Ports};
use crate::plugins::{MAX_CONTROLS, MAX_PATH, PluginSettings};

const NAM: &str = "http://github.com/mikeoliphant/neural-amp-modeler-lv2";
const MAP: &CStr = c"http://lv2plug.in/ns/ext/urid#map";
const SCHEDULE: &CStr = c"http://lv2plug.in/ns/ext/worker#schedule";
const WORKER: &CStr = c"http://lv2plug.in/ns/ext/worker#interface";
const SEQUENCE: &CStr = c"http://lv2plug.in/ns/ext/atom#Sequence";
const CHUNK: &CStr = c"http://lv2plug.in/ns/ext/atom#Chunk";
const OBJECT: &CStr = c"http://lv2plug.in/ns/ext/atom#Object";
const PATH: &CStr = c"http://lv2plug.in/ns/ext/atom#Path";
const URID: &CStr = c"http://lv2plug.in/ns/ext/atom#URID";
const SET: &CStr = c"http://lv2plug.in/ns/ext/patch#Set";
const PROPERTY: &CStr = c"http://lv2plug.in/ns/ext/patch#property";
const VALUE: &CStr = c"http://lv2plug.in/ns/ext/patch#value";
const MODEL: &CStr = c"http://github.com/mikeoliphant/neural-amp-modeler-lv2#model";
const ATOM_BYTES: usize = 4096;
const WORK_BYTES: usize = 2048;

type Object = *const c_void;
type Iterator = *mut c_void;
type Handle = *mut c_void;

// Lilv owns the RDF data. All dynamically loaded symbols are kept alive by Api.
macro_rules! lilv_api {
    ($($name:ident ($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)+
            _library: Library,
        }
        impl Api {
            fn load() -> Result<Self, libloading::Error> {
                // SAFETY: These symbols and signatures are the public Lilv 0.x C API.
                unsafe {
                    let library = Library::new("liblilv-0.so.0")?;
                    Ok(Self {
                        $($name: *library.get(concat!(stringify!($name), "\0").as_bytes())?,)+
                        _library: library,
                    })
                }
            }
        }
    };
}

lilv_api! {
    lilv_world_new() -> Handle;
    lilv_world_load_all(Handle);
    lilv_world_free(Handle);
    lilv_world_get_all_plugins(Object) -> Object;
    lilv_new_uri(Object, *const c_char) -> Object;
    lilv_node_free(Object);
    lilv_node_as_string(Object) -> *const c_char;
    lilv_node_as_uri(Object) -> *const c_char;
    lilv_plugins_begin(Object) -> Iterator;
    lilv_plugins_is_end(Object, Iterator) -> bool;
    lilv_plugins_next(Object, Iterator) -> Iterator;
    lilv_plugins_get(Object, Iterator) -> Object;
    lilv_plugins_get_by_uri(Object, Object) -> Object;
    lilv_plugin_get_uri(Object) -> Object;
    lilv_plugin_get_name(Object) -> Object;
    lilv_plugin_has_feature(Object, Object) -> bool;
    lilv_plugin_get_required_features(Object) -> Object;
    lilv_nodes_begin(Object) -> Iterator;
    lilv_nodes_is_end(Object, Iterator) -> bool;
    lilv_nodes_next(Object, Iterator) -> Iterator;
    lilv_nodes_get(Object, Iterator) -> Object;
    lilv_nodes_free(Object);
    lilv_plugin_get_num_ports(Object) -> u32;
    lilv_plugin_get_port_by_index(Object, u32) -> Object;
    lilv_plugin_get_port_ranges_float(Object, *mut f32, *mut f32, *mut f32);
    lilv_port_is_a(Object, Object, Object) -> bool;
    lilv_port_has_property(Object, Object, Object) -> bool;
    lilv_port_get_name(Object, Object) -> Object;
    lilv_port_get_symbol(Object, Object) -> Object;
    lilv_plugin_instantiate(Object, f64, *const *const Feature) -> *mut RawInstance;
    lilv_instance_free(*mut RawInstance);
}

pub struct World {
    raw: NonNull<c_void>,
    api: Api,
}

impl World {
    pub fn new() -> Result<Self, String> {
        let api = Api::load().map_err(|_| "LV2 discovery needs liblilv-0.so.0".to_string())?;
        // SAFETY: The new world is owned by this value; Lilv handles bundle search paths.
        unsafe {
            let raw =
                NonNull::new((api.lilv_world_new)()).ok_or("Could not create the LV2 world")?;
            (api.lilv_world_load_all)(raw.as_ptr());
            Ok(Self { raw, api })
        }
    }

    pub fn plugins(&self, rate: u32) -> Vec<Plugin> {
        let mut found = Vec::new();
        // SAFETY: The plugin and node pointers are borrowed from the live world.
        unsafe {
            let plugins = (self.api.lilv_world_get_all_plugins)(self.raw.as_ptr());
            if plugins.is_null() {
                return found;
            }
            let mut iter = (self.api.lilv_plugins_begin)(plugins);
            while !(self.api.lilv_plugins_is_end)(plugins, iter) {
                let plugin = (self.api.lilv_plugins_get)(plugins, iter);
                let uri = string((self.api.lilv_node_as_uri)((self.api.lilv_plugin_get_uri)(
                    plugin,
                )));
                if uri.len() <= MAX_PATH
                    && let Some(layout) = self.layout(plugin, uri == NAM, rate)
                {
                    let name = (self.api.lilv_plugin_get_name)(plugin);
                    found.push(Plugin {
                        model: uri == NAM,
                        id: PluginId::Lv2(uri),
                        name: string((self.api.lilv_node_as_string)(name)),
                        controls: layout.ports.controls,
                    });
                    (self.api.lilv_node_free)(name);
                }
                iter = (self.api.lilv_plugins_next)(plugins, iter);
            }
        }
        found
    }

    pub fn instantiate(
        self: &Rc<Self>,
        uri: &str,
        rate: u32,
    ) -> Result<(Box<dyn Instance>, Ports), String> {
        let key = CString::new(uri).map_err(|_| "Invalid LV2 URI")?;
        let key = self.uri(&key);
        // SAFETY: The key belongs to this world, which stays live through instance cleanup.
        unsafe {
            let all = (self.api.lilv_world_get_all_plugins)(self.raw.as_ptr());
            let plugin = if all.is_null() {
                ptr::null()
            } else {
                (self.api.lilv_plugins_get_by_uri)(all, key.raw)
            };
            let layout = (!plugin.is_null())
                .then(|| self.layout(plugin, uri == NAM, rate))
                .flatten()
                .ok_or_else(|| format!("LV2 plugin {uri} is unavailable or incompatible"))?;
            let state = HostState::new(uri == NAM);
            let raw = NonNull::new((self.api.lilv_plugin_instantiate)(
                plugin,
                rate.into(),
                state.features.as_ptr(),
            ))
            .ok_or_else(|| format!("Could not instantiate LV2 plugin {uri}"))?;
            let mut instance = Lv2 {
                raw,
                world: Rc::clone(self),
                state,
                atom: None,
                active: false,
            };
            if let Some((input, output)) = layout.atom {
                let mut atom = Box::new(Atoms::new(&mut instance.state.uris));
                instance.connect(input, atom.input.as_mut_ptr().cast());
                instance.connect(output, atom.output.as_mut_ptr().cast());
                instance.atom = Some(atom);
            }
            Ok((Box::new(instance), layout.ports))
        }
    }

    fn uri<'a>(&'a self, uri: &CStr) -> Node<'a> {
        // SAFETY: The URI is null terminated and the node is freed by its owner.
        let raw = unsafe { (self.api.lilv_new_uri)(self.raw.as_ptr(), uri.as_ptr()) };
        Node {
            raw,
            api: &self.api,
        }
    }

    // SAFETY: plugin is a live plugin from this world.
    unsafe fn layout(&self, plugin: Object, nam: bool, rate: u32) -> Option<Layout> {
        let audio = self.uri(c"http://lv2plug.in/ns/lv2core#AudioPort");
        let control = self.uri(c"http://lv2plug.in/ns/lv2core#ControlPort");
        let atom = self.uri(c"http://lv2plug.in/ns/ext/atom#AtomPort");
        let input = self.uri(c"http://lv2plug.in/ns/lv2core#InputPort");
        let output = self.uri(c"http://lv2plug.in/ns/lv2core#OutputPort");
        let integer = self.uri(c"http://lv2plug.in/ns/lv2core#integer");
        let toggle = self.uri(c"http://lv2plug.in/ns/lv2core#toggled");
        let sample_rate = self.uri(c"http://lv2plug.in/ns/lv2core#sampleRate");
        let hard_rt = self.uri(c"http://lv2plug.in/ns/lv2core#hardRTCapable");
        // SAFETY: All queries use live RDF objects. The port ranges are allocated for the full count.
        unsafe {
            if !(self.api.lilv_plugin_has_feature)(plugin, hard_rt.raw)
                || !self.features_supported(plugin, nam)
            {
                return None;
            }
            let count = (self.api.lilv_plugin_get_num_ports)(plugin) as usize;
            if !(2..=MAX_CONTROLS + 4).contains(&count) {
                return None;
            }
            let mut mins = vec![f32::NAN; count];
            let mut maxes = vec![f32::NAN; count];
            let mut defaults = vec![f32::NAN; count];
            (self.api.lilv_plugin_get_port_ranges_float)(
                plugin,
                mins.as_mut_ptr(),
                maxes.as_mut_ptr(),
                defaults.as_mut_ptr(),
            );
            let (mut audio_in, mut audio_out, mut atom_in, mut atom_out) = (None, None, None, None);
            let mut controls = Vec::new();
            let mut control_outputs = Vec::new();
            for idx in 0..count {
                let index = idx as u32;
                let port = (self.api.lilv_plugin_get_port_by_index)(plugin, index);
                if port.is_null() {
                    return None;
                }
                let is_a = |class: &Node<'_>| (self.api.lilv_port_is_a)(plugin, port, class.raw);
                let has = |property: &Node<'_>| {
                    (self.api.lilv_port_has_property)(plugin, port, property.raw)
                };
                let incoming = is_a(&input);
                if incoming == is_a(&output) {
                    return None;
                }
                if is_a(&audio) {
                    let slot = if incoming {
                        &mut audio_in
                    } else {
                        &mut audio_out
                    };
                    if slot.replace(index).is_some() {
                        return None;
                    }
                } else if is_a(&control) {
                    if !incoming {
                        control_outputs.push(index);
                        continue;
                    }
                    let name = (self.api.lilv_port_get_name)(plugin, port);
                    let label = string((self.api.lilv_node_as_string)(name));
                    (self.api.lilv_node_free)(name);
                    let key = string((self.api.lilv_node_as_string)((self
                        .api
                        .lilv_port_get_symbol)(
                        plugin, port
                    )));
                    if key.is_empty() || key.len() > 128 {
                        return None;
                    }
                    let toggle = has(&toggle);
                    let scale = if has(&sample_rate) { rate as f32 } else { 1. };
                    let min = if toggle {
                        0.
                    } else {
                        finite_or(mins[idx] * scale, -f32::MAX)
                    };
                    let max = if toggle {
                        1.
                    } else {
                        finite_or(maxes[idx] * scale, f32::MAX)
                    };
                    if min > max {
                        return None;
                    }
                    controls.push(Control {
                        port: index,
                        key,
                        name: label,
                        min,
                        max,
                        default: finite_or(defaults[idx] * scale, 0.).clamp(min, max),
                        integer: has(&integer),
                        toggle,
                        logarithmic: false,
                    });
                } else if nam && is_a(&atom) {
                    let slot = if incoming {
                        &mut atom_in
                    } else {
                        &mut atom_out
                    };
                    if slot.replace(index).is_some() {
                        return None;
                    }
                } else {
                    return None;
                }
            }
            let atom = if nam {
                Some((atom_in?, atom_out?))
            } else {
                None
            };
            Some(Layout {
                ports: Ports {
                    input: audio_in?,
                    output: audio_out?,
                    controls,
                    control_outputs,
                },
                atom,
            })
        }
    }

    // SAFETY: plugin is a live plugin from this world.
    unsafe fn features_supported(&self, plugin: Object, nam: bool) -> bool {
        // SAFETY: The collection belongs to this call and each iterator is checked before use.
        unsafe {
            let features = (self.api.lilv_plugin_get_required_features)(plugin);
            if features.is_null() {
                return true;
            }
            let mut iter = (self.api.lilv_nodes_begin)(features);
            let mut supported = true;
            while !(self.api.lilv_nodes_is_end)(features, iter) {
                let value = (self.api.lilv_node_as_uri)((self.api.lilv_nodes_get)(features, iter));
                if value.is_null() || {
                    let value = CStr::from_ptr(value);
                    value != MAP && !(nam && value == SCHEDULE)
                } {
                    supported = false;
                    break;
                }
                iter = (self.api.lilv_nodes_next)(features, iter);
            }
            (self.api.lilv_nodes_free)(features);
            supported
        }
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

unsafe fn string(raw: *const c_char) -> String {
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: Lilv owns a NUL-terminated string for the duration of this copy.
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned()
}

impl Drop for World {
    fn drop(&mut self) {
        // SAFETY: This value owns the world and all instances retaining it are gone.
        unsafe { (self.api.lilv_world_free)(self.raw.as_ptr()) };
    }
}

struct Node<'a> {
    raw: Object,
    api: &'a Api,
}
impl Drop for Node<'_> {
    fn drop(&mut self) {
        // SAFETY: The temporary URI node is owned by this value.
        unsafe { (self.api.lilv_node_free)(self.raw) };
    }
}

struct Layout {
    ports: Ports,
    atom: Option<(u32, u32)>,
}

#[repr(C)]
struct Feature {
    uri: *const c_char,
    data: Handle,
}

// Lilv exposes this layout to implement its inline instance functions (lilv.h).
#[repr(C)]
struct RawInstance {
    descriptor: *const Descriptor,
    handle: Handle,
    implementation: Handle,
}

#[repr(C)]
struct Descriptor {
    uri: *const c_char,
    instantiate: unsafe extern "C" fn(
        *const Descriptor,
        f64,
        *const c_char,
        *const *const Feature,
    ) -> Handle,
    connect: unsafe extern "C" fn(Handle, u32, Handle),
    activate: Option<unsafe extern "C" fn(Handle)>,
    run: unsafe extern "C" fn(Handle, u32),
    deactivate: Option<unsafe extern "C" fn(Handle)>,
    cleanup: unsafe extern "C" fn(Handle),
    extension: Option<unsafe extern "C" fn(*const c_char) -> Object>,
}

#[repr(C)]
struct UridMap {
    handle: Handle,
    map: unsafe extern "C" fn(Handle, *const c_char) -> u32,
}
#[repr(C)]
struct Schedule {
    handle: Handle,
    schedule: unsafe extern "C" fn(Handle, u32, Object) -> i32,
}

type Respond = unsafe extern "C" fn(Handle, u32, Object) -> i32;
#[repr(C)]
struct Worker {
    work: unsafe extern "C" fn(Handle, Respond, Handle, u32, Object) -> i32,
    response: Option<unsafe extern "C" fn(Handle, u32, Object) -> i32>,
    end_run: Option<unsafe extern "C" fn(Handle) -> i32>,
}

struct Urids {
    values: Vec<CString>,
    frozen: bool,
}
impl Urids {
    fn get(&mut self, uri: &CStr) -> u32 {
        if let Some(index) = self.values.iter().position(|value| value.as_c_str() == uri) {
            return (index + 1) as u32;
        }
        if self.frozen || self.values.len() >= 1024 {
            return 0;
        }
        self.values.push(uri.to_owned());
        self.values.len() as u32
    }
}

unsafe extern "C" fn map_uri(handle: Handle, uri: *const c_char) -> u32 {
    if uri.is_null() {
        return 0;
    }
    // SAFETY: The handle points to the stable per-instance map and LV2 supplies a C string.
    unsafe { (&mut *handle.cast::<Urids>()).get(CStr::from_ptr(uri)) }
}

#[repr(C, align(8))]
struct WorkMessage {
    bytes: [u8; WORK_BYTES],
    len: u32,
}
impl WorkMessage {
    const fn empty() -> Self {
        Self {
            bytes: [0; WORK_BYTES],
            len: 0,
        }
    }
}

struct Jobs {
    pending: WorkMessage,
    staging: bool,
}

unsafe extern "C" fn schedule_job(handle: Handle, size: u32, data: Object) -> i32 {
    // SAFETY: LV2 calls this with the stable Jobs handle supplied at instantiation.
    let jobs = unsafe { &mut *handle.cast::<Jobs>() };
    if !jobs.staging {
        return 2;
    }
    // SAFETY: The same callback data contract applies to the staging queue.
    unsafe { store_message(ptr::from_mut(&mut jobs.pending).cast(), size, data) }
}

unsafe extern "C" fn store_message(handle: Handle, size: u32, data: Object) -> i32 {
    // SAFETY: These handles refer to distinct live work slots supplied by the host.
    let slot = unsafe { &mut *handle.cast::<WorkMessage>() };
    if size == 0 || size as usize > WORK_BYTES || slot.len != 0 || data.is_null() {
        return 2;
    }
    // SAFETY: The worker ABI guarantees size readable bytes; the destination has that capacity.
    slot.bytes[..size as usize]
        .copy_from_slice(unsafe { slice::from_raw_parts(data.cast(), size as usize) });
    slot.len = size;
    0
}

struct HostState {
    uris: Box<Urids>,
    jobs: Box<Jobs>,
    map: UridMap,
    schedule: Schedule,
    feature_data: [Feature; 2],
    features: [*const Feature; 3],
}
impl HostState {
    fn new(worker: bool) -> Box<Self> {
        let mut uris = Box::new(Urids {
            values: Vec::new(),
            frozen: false,
        });
        let mut jobs = Box::new(Jobs {
            pending: WorkMessage::empty(),
            staging: true,
        });
        let map = UridMap {
            handle: ptr::from_mut(&mut *uris).cast(),
            map: map_uri,
        };
        let schedule = Schedule {
            handle: ptr::from_mut(&mut *jobs).cast(),
            schedule: schedule_job,
        };
        let mut state = Box::new(Self {
            uris,
            jobs,
            map,
            schedule,
            feature_data: [
                Feature {
                    uri: MAP.as_ptr(),
                    data: ptr::null_mut(),
                },
                Feature {
                    uri: SCHEDULE.as_ptr(),
                    data: ptr::null_mut(),
                },
            ],
            features: [ptr::null(); 3],
        });
        state.feature_data[0].data = ptr::from_mut(&mut state.map).cast();
        state.feature_data[1].data = ptr::from_mut(&mut state.schedule).cast();
        state.features[0] = &state.feature_data[0];
        if worker {
            state.features[1] = &state.feature_data[1];
        }
        state
    }
}

struct Atoms {
    input: [u64; ATOM_BYTES / 8],
    output: [u64; ATOM_BYTES / 8],
    sequence: u32,
    chunk: u32,
    object: u32,
    path: u32,
    urid: u32,
    set: u32,
    property: u32,
    value: u32,
    model: u32,
}

impl Atoms {
    fn new(ids: &mut Urids) -> Self {
        let mut atoms = Self {
            input: [0; ATOM_BYTES / 8],
            output: [0; ATOM_BYTES / 8],
            sequence: ids.get(SEQUENCE),
            chunk: ids.get(CHUNK),
            object: ids.get(OBJECT),
            path: ids.get(PATH),
            urid: ids.get(URID),
            set: ids.get(SET),
            property: ids.get(PROPERTY),
            value: ids.get(VALUE),
            model: ids.get(MODEL),
        };
        atoms.reset_input();
        atoms.reset_output();
        atoms
    }

    fn reset_input(&mut self) {
        self.input[0] = atom_word(8, self.sequence);
        self.input[1] = 0;
    }

    fn reset_output(&mut self) {
        self.output[0] = atom_word((ATOM_BYTES - 8) as u32, self.chunk);
    }

    fn model_event(&mut self, path: &CStr) {
        let path = path.to_bytes_with_nul();
        let padded = path.len().next_multiple_of(8);
        self.input[2] = 0; // Frame time
        self.input[4] = atom_word(0, self.set);
        self.input[5] = atom_word(self.property, 0);
        self.input[6] = atom_word(4, self.urid);
        self.input[7] = atom_word(self.model, 0);
        self.input[8] = atom_word(self.value, 0);
        self.input[9] = atom_word(path.len() as u32, self.path);
        for (word, chunk) in self.input[10..].iter_mut().zip(path.chunks(8)) {
            let mut bytes = [0; 8];
            bytes[..chunk.len()].copy_from_slice(chunk);
            *word = u64::from_ne_bytes(bytes);
        }
        // Body sizes exclude the atom's own 8-byte header.
        self.input[0] = atom_word((72 + padded) as u32, self.sequence);
        self.input[3] = atom_word((48 + padded) as u32, self.object);
    }

    fn reports_path(&self, path: &CStr) -> bool {
        // SAFETY: This views the aligned fixed buffer as bytes for reading the atom sequence.
        let bytes = unsafe { slice::from_raw_parts(self.output.as_ptr().cast::<u8>(), ATOM_BYTES) };
        let size = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as usize;
        size.checked_add(8)
            .and_then(|end| bytes.get(16..end))
            .is_some_and(|payload| {
                payload
                    .windows(path.to_bytes_with_nul().len())
                    .any(|value| value == path.to_bytes_with_nul())
            })
    }
}

fn atom_word(first: u32, second: u32) -> u64 {
    let mut bytes = [0; 8];
    bytes[..4].copy_from_slice(&first.to_ne_bytes());
    bytes[4..].copy_from_slice(&second.to_ne_bytes());
    u64::from_ne_bytes(bytes)
}

struct Lv2 {
    raw: NonNull<RawInstance>,
    // Lilv can reference the world's RDF allocations while freeing an instance.
    world: Rc<World>,
    state: Box<HostState>,
    atom: Option<Box<Atoms>>,
    active: bool,
}

impl Lv2 {
    fn raw(&self) -> &RawInstance {
        // SAFETY: self owns a live Lilv instance.
        unsafe { self.raw.as_ref() }
    }
}

impl Instance for Lv2 {
    unsafe fn connect(&mut self, port: u32, data: Handle) {
        // SAFETY: The instance owns a live descriptor and buffers match the queried ports.
        unsafe { ((*self.raw().descriptor).connect)(self.raw().handle, port, data) };
    }

    fn activate(&mut self) {
        // SAFETY: All buffers are connected and kept alive through deactivation.
        unsafe {
            if let Some(activate) = (*self.raw().descriptor).activate {
                activate(self.raw().handle)
            }
        }
        self.active = true;
    }

    fn run(&mut self, frames: u32) {
        if let Some(atom) = &mut self.atom {
            atom.reset_output()
        }
        // SAFETY: The activated instance has stable buffers that fit every requested block.
        unsafe { ((*self.raw().descriptor).run)(self.raw().handle, frames) };
    }

    fn configure(&mut self, settings: &PluginSettings) -> Result<(), String> {
        if let Some(path) = &settings.model {
            let path = Path::new(path)
                .canonicalize()
                .map_err(|error| format!("Could not open NAM model: {error}"))?;
            if !path.is_file() {
                return Err("NAM model path must point to a file".into());
            }
            let path = path
                .to_str()
                .and_then(|path| CString::new(path).ok())
                .filter(|path| path.to_bytes_with_nul().len() < 1024)
                .ok_or("NAM needs a UTF-8 model path of at most 1022 bytes")?;
            let Some(atom) = &mut self.atom else {
                return Err("Plugin has no NAM model input".into());
            };
            atom.model_event(&path);
            self.run(1);
            self.atom.as_mut().unwrap().reset_input();
            // SAFETY: This is the published worker interface for the freshly activated NAM instance.
            let worker = unsafe {
                (*self.raw().descriptor)
                    .extension
                    .and_then(|extension| extension(WORKER.as_ptr()).cast::<Worker>().as_ref())
            }
            .ok_or("NAM does not provide a worker interface")?;
            let handle = self.raw().handle;
            // Drain the initial model request and the corresponding cleanup before audio starts.
            for _ in 0..8 {
                let job = std::mem::replace(&mut self.state.jobs.pending, WorkMessage::empty());
                if job.len == 0 {
                    break;
                }
                let mut response = WorkMessage::empty();
                // SAFETY: This instance is not running concurrently and work slots hold valid copied messages.
                unsafe {
                    if (worker.work)(
                        handle,
                        store_message,
                        ptr::from_mut(&mut response).cast(),
                        job.len,
                        job.bytes.as_ptr().cast(),
                    ) != 0
                    {
                        return Err("NAM model worker failed".into());
                    }
                    if response.len != 0 {
                        let deliver = worker.response.ok_or("NAM cannot receive model work")?;
                        if deliver(handle, response.len, response.bytes.as_ptr().cast()) != 0 {
                            return Err("NAM rejected the model".into());
                        }
                    }
                }
            }
            if self.state.jobs.pending.len != 0 || !self.atom.as_ref().unwrap().reports_path(&path)
            {
                return Err("NAM could not load the selected model".into());
            }
            // SAFETY: Worker boundary for the initial configuration run.
            unsafe {
                if let Some(end_run) = worker.end_run {
                    end_run(handle);
                }
            }
        }
        self.state.jobs.staging = false;
        self.state.uris.frozen = true;
        Ok(())
    }
}

impl Drop for Lv2 {
    fn drop(&mut self) {
        // SAFETY: Cleanup is called once, outside processing, with features and buffers still alive.
        unsafe {
            if self.active
                && let Some(deactivate) = (*self.raw().descriptor).deactivate
            {
                deactivate(self.raw().handle);
            }
            (self.world.api.lilv_instance_free)(self.raw.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nam_model_event_contains_one_padded_path_message() {
        let mut state = HostState::new(true);
        let mut atoms = Atoms::new(&mut state.uris);
        let model = c"/models/test.nam";
        atoms.model_event(model);
        let padded = model.to_bytes_with_nul().len().next_multiple_of(8);
        assert_eq!(
            atoms.input[0],
            atom_word((72 + padded) as u32, atoms.sequence)
        );
        assert_eq!(
            atoms.input[3],
            atom_word((48 + padded) as u32, atoms.object)
        );
        assert_eq!(atoms.input[7], atom_word(atoms.model, 0));
        assert_eq!(
            atoms.input[9],
            atom_word(model.to_bytes_with_nul().len() as u32, atoms.path)
        );
        atoms.output.copy_from_slice(&atoms.input);
        assert!(atoms.reports_path(model));
        atoms.reset_input();
        assert_eq!(atoms.input[0], atom_word(8, atoms.sequence));
    }
}
