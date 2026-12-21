mod filter;
mod graph;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    rc::Rc,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use pipewire::{
    self as pw,
    context::ContextBox,
    core::Core,
    link::{Link, LinkListener, LinkState},
    loop_::Timeout,
    main_loop::MainLoopBox,
    proxy::{ProxyListener, ProxyT},
};

use crate::{audio::ChannelAudio, mixer::PortKey};
use filter::{Filter, input_name};
use graph::{Graph, SOURCE_NODE_PREFIX, resolve};

pub use graph::InputPort;

const POLL_INTERVAL: Duration = Duration::from_millis(60);
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
static PIPEWIRE_INIT: Once = Once::new();

pub struct Route {
    pub channel_id: u64,
    pub input: Option<PortKey>,
    pub audio: Arc<ChannelAudio>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteState {
    Off,
    Missing,
    Connecting,
    Linked,
    Failed(String),
}

#[derive(PartialEq, Eq)]
pub struct Snapshot {
    pub message: String,
    pub connected: bool,
    pub source_channels: Option<usize>,
    pub rate: Option<u32>,
    pub devices: usize,
    pub inputs: Vec<InputPort>,
    pub routes: HashMap<u64, RouteState>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            message: "Connecting to PipeWire".into(),
            connected: false,
            source_channels: None,
            rate: None,
            devices: 0,
            inputs: Vec::new(),
            routes: HashMap::new(),
        }
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    requested: Mutex<Option<Vec<Route>>>,
    snapshot: Mutex<Arc<Snapshot>>,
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
            .name("pipewire-control".into())
            .spawn(move || run(&worker_shared))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn set_channels(&self, routes: Vec<Route>) {
        *self.shared.requested.lock().expect("PipeWire routes lock") = Some(routes);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.shared
            .snapshot
            .lock()
            .expect("PipeWire snapshot lock")
            .clone()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn publish(shared: &Shared, next: Snapshot) {
    let mut snapshot = shared.snapshot.lock().expect("PipeWire snapshot lock");
    if **snapshot != next {
        *snapshot = Arc::new(next);
    }
}

fn run(shared: &Shared) {
    PIPEWIRE_INIT.call_once(pw::init);
    let name = format!("{SOURCE_NODE_PREFIX}{}", std::process::id());
    let mut desired = Vec::new();
    while !shared.stop.load(Relaxed) {
        let result = session(shared, &mut desired, &name);
        for route in &desired {
            route.audio.publish_levels(Default::default());
        }
        if let Err(message) = result {
            publish(
                shared,
                Snapshot {
                    message: format!("{message}. Retrying…"),
                    ..Snapshot::default()
                },
            );
            if !shared.stop.load(Relaxed) {
                thread::park_timeout(RETRY_INTERVAL);
            }
        }
    }
}

fn session(shared: &Shared, desired: &mut Vec<Route>, name: &str) -> Result<(), String> {
    let main_loop = MainLoopBox::new(None)
        .map_err(|error| format!("Could not create PipeWire loop: {error}"))?;
    let loop_ = main_loop.loop_();
    let context = ContextBox::new(loop_, None)
        .map_err(|error| format!("Could not create PipeWire context: {error}"))?;
    let core = context
        .connect(None)
        .map_err(|error| format!("Could not connect to PipeWire: {error}"))?;
    let registry = core
        .get_registry()
        .map_err(|error| format!("Could not open PipeWire registry: {error}"))?;
    let graph = Rc::new(RefCell::new(Graph::default()));
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let graph = Rc::clone(&graph);
            move |object| graph.borrow_mut().add(object)
        })
        .global_remove({
            let graph = Rc::clone(&graph);
            move |id| graph.borrow_mut().remove(id)
        })
        .register();
    let ready = Rc::new(Cell::new(false));
    let disconnected = Rc::new(RefCell::new(None));
    let seq = core.sync(0).map_err(|error| error.to_string())?;
    let _core_listener = core
        .add_listener_local()
        .done({
            let ready = Rc::clone(&ready);
            move |id, done| {
                if id == pw::sys::PW_ID_CORE && done == seq {
                    ready.set(true);
                }
            }
        })
        .error({
            let disconnected = Rc::clone(&disconnected);
            move |id, _, _, message| {
                if id == pw::sys::PW_ID_CORE {
                    *disconnected.borrow_mut() = Some(message.to_owned());
                }
            }
        })
        .register();
    let handshake = Instant::now();
    let mut current_tracks = Vec::new();
    let mut filter = None;
    let mut links = HashMap::new();
    let mut filter_error = None;
    let mut try_filter_at = Instant::now();

    while !shared.stop.load(Relaxed) {
        let result = loop_.iterate(Timeout::Finite(POLL_INTERVAL));
        if let Some(error) = disconnected.borrow_mut().take() {
            return Err(format!("PipeWire connection lost: {error}"));
        }
        // The loop may be interrupted by a signal. Other errors require a fresh connection.
        if result < 0 && io::Error::from_raw_os_error(-result).kind() != io::ErrorKind::Interrupted
        {
            return Err(format!(
                "PipeWire loop stopped: {}",
                io::Error::from_raw_os_error(-result)
            ));
        }
        if let Some(routes) = shared
            .requested
            .lock()
            .expect("PipeWire routes lock")
            .take()
        {
            *desired = routes;
        }
        if !ready.get() {
            if handshake.elapsed() >= Duration::from_secs(3) {
                return Err("PipeWire did not respond to registry synchronization".into());
            }
            continue;
        }

        let track_ids: Vec<_> = desired.iter().map(|route| route.channel_id).collect();
        if track_ids != current_tracks {
            links.clear();
            filter = None;
            filter_error = None;
            try_filter_at = Instant::now();
            current_tracks = track_ids;
            for route in desired.iter() {
                route.audio.publish_levels(Default::default());
            }
        }
        if let Some(error) = filter.as_ref().and_then(Filter::error) {
            links.clear();
            filter = None;
            filter_error = Some(error);
            try_filter_at = Instant::now() + RETRY_INTERVAL;
            for route in desired.iter() {
                route.audio.publish_levels(Default::default());
            }
        }
        if filter.is_none() && !desired.is_empty() && Instant::now() >= try_filter_at {
            let controls: Vec<_> = desired
                .iter()
                .map(|route| Arc::clone(&route.audio))
                .collect();
            match Filter::new(&core, name, &controls) {
                Ok(source) => {
                    filter = Some(source);
                    filter_error = None;
                }
                Err(error) => {
                    filter_error = Some(error.to_string());
                    try_filter_at = Instant::now() + RETRY_INTERVAL;
                }
            }
        }

        let graph = graph.borrow();
        let inputs = graph.inputs();
        let mut states = HashMap::new();
        for (index, route) in desired.iter().enumerate() {
            let source = filter.as_ref().and_then(Filter::node_id);
            let target = source.and_then(|node| {
                graph
                    .input_port_id(node, &input_name(index))
                    .map(|port| (node, port))
            });
            let status = reconcile(&core, &mut links, route, &inputs, target);
            if let Some(filter) = &filter {
                filter.set_input_active(index, status == RouteState::Linked);
            }
            if status != RouteState::Linked {
                route.audio.publish_levels(Default::default());
            }
            states.insert(route.channel_id, status);
        }
        let source_channels = filter
            .as_ref()
            .and_then(Filter::node_id)
            .filter(|&id| graph.published(id, name, desired.len()))
            .map(|_| desired.len());
        publish(
            shared,
            Snapshot {
                message: filter_error.as_ref().map_or_else(
                    || "PipeWire connected".into(),
                    |error| format!("Virtual source error: {error}"),
                ),
                connected: true,
                source_channels,
                rate: filter.as_ref().and_then(Filter::rate),
                devices: graph.device_count(),
                inputs,
                routes: states,
            },
        );
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Endpoints {
    source: (u32, u32),
    target: (u32, u32),
}

struct RouteLink {
    endpoints: Endpoints,
    created: Instant,
    state: Rc<RefCell<RouteState>>,
    _proxy_watch: Option<ProxyListener>,
    _info_watch: Option<LinkListener>,
    _link: Option<Link>,
}

impl RouteLink {
    fn create(core: &Core, endpoints: Endpoints) -> Self {
        let props = pw::properties::properties! {
            "link.output.node" => endpoints.source.0.to_string(),
            "link.output.port" => endpoints.source.1.to_string(),
            "link.input.node" => endpoints.target.0.to_string(),
            "link.input.port" => endpoints.target.1.to_string(),
            "object.linger" => "false",
        };
        let state = Rc::new(RefCell::new(RouteState::Connecting));
        let mut result = Self {
            endpoints,
            created: Instant::now(),
            state,
            _proxy_watch: None,
            _info_watch: None,
            _link: None,
        };
        match core.create_object::<Link>("link-factory", &props) {
            Ok(link) => {
                result._proxy_watch = Some(
                    link.upcast_ref()
                        .add_listener_local()
                        .removed({
                            let state = Rc::clone(&result.state);
                            move || {
                                let mut state = state.borrow_mut();
                                if !matches!(*state, RouteState::Failed(_)) {
                                    *state =
                                        RouteState::Failed("PipeWire removed the route".into());
                                }
                            }
                        })
                        .error({
                            let state = Rc::clone(&result.state);
                            move |_, _, message| {
                                *state.borrow_mut() = RouteState::Failed(message.to_owned())
                            }
                        })
                        .register(),
                );
                result._info_watch = Some(
                    link.add_listener_local()
                        .info({
                            let state = Rc::clone(&result.state);
                            move |info| {
                                *state.borrow_mut() = match info.state() {
                                    LinkState::Active => RouteState::Linked,
                                    LinkState::Error(error) => RouteState::Failed(error.to_owned()),
                                    LinkState::Unlinked => {
                                        RouteState::Failed("Route is unlinked".into())
                                    }
                                    _ => RouteState::Connecting,
                                };
                            }
                        })
                        .register(),
                );
                result._link = Some(link);
            }
            Err(error) => *result.state.borrow_mut() = RouteState::Failed(error.to_string()),
        }
        result
    }
}

fn reconcile(
    core: &Core,
    links: &mut HashMap<u64, RouteLink>,
    route: &Route,
    inputs: &[InputPort],
    target: Option<(u32, u32)>,
) -> RouteState {
    let id = route.channel_id;
    let Some(key) = &route.input else {
        links.remove(&id);
        return RouteState::Off;
    };
    let Some(input) = resolve(inputs, key) else {
        links.remove(&id);
        return RouteState::Missing;
    };
    let Some(target) = target else {
        links.remove(&id);
        return RouteState::Connecting;
    };

    let endpoints = Endpoints {
        source: (input.node_id, input.port_id),
        target,
    };
    if let Some(link) = links.get(&id) {
        let state = link.state.borrow();
        let retry =
            matches!(*state, RouteState::Failed(_)) && link.created.elapsed() >= RETRY_INTERVAL;
        if link.endpoints == endpoints && !retry {
            return state.clone();
        }
    }
    // Drop the previous non-lingering link before requesting another one for this input.
    links.remove(&id);
    let link = RouteLink::create(core, endpoints);
    let state = link.state.borrow().clone();
    links.insert(id, link);
    state
}
