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

use crate::{
    audio::{ChannelAudio, MixerAudio, SAMPLE_RATE},
    mixer::{BUS_COUNT, PortKey},
    plugins::{PluginSettings, host},
};
use filter::{BUS_PORT_NAMES, Filter, input_name};
use graph::{Graph, SOURCE_NODE_PREFIX, resolve};

pub use graph::{InputPort, StereoSink};

const POLL_INTERVAL: Duration = Duration::from_millis(60);
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
const LINK_TIMEOUT: Duration = Duration::from_secs(3);
static PIPEWIRE_INIT: Once = Once::new();

pub struct Route {
    pub channel_id: u64,
    pub input: Option<PortKey>,
    pub audio: Arc<ChannelAudio>,
    pub plugins: Vec<PluginSettings>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MonitorTarget {
    pub bus: usize,
    pub sink: String,
}

#[derive(Default)]
pub struct Configuration {
    pub routes: Vec<Route>,
    pub buses: [bool; BUS_COUNT],
    pub monitor: Option<MonitorTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteState {
    Off,
    Missing,
    Connecting,
    Paused,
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
    pub sinks: Vec<StereoSink>,
    pub monitor: RouteState,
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
            sinks: Vec::new(),
            monitor: RouteState::Off,
        }
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    requested: Mutex<Option<Configuration>>,
    snapshot: Mutex<Arc<Snapshot>>,
    mix: Arc<MixerAudio>,
}

pub struct Engine {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(mix: Arc<MixerAudio>) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            requested: Mutex::new(None),
            snapshot: Mutex::new(Arc::new(Snapshot::default())),
            mix,
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("pipewire-control".into())
            .spawn(move || run(&worker_shared))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn configure(&self, configuration: Configuration) {
        *self.shared.requested.lock().expect("PipeWire routes lock") = Some(configuration);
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
    let mut desired = Configuration::default();
    while !shared.stop.load(Relaxed) {
        let result = session(shared, &mut desired, &name);
        shared.mix.clear();
        for route in &desired.routes {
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

fn session(shared: &Shared, desired: &mut Configuration, name: &str) -> Result<(), String> {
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
    let mut current_tracks: Vec<(u64, Vec<PluginSettings>)> = Vec::new();
    let mut current_buses = [false; BUS_COUNT];
    let mut plugin_rate = SAMPLE_RATE;
    let mut plugin_errors = String::new();
    let mut filter = None;
    let mut links = HashMap::new();
    let mut monitor_links = [None, None];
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

        let active_plugins = desired
            .routes
            .iter()
            .flat_map(|route| &route.plugins)
            .any(|plugin| plugin.enabled);
        let rate = shared
            .mix
            .timing()
            .map_or(plugin_rate, |timing| timing.rate);
        if !desired
            .routes
            .iter()
            .map(|route| (route.channel_id, &route.plugins))
            .eq(current_tracks.iter().map(|(id, plugins)| (*id, plugins)))
            || desired.buses != current_buses
            || (active_plugins && rate != plugin_rate)
        {
            monitor_links = [None, None];
            links.clear();
            filter = None;
            shared.mix.clear();
            filter_error = None;
            try_filter_at = Instant::now();
            current_tracks = desired
                .routes
                .iter()
                .map(|route| (route.channel_id, route.plugins.clone()))
                .collect();
            current_buses = desired.buses;
            plugin_rate = rate;
            for route in &desired.routes {
                route.audio.publish_levels(Default::default());
            }
        }
        if let Some(error) = filter.as_ref().and_then(Filter::error) {
            monitor_links = [None, None];
            links.clear();
            filter = None;
            shared.mix.clear();
            filter_error = Some(error);
            try_filter_at = Instant::now() + RETRY_INTERVAL;
            for route in &desired.routes {
                route.audio.publish_levels(Default::default());
            }
        }
        if filter.is_none() && !desired.routes.is_empty() && Instant::now() >= try_filter_at {
            let catalog = active_plugins.then(host::Catalog::scan);
            let mut errors = Vec::new();
            let tracks = desired
                .routes
                .iter()
                .enumerate()
                .map(|(index, route)| {
                    let (rack, failures) = catalog
                        .as_ref()
                        .map(|catalog| catalog.prepare(&route.plugins, plugin_rate))
                        .unwrap_or_default();
                    errors.extend(
                        failures
                            .into_iter()
                            .map(|error| format!("Strip {}: {error}", index + 1)),
                    );
                    (Arc::clone(&route.audio), rack)
                })
                .collect();
            plugin_errors = errors.join(" · ");
            match Filter::new(
                &core,
                name,
                tracks,
                desired.buses,
                Arc::clone(&shared.mix),
                plugin_rate,
            ) {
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
        let source = filter.as_ref().and_then(Filter::node_id);
        for (index, route) in desired.routes.iter().enumerate() {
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
        let output_count =
            desired.routes.len() + 2 * desired.buses.iter().filter(|&&enabled| enabled).count();
        let source_channels = source
            .filter(|&id| graph.published(id, name, output_count))
            .map(|_| output_count);
        let sinks = graph.stereo_sinks();
        let monitor = monitor_status(
            &core,
            &graph,
            &sinks,
            source,
            desired.monitor.as_ref(),
            &mut monitor_links,
        );
        publish(
            shared,
            Snapshot {
                message: filter_error.as_ref().map_or_else(
                    || {
                        if plugin_errors.is_empty() {
                            "PipeWire connected".into()
                        } else {
                            plugin_errors.clone()
                        }
                    },
                    |error| format!("Virtual source error: {error}"),
                ),
                connected: true,
                source_channels,
                rate: shared.mix.timing().map(|timing| timing.rate),
                devices: graph.device_count(),
                inputs,
                routes: states,
                sinks,
                monitor,
            },
        );
    }
    Ok(())
}

fn monitor_status(
    core: &Core,
    graph: &Graph,
    sinks: &[StereoSink],
    source: Option<u32>,
    target: Option<&MonitorTarget>,
    links: &mut [Option<RouteLink>; 2],
) -> RouteState {
    let Some(target) = target else {
        *links = [None, None];
        return RouteState::Off;
    };
    let mut candidates = sinks.iter().filter(|sink| sink.name == target.sink);
    let Some(sink) = candidates.next().filter(|_| candidates.next().is_none()) else {
        *links = [None, None];
        return RouteState::Missing;
    };
    let Some(source) = source else {
        *links = [None, None];
        return RouteState::Connecting;
    };
    let [left, right] = BUS_PORT_NAMES[target.bus].map(|name| graph.output_port_id(source, name));
    let (Some(left), Some(right)) = (left, right) else {
        *links = [None, None];
        return RouteState::Connecting;
    };
    let mut status = RouteState::Linked;
    for (index, port) in [left, right].into_iter().enumerate() {
        let endpoints = Endpoints {
            source: (source, port),
            target: (sink.node_id, sink.ports[index]),
        };
        if !links[index]
            .as_ref()
            .is_some_and(|link| link.keep(endpoints))
        {
            links[index] = None;
            links[index] = Some(RouteLink::create(core, endpoints));
        }
        if let Some(link) = &links[index] {
            match &link.progress.borrow().state {
                RouteState::Failed(error) => status = RouteState::Failed(error.clone()),
                RouteState::Linked => {}
                RouteState::Paused if status == RouteState::Linked => status = RouteState::Paused,
                RouteState::Paused => {}
                _ if !matches!(status, RouteState::Failed(_)) => status = RouteState::Connecting,
                _ => {}
            }
        }
    }
    status
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Endpoints {
    source: (u32, u32),
    target: (u32, u32),
}

struct LinkProgress {
    state: RouteState,
    since: Instant,
}

impl LinkProgress {
    fn update(&mut self, state: RouteState) {
        if self.state != state {
            self.state = state;
            self.since = Instant::now();
        }
    }

    fn should_retry(&self) -> bool {
        match self.state {
            RouteState::Connecting => self.since.elapsed() >= LINK_TIMEOUT,
            RouteState::Failed(_) => self.since.elapsed() >= RETRY_INTERVAL,
            _ => false,
        }
    }
}

struct RouteLink {
    endpoints: Endpoints,
    progress: Rc<RefCell<LinkProgress>>,
    _proxy_watch: Option<ProxyListener>,
    _info_watch: Option<LinkListener>,
    _link: Option<Link>,
}

impl RouteLink {
    fn keep(&self, endpoints: Endpoints) -> bool {
        self.endpoints == endpoints && !self.progress.borrow().should_retry()
    }

    fn create(core: &Core, endpoints: Endpoints) -> Self {
        let props = pw::properties::properties! {
            "link.output.node" => endpoints.source.0.to_string(),
            "link.output.port" => endpoints.source.1.to_string(),
            "link.input.node" => endpoints.target.0.to_string(),
            "link.input.port" => endpoints.target.1.to_string(),
            "object.linger" => "false",
        };
        let mut result = Self {
            endpoints,
            progress: Rc::new(RefCell::new(LinkProgress {
                state: RouteState::Connecting,
                since: Instant::now(),
            })),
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
                            let progress = Rc::clone(&result.progress);
                            move || {
                                let mut progress = progress.borrow_mut();
                                if !matches!(progress.state, RouteState::Failed(_)) {
                                    progress.update(RouteState::Failed(
                                        "PipeWire removed the route".into(),
                                    ));
                                }
                            }
                        })
                        .error({
                            let progress = Rc::clone(&result.progress);
                            move |_, _, message| {
                                progress
                                    .borrow_mut()
                                    .update(RouteState::Failed(message.to_owned()))
                            }
                        })
                        .register(),
                );
                result._info_watch = Some(
                    link.add_listener_local()
                        .info({
                            let progress = Rc::clone(&result.progress);
                            move |info| {
                                let state = match info.state() {
                                    LinkState::Active => RouteState::Linked,
                                    LinkState::Paused => RouteState::Paused,
                                    LinkState::Error(error) => RouteState::Failed(error.to_owned()),
                                    LinkState::Unlinked => {
                                        RouteState::Failed("Route is unlinked".into())
                                    }
                                    _ => RouteState::Connecting,
                                };
                                progress.borrow_mut().update(state);
                            }
                        })
                        .register(),
                );
                result._link = Some(link);
            }
            Err(error) => result
                .progress
                .borrow_mut()
                .update(RouteState::Failed(error.to_string())),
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
    if let Some(link) = links.get(&id).filter(|link| link.keep(endpoints)) {
        return link.progress.borrow().state.clone();
    }
    // Drop the previous non-lingering link before requesting another one for this input.
    links.remove(&id);
    let link = RouteLink::create(core, endpoints);
    let state = link.progress.borrow().state.clone();
    links.insert(id, link);
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_stalled_links_but_keeps_paused_and_active_links() {
        let mut progress = LinkProgress {
            state: RouteState::Connecting,
            since: Instant::now() - LINK_TIMEOUT,
        };
        assert!(progress.should_retry());
        progress.update(RouteState::Paused);
        progress.since = Instant::now() - LINK_TIMEOUT;
        assert!(!progress.should_retry());
        progress.update(RouteState::Linked);
        progress.since = Instant::now() - LINK_TIMEOUT;
        assert!(!progress.should_retry());
        progress.update(RouteState::Failed("Disconnected".into()));
        assert!(!progress.should_retry());
        progress.since = Instant::now() - RETRY_INTERVAL;
        assert!(progress.should_retry());
    }
}
