use std::{
    cell::UnsafeCell,
    ffi::{CStr, c_void},
    io,
    marker::PhantomData,
    mem::{MaybeUninit, size_of},
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
};

use pipewire::{self as pw, spa::sys as spa, sys};

use crate::{
    audio::{ChannelAudio, ChannelProcessor, SAMPLE_RATE},
    dsp::Meter,
};

pub const SOURCE_DESCRIPTION: &str = "Linux Studio Mixer";
const FLOAT_BYTES: usize = size_of::<f32>();

pub fn input_name(index: usize) -> String {
    format!("input_{}", index + 1)
}

fn positions(count: usize) -> Vec<String> {
    match count {
        1 => vec!["MONO".into()],
        2 => ["FL", "FR"].map(String::from).to_vec(),
        3 => ["FL", "FR", "FC"].map(String::from).to_vec(),
        _ => (0..count).map(|index| format!("AUX{index}")).collect(),
    }
}

pub struct Filter<'core> {
    raw: NonNull<sys::pw_filter>,
    listener: Box<MaybeUninit<spa::spa_hook>>,
    process_state: Box<UnsafeCell<Process>>,
    _core: PhantomData<&'core pw::core::Core>,
    active_inputs: Vec<Arc<AtomicBool>>,
    rate: Arc<AtomicU32>,
}

impl<'core> Filter<'core> {
    pub fn new(
        core: &'core pw::core::Core,
        node_name: &str,
        controls: &[Arc<ChannelAudio>],
    ) -> io::Result<Self> {
        let layout = positions(controls.len());
        let props = pw::properties::properties! {
            "node.name" => node_name,
            "node.description" => SOURCE_DESCRIPTION,
            "media.name" => SOURCE_DESCRIPTION,
            "media.type" => "Audio",
            "media.category" => "Capture",
            "media.class" => "Audio/Source",
            "node.virtual" => "true",
            "node.autoconnect" => "false",
            "node.always-process" => "true",
            "priority.session" => "1",
            "audio.channels" => controls.len().to_string(),
            "audio.position" => format!("[ {} ]", layout.join(" ")),
        };
        // SAFETY: This runs on the core's loop thread. PipeWire takes ownership of props.
        let raw = unsafe {
            sys::pw_filter_new(
                core.as_raw_ptr(),
                c"Linux Studio Mixer".as_ptr(),
                props.into_raw(),
            )
        };
        let raw = NonNull::new(raw).ok_or_else(io::Error::last_os_error)?;
        let rate = Arc::new(AtomicU32::new(0));
        let mut filter = Self {
            raw,
            listener: Box::new(MaybeUninit::zeroed()),
            process_state: Box::new(UnsafeCell::new(Process {
                tracks: Vec::with_capacity(controls.len()),
                rate: Arc::clone(&rate),
            })),
            _core: PhantomData,
            active_inputs: Vec::with_capacity(controls.len()),
            rate,
        };
        for (index, (controls, position)) in controls.iter().zip(&layout).enumerate() {
            let input = filter.add_port(spa::SPA_DIRECTION_INPUT, &input_name(index), None)?;
            let output = filter.add_port(
                spa::SPA_DIRECTION_OUTPUT,
                &format!("output_{}", index + 1),
                Some(position),
            )?;
            let active = Arc::new(AtomicBool::new(false));
            filter.active_inputs.push(Arc::clone(&active));
            filter.process_state.get_mut().tracks.push(Track {
                input,
                output,
                controls: Arc::clone(controls),
                active,
                processor: ChannelProcessor::new(),
            });
        }
        // Set up all callback data before connecting. The graph thread owns it until destruction.
        // SAFETY: The hook, callback data and event table stay alive until pw_filter_destroy
        // has stopped processing. All ports above belong to this filter.
        unsafe {
            sys::pw_filter_add_listener(
                raw.as_ptr(),
                filter.listener.as_mut_ptr(),
                &EVENTS,
                filter.process_state.get().cast(),
            );
            result(sys::pw_filter_connect(
                raw.as_ptr(),
                sys::pw_filter_flags_PW_FILTER_FLAG_RT_PROCESS,
                ptr::null_mut(),
                0,
            ))?;
        }
        Ok(filter)
    }

    fn add_port(
        &self,
        direction: spa::spa_direction,
        name: &str,
        position: Option<&str>,
    ) -> io::Result<NonNull<c_void>> {
        let mut props = pw::properties::properties! {
            "format.dsp" => "32 bit float mono audio",
            "port.name" => name,
        };
        if let Some(position) = position {
            props.insert("audio.channel", position);
        }
        // SAFETY: The unconnected filter is live, and PipeWire takes ownership of props.
        let port = unsafe {
            sys::pw_filter_add_port(
                self.raw.as_ptr(),
                direction,
                sys::pw_filter_port_flags_PW_FILTER_PORT_FLAG_MAP_BUFFERS,
                1,
                props.into_raw(),
                ptr::null_mut(),
                0,
            )
        };
        NonNull::new(port).ok_or_else(io::Error::last_os_error)
    }

    pub fn node_id(&self) -> Option<u32> {
        // SAFETY: The filter is owned by self and is accessible on its control thread.
        let id = unsafe { sys::pw_filter_get_node_id(self.raw.as_ptr()) };
        (id != pw::constants::ID_ANY).then_some(id)
    }

    pub fn error(&self) -> Option<String> {
        let mut message = ptr::null();
        // SAFETY: PipeWire owns the error string and it is copied on the control thread.
        unsafe {
            let state = sys::pw_filter_get_state(self.raw.as_ptr(), &mut message);
            (state == sys::pw_filter_state_PW_FILTER_STATE_ERROR).then(|| {
                if message.is_null() {
                    "Unknown PipeWire filter error".into()
                } else {
                    CStr::from_ptr(message).to_string_lossy().into_owned()
                }
            })
        }
    }

    pub fn set_input_active(&self, index: usize, active: bool) {
        self.active_inputs[index].store(active, Relaxed);
    }

    pub fn rate(&self) -> Option<u32> {
        match self.rate.load(Relaxed) {
            0 => None,
            rate => Some(rate),
        }
    }
}

impl Drop for Filter<'_> {
    fn drop(&mut self) {
        // SAFETY: Called once on the control thread. Destroying the filter synchronizes
        // with its data loop before freeing ports and removing the listener.
        unsafe { sys::pw_filter_destroy(self.raw.as_ptr()) };
    }
}

fn result(code: i32) -> io::Result<()> {
    if code < 0 {
        Err(io::Error::from_raw_os_error(-code))
    } else {
        Ok(())
    }
}

struct Process {
    tracks: Vec<Track>,
    rate: Arc<AtomicU32>,
}

struct Track {
    input: NonNull<c_void>,
    output: NonNull<c_void>,
    controls: Arc<ChannelAudio>,
    active: Arc<AtomicBool>,
    processor: ChannelProcessor,
}

static EVENTS: sys::pw_filter_events = sys::pw_filter_events {
    version: sys::PW_VERSION_FILTER_EVENTS,
    process: Some(process),
    // SAFETY: The remaining C event slots are nullable function pointers.
    ..unsafe { std::mem::zeroed() }
};

unsafe extern "C" fn process(data: *mut c_void, position: *mut spa::spa_io_position) {
    // SAFETY: The listener registers a stable Process allocation. Only the data-loop
    // callback accesses it after activation, and PipeWire serializes callbacks for a node.
    let state = unsafe { &mut *data.cast::<Process>() };
    // SAFETY: PipeWire provides the position for this graph cycle. It can be null.
    let Some(position) = (unsafe { position.as_ref() }) else {
        return;
    };
    let clock = &position.clock;
    let Ok(frames) = usize::try_from(clock.duration) else {
        return;
    };
    if frames == 0 || frames > u32::MAX as usize / FLOAT_BYTES {
        return;
    }
    let rate = clock
        .rate
        .denom
        .checked_div(clock.rate.num)
        .filter(|rate| *rate != 0);
    if let Some(rate) = rate {
        state.rate.store(rate, Relaxed);
    }
    for track in &mut state.tracks {
        track
            .processor
            .prepare(&track.controls, rate.unwrap_or(SAMPLE_RATE));
        // SAFETY: These DSP ports belong to this filter and are valid through the callback.
        let mut input = unsafe { Buffer::dequeue(track.input) };
        let mut output = unsafe { Buffer::dequeue(track.output) };
        let active = track.active.load(Relaxed);
        let input = input
            .as_mut()
            .and_then(|buffer| buffer.input(frames))
            .filter(|_| active);
        let output = output.as_mut().and_then(|buffer| buffer.output(frames));
        let mut meter = Meter::default();
        for frame in 0..frames {
            let sample = input.as_ref().map_or(0.0, |buffer| buffer.read(frame));
            let processed = track.processor.apply(sample);
            let sample = if active { processed } else { 0. };
            if let Some(buffer) = &output {
                buffer.write(frame, sample);
            }
            meter.push(sample);
        }
        track.controls.publish_levels(meter.levels(frames));
    }
}

struct Buffer {
    port: NonNull<c_void>,
    raw: NonNull<sys::pw_buffer>,
}

impl Buffer {
    unsafe fn dequeue(port: NonNull<c_void>) -> Option<Self> {
        // SAFETY: The caller owns the current process cycle for this live port.
        let raw = NonNull::new(unsafe { sys::pw_filter_dequeue_buffer(port.as_ptr()) })?;
        Some(Self { port, raw })
    }

    fn data(&mut self) -> Option<(&mut spa::spa_data, NonNull<u8>)> {
        // SAFETY: PipeWire lends the dequeued buffer until we queue it again in Drop.
        unsafe {
            let buffer = self.raw.as_ref().buffer.as_mut()?;
            if buffer.n_datas == 0 {
                return None;
            }
            let data = buffer.datas.as_mut()?;
            let ptr = NonNull::new(data.data.cast())?;
            Some((data, ptr))
        }
    }

    fn input(&mut self, clock_frames: usize) -> Option<Samples<'_>> {
        let (data, bytes) = self.data()?;
        // SAFETY: The chunk belongs to the dequeued data plane and may be null.
        let chunk = unsafe { data.chunk.as_ref() }?;
        if data.maxsize == 0
            || chunk.flags & spa::SPA_CHUNK_FLAG_EMPTY as i32 != 0
            || (chunk.stride != 0 && chunk.stride != FLOAT_BYTES as i32)
        {
            return None;
        }
        let offset = chunk.offset % data.maxsize;
        let size = chunk.size.min(data.maxsize - offset) as usize;
        // SAFETY: The byte offset is less than the mapped capacity.
        let bytes = unsafe { bytes.add(offset as usize) };
        Some(Samples {
            bytes,
            frames: (size / FLOAT_BYTES).min(clock_frames),
            _lifetime: PhantomData,
        })
    }

    fn output(&mut self, clock_frames: usize) -> Option<Samples<'_>> {
        let (data, bytes) = self.data()?;
        // SAFETY: The chunk belongs to this output data plane until the end of the cycle.
        let chunk = unsafe { data.chunk.as_mut() }?;
        let frames = (data.maxsize as usize / FLOAT_BYTES).min(clock_frames);
        chunk.offset = 0;
        chunk.stride = FLOAT_BYTES as i32;
        chunk.size = (frames * FLOAT_BYTES) as u32;
        chunk.flags = 0;
        Some(Samples {
            bytes,
            frames,
            _lifetime: PhantomData,
        })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: The buffer was dequeued from this port and is returned exactly once.
        unsafe { sys::pw_filter_queue_buffer(self.port.as_ptr(), self.raw.as_ptr()) };
    }
}

// Input and output memory can alias in a PipeWire graph. Use raw sample access so
// no overlapping Rust slices are constructed. Read each sample before writing it.
struct Samples<'a> {
    bytes: NonNull<u8>,
    frames: usize,
    _lifetime: PhantomData<&'a Buffer>,
}

impl Samples<'_> {
    fn read(&self, frame: usize) -> f32 {
        if frame >= self.frames {
            return 0.0;
        }
        // SAFETY: The sample falls within the validated, still-dequeued data plane.
        unsafe {
            self.bytes
                .as_ptr()
                .add(frame * FLOAT_BYTES)
                .cast::<f32>()
                .read_unaligned()
        }
    }

    fn write(&self, frame: usize, sample: f32) {
        if frame < self.frames {
            // SAFETY: The sample falls within the validated, still-dequeued output plane.
            unsafe {
                self.bytes
                    .as_ptr()
                    .add(frame * FLOAT_BYTES)
                    .cast::<f32>()
                    .write_unaligned(sample)
            };
        }
    }
}
