use std::collections::HashMap;

use pipewire::{registry::GlobalObject, spa::utils::dict::DictRef, types::ObjectType};

use crate::mixer::{MAX_PORT_NAME_BYTES, PortKey};

pub const SOURCE_NODE_PREFIX: &str = "linux-studio-mixer.source.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputPort {
    pub key: PortKey,
    pub label: String,
    pub node_id: u32,
    pub port_id: u32,
}

struct Node {
    name: String,
    description: Option<String>,
    media_class: String,
    device_id: Option<u32>,
}

struct Port {
    node_id: u32,
    name: String,
    output: bool,
}

#[derive(Default)]
pub struct Graph {
    devices: HashMap<u32, String>,
    nodes: HashMap<u32, Node>,
    ports: HashMap<u32, Port>,
}

impl Graph {
    pub fn add(&mut self, object: &GlobalObject<&DictRef>) {
        if let Some(props) = object.props {
            self.add_object(object.id, object.type_.clone(), |key| props.get(key));
        }
    }

    fn add_object<'a>(&mut self, id: u32, kind: ObjectType, get: impl Fn(&str) -> Option<&'a str>) {
        match kind {
            ObjectType::Device => {
                if get("media.class") == Some("Audio/Device") {
                    let name = get("device.description").or_else(|| get("device.name"));
                    self.devices
                        .insert(id, name.unwrap_or("Audio device").into());
                }
            }
            ObjectType::Node => {
                if let Some(name) = get("node.name").filter(|name| stable_name(name)) {
                    self.nodes.insert(
                        id,
                        Node {
                            name: name.into(),
                            description: get("node.description")
                                .or_else(|| get("node.nick"))
                                .map(str::to_owned),
                            media_class: get("media.class").unwrap_or_default().into(),
                            device_id: get("device.id").and_then(|id| id.parse().ok()),
                        },
                    );
                }
            }
            ObjectType::Port => {
                if let (Some(node_id), Some(name), Some(direction)) = (
                    get("node.id").and_then(|id| id.parse().ok()),
                    get("port.name").filter(|name| stable_name(name)),
                    get("port.direction"),
                ) && matches!(direction, "in" | "out")
                {
                    self.ports.insert(
                        id,
                        Port {
                            node_id,
                            name: name.into(),
                            output: direction == "out",
                        },
                    );
                }
            }
            _ => {}
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.devices.remove(&id);
        if self.nodes.remove(&id).is_some() {
            self.ports.retain(|_, port| port.node_id != id);
        }
        self.ports.remove(&id);
    }

    pub fn device_count(&self) -> usize {
        self.devices.len()
    }

    pub fn inputs(&self) -> Vec<InputPort> {
        let mut inputs: Vec<_> = self
            .ports
            .iter()
            .filter_map(|(&port_id, port)| {
                let node = self.nodes.get(&port.node_id)?;
                let source = node.media_class == "Audio/Source"
                    || node.media_class.starts_with("Audio/Source/")
                    || node.media_class == "Audio/Duplex";
                if !port.output || !source || node.name.starts_with(SOURCE_NODE_PREFIX) {
                    return None;
                }
                let description = node
                    .description
                    .as_deref()
                    .or_else(|| {
                        node.device_id
                            .and_then(|id| self.devices.get(&id))
                            .map(String::as_str)
                    })
                    .unwrap_or(&node.name);
                Some(InputPort {
                    key: PortKey {
                        node: node.name.clone(),
                        port: port.name.clone(),
                    },
                    label: format!("{description} / {}", port.name),
                    node_id: port.node_id,
                    port_id,
                })
            })
            .collect();
        inputs.sort_unstable_by(|a, b| {
            a.label
                .cmp(&b.label)
                .then_with(|| a.key.node.cmp(&b.key.node))
                .then_with(|| a.port_id.cmp(&b.port_id))
        });
        inputs
    }

    pub fn input_port_id(&self, node_id: u32, name: &str) -> Option<u32> {
        self.ports.iter().find_map(|(&id, port)| {
            (port.node_id == node_id && !port.output && port.name == name).then_some(id)
        })
    }

    pub fn published(&self, node_id: u32, name: &str, channels: usize) -> bool {
        self.nodes
            .get(&node_id)
            .is_some_and(|node| node.name == name)
            && self
                .ports
                .values()
                .filter(|port| port.node_id == node_id && port.output)
                .count()
                == channels
    }
}

pub fn resolve<'a>(inputs: &'a [InputPort], key: &PortKey) -> Option<&'a InputPort> {
    let mut matches = inputs.iter().filter(|input| &input.key == key);
    let input = matches.next()?;
    matches.next().is_none().then_some(input)
}

fn stable_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_PORT_NAME_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_source(graph: &mut Graph, node: u32, port: u32, name: &str) {
        graph.add_object(node, ObjectType::Node, |key| match key {
            "node.name" => Some(name),
            "media.class" => Some("Audio/Source"),
            _ => None,
        });
        let node_id = node.to_string();
        graph.add_object(port, ObjectType::Port, |key| match key {
            "node.id" => Some(node_id.as_str()),
            "port.name" => Some("capture_FL"),
            "port.direction" => Some("out"),
            _ => None,
        });
    }

    #[test]
    fn reuses_the_stable_mapping_after_a_source_returns_with_new_ids() {
        let mut graph = Graph::default();
        add_source(&mut graph, 30, 31, "alsa_input.usb-interface");
        add_source(&mut graph, 40, 41, "linux-studio-mixer.source.123");
        let inputs = graph.inputs();
        assert_eq!(inputs.len(), 1);
        let key = inputs[0].key.clone();
        graph.remove(30);
        assert!(resolve(&graph.inputs(), &key).is_none());
        add_source(&mut graph, 50, 51, "alsa_input.usb-interface");
        assert_eq!(resolve(&graph.inputs(), &key).unwrap().port_id, 51);
        add_source(&mut graph, 60, 61, "alsa_input.usb-interface");
        assert!(resolve(&graph.inputs(), &key).is_none());
    }
}
