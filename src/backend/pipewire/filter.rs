use std::{
    cell::UnsafeCell,
    ffi::{CStr, c_void},
    io,
    marker::PhantomData,
    mem::{MaybeUninit, size_of},
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use pipewire::{self as pw, spa::sys as spa, sys};

use crate::{
    APP_NAME,
    audio::{
        ChannelAudio, ChannelProcessor, MixFrame, MixProcessor, MixerAudio, SAMPLE_RATE, Timing,
    },
    dsp::Meter,
    mixer::{BUS_COUNT, MAX_CHANNELS},
    plugins::host::{BLOCK, Rack},
};

const FLOAT_BYTES: usize = size_of::<f32>();

pub fn input_name(index: usize) -> String {
    format!("input_{}", index + 1)
}

pub const BUS_PORT_NAMES: [[&str; 2]; BUS_COUNT] =
    [["bus_a_left", "bus_a_right"], ["bus_b_left", "bus_b_right"]];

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
}

impl<'core> Filter<'core> {
    pub fn new(
        core: &'core pw::core::Core,
        node_name: &str,
        tracks: Vec<(Arc<ChannelAudio>, Rack)>,
        enabled_buses: [bool; BUS_COUNT],
        shared: Arc<MixerAudio>,
        plugin_rate: u32,
    ) -> io::Result<Self> {
        let track_count = tracks.len();
        let mut layout = positions(track_count);
        for (bus, enabled) in enabled_buses.into_iter().enumerate() {
            if enabled {
                for side in 0..2 {
                    layout.push(bus_position(track_count, bus, side));
                }
            }
        }
        let props = pw::properties::properties! {
            "node.name" => node_name,
            "node.description" => APP_NAME,
            "media.name" => APP_NAME,
            "media.type" => "Audio",
            "media.category" => "Capture",
            "media.class" => "Audio/Source",
            "node.virtual" => "true",
            "node.autoconnect" => "false",
            "node.always-process" => "true",
            "priority.session" => "1",
            "audio.channels" => layout.len().to_string(),
            "audio.position" => format!("[ {} ]", layout.join(" ")),
        };
        // SAFETY: This runs on the core's loop thread. PipeWire takes ownership of props.
        let raw = unsafe {
            sys::pw_filter_new(core.as_raw_ptr(), c"TantiWire".as_ptr(), props.into_raw())
        };
        let raw = NonNull::new(raw).ok_or_else(io::Error::last_os_error)?;
        let mut filter = Self {
            raw,
            listener: Box::new(MaybeUninit::zeroed()),
            process_state: Box::new(UnsafeCell::new(Process {
                tracks: Vec::with_capacity(track_count),
                buses: [[None; 2]; BUS_COUNT],
                shared,
                mix: MixProcessor::new(),
                driver: None,
                recovering: false,
                xruns: 0,
                plugin_rate,
            })),
            _core: PhantomData,
            active_inputs: Vec::with_capacity(track_count),
        };
        for (index, ((controls, rack), position)) in tracks.into_iter().zip(&layout).enumerate() {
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
                controls,
                active,
                processor: ChannelProcessor::new(),
                meter: Meter::default(),
                rack,
                samples: Box::new([0.; BLOCK]),
            });
        }
        for (bus, names) in BUS_PORT_NAMES.into_iter().enumerate() {
            if enabled_buses[bus] {
                for (side, name) in names.into_iter().enumerate() {
                    let port = filter.add_port(
                        spa::SPA_DIRECTION_OUTPUT,
                        name,
                        Some(&bus_position(track_count, bus, side)),
                    )?;
                    filter.process_state.get_mut().buses[bus][side] = Some(port);
                }
            }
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
}

fn bus_position(direct: usize, bus: usize, side: usize) -> String {
    let first_aux = if direct > 3 { direct } else { 0 };
    format!("AUX{}", first_aux + bus * 2 + side)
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
    buses: [[Option<NonNull<c_void>>; 2]; BUS_COUNT],
    shared: Arc<MixerAudio>,
    mix: MixProcessor,
    driver: Option<u32>,
    recovering: bool,
    xruns: u64,
    plugin_rate: u32,
}

struct Track {
    input: NonNull<c_void>,
    output: NonNull<c_void>,
    controls: Arc<ChannelAudio>,
    active: Arc<AtomicBool>,
    processor: ChannelProcessor,
    meter: Meter,
    rack: Rack,
    samples: Box<[f32; BLOCK]>,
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
    let reported_rate = clock
        .rate
        .denom
        .checked_div(clock.rate.num)
        .filter(|rate| *rate != 0);
    let rate = reported_rate.unwrap_or(SAMPLE_RATE);
    let mut any_solo = false;
    let mut max_latency = 0;
    for track in &mut state.tracks {
        let timing = track.processor.prepare(&track.controls, rate);
        any_solo |= timing.solo;
        max_latency = max_latency.max(timing.latency);
    }
    let compensation = if state.shared.aligned() {
        max_latency
    } else {
        0
    };
    for track in &mut state.tracks {
        track.processor.finish_prepare(any_solo, compensation);
    }
    let active: [bool; MAX_CHANNELS] = std::array::from_fn(|i| {
        state
            .tracks
            .get(i)
            .is_some_and(|track| track.active.load(Relaxed))
    });
    let mut inputs: [Option<Buffer>; MAX_CHANNELS] = std::array::from_fn(|i| {
        let port = state.tracks.get(i)?.input;
        // SAFETY: Each DSP port belongs to this filter and is dequeued once per cycle.
        unsafe { Buffer::dequeue(port) }
    });
    let mut outputs: [Option<Buffer>; MAX_CHANNELS] = std::array::from_fn(|i| {
        let port = state.tracks.get(i)?.output;
        // SAFETY: Each DSP port belongs to this filter and is dequeued once per cycle.
        unsafe { Buffer::dequeue(port) }
    });
    let mut buses = state.buses.map(|stereo| {
        stereo.map(|port| {
            // SAFETY: Every optional stereo port belongs to this filter.
            unsafe { Buffer::dequeue(port?) }
        })
    });
    let input = inputs
        .each_mut()
        .map(|buffer| buffer.as_mut().and_then(|buffer| buffer.input(frames)));
    let output = outputs
        .each_mut()
        .map(|buffer| buffer.as_mut().and_then(|buffer| buffer.output(frames)));
    let bus_output = buses.each_mut().map(|pair| {
        pair.each_mut()
            .map(|buffer| buffer.as_mut().and_then(|buffer| buffer.output(frames)))
    });
    let tap = state.mix.begin(&state.shared, rate);
    let processing_plugins: [bool; MAX_CHANNELS] = std::array::from_fn(|i| {
        state.tracks.get_mut(i).is_some_and(|track| {
            rate == state.plugin_rate && track.rack.prepare(rate, track.processor.rack_bypassed())
        })
    });
    for start in (0..frames).step_by(BLOCK) {
        let frames_in_block = (frames - start).min(BLOCK);
        for (i, track) in state.tracks.iter_mut().enumerate() {
            if !processing_plugins[i] {
                continue;
            }
            let samples = &mut track.samples[..frames_in_block];
            let buffer = input[i].as_ref().filter(|_| active[i]);
            for (offset, sample) in samples.iter_mut().enumerate() {
                *sample = track
                    .processor
                    .apply_rack(buffer.map_or(0., |buffer| buffer.read(start + offset)));
            }
            track.rack.run(samples);
        }
        for offset in 0..frames_in_block {
            let index = start + offset;
            let mut mix = MixFrame::default();
            for (i, track) in state.tracks.iter_mut().enumerate() {
                let processed = if processing_plugins[i] {
                    track.processor.apply_fader(track.samples[offset])
                } else {
                    let sample = input[i]
                        .as_ref()
                        .filter(|_| active[i])
                        .map_or(0., |buffer| buffer.read(index));
                    track.processor.apply(sample)
                };
                let sample = if active[i] { processed } else { 0. };
                if let Some(buffer) = &output[i] {
                    buffer.write(index, sample);
                }
                track.meter.push(sample);
                mix.add_strip(
                    tap,
                    track.controls.id,
                    sample,
                    track.processor.sends(sample),
                );
            }
            let mixed = state.mix.render_frame(&state.shared, tap, mix);
            for (ports, stereo) in bus_output.iter().zip(mixed) {
                for (port, sample) in ports.iter().zip(stereo) {
                    if let Some(port) = port {
                        port.write(index, sample);
                    }
                }
            }
        }
    }
    for track in &mut state.tracks {
        track
            .controls
            .publish_levels(std::mem::take(&mut track.meter).levels(frames));
    }
    state.mix.finish(&state.shared, frames);
    // SPA_IO_CLOCK_FLAG_XRUN_RECOVER (bit 1) reports a graph recovery in this cycle.
    let recovering = clock.flags & (1 << 1) != 0;
    if recovering && (!state.recovering || state.driver != Some(clock.id)) {
        state.xruns = state.xruns.saturating_add(1);
    }
    state.recovering = recovering;
    state.driver = Some(clock.id);
    if let Some(rate) = reported_rate {
        state.shared.publish_timing(Timing {
            rate,
            quantum: frames as u32,
            dsp_frames: max_latency,
            graph_delay: Some(clock.delay),
            xruns: Some(state.xruns),
        });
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
