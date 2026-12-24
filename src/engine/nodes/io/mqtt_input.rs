//! MQTT Input: topics of one broker connection (set up under Setup, MQTT) as
//! outputs, each as a value, a held gate or a pulse. The connection and the
//! list of topics are the node's own and are saved with the project; the topics
//! themselves are read from the setup by id.

use serde::{Deserialize, Serialize};

use crate::engine::nodes::io::status::{level, with_status_port};
use crate::engine::types::*;
use crate::mqtt::{MqttHub, TopicRead};

/// What an entry makes of its topic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InMode {
    /// The level, 0..1 through the topic's min and max.
    #[default]
    Value,
    /// High while it is on (at or above one half).
    Gate,
    /// A pulse each time it goes on.
    TriggerPress,
    /// A pulse each time it goes off.
    TriggerRelease,
}

impl InMode {
    pub const ALL: [InMode; 4] = [InMode::Value, InMode::Gate, InMode::TriggerPress, InMode::TriggerRelease];

    pub fn label(self) -> &'static str {
        match self {
            InMode::Value => "Value",
            InMode::Gate => "Gate (held)",
            InMode::TriggerPress => "Trigger on press",
            InMode::TriggerRelease => "Trigger on release",
        }
    }

    pub fn port_type(self) -> PortType {
        match self {
            InMode::Value => PortType::Untyped,
            _ => PortType::Logic,
        }
    }

    /// The mode a topic of this kind starts with.
    pub fn default_for(binary: bool) -> Self {
        if binary { InMode::Gate } else { InMode::Value }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InEntry {
    /// Stays with the entry when others are added or removed.
    pub id: u32,
    #[serde(default)]
    pub name: String,
    /// The topic of the connection; 0 until one is picked.
    #[serde(default)]
    pub topic: u32,
    #[serde(default)]
    pub mode: InMode,
}

impl InEntry {
    pub fn port_name(&self, index: usize) -> String {
        if self.name.is_empty() { format!("out {}", index + 1) } else { self.name.clone() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MqttInputConfig {
    /// The connection of the setup; 0 for none.
    #[serde(default)]
    pub connection: u32,
    #[serde(default)]
    pub entries: Vec<InEntry>,
}

/// The node's output ports for `entries`: the status port, then one each.
pub fn output_ports(entries: &[InEntry]) -> Vec<PortDef> {
    with_status_port(entries.iter().enumerate().map(|(i, e)| PortDef::new(e.port_name(i), e.mode.port_type())).collect())
}

#[derive(Clone, Copy, Default)]
struct EntryState {
    last_presses: u64,
    last_releases: u64,
}

pub struct MqttInputProcessNode {
    id: NodeId,
    hub: MqttHub,
    config: MqttInputConfig,
    outputs: Vec<PortDef>,
    values: Vec<f32>,
    states: Vec<EntryState>,
    topic_ids: Vec<u32>,
    reads: Vec<TopicRead>,
    /// The counters have been read once since the connection came up, so a
    /// press is a change from there and not from nothing.
    baselined: bool,
}

impl MqttInputProcessNode {
    pub fn new(id: NodeId, hub: MqttHub) -> Self {
        let mut n = Self {
            id,
            hub,
            config: MqttInputConfig::default(),
            outputs: Vec::new(),
            values: Vec::new(),
            states: Vec::new(),
            topic_ids: Vec::new(),
            reads: Vec::new(),
            baselined: false,
        };
        n.rebuild();
        n
    }

    fn rebuild(&mut self) {
        self.outputs = output_ports(&self.config.entries);
        self.values = vec![0.0; self.outputs.len()];
        self.states = vec![EntryState::default(); self.config.entries.len()];
        self.topic_ids = self.config.entries.iter().map(|e| e.topic).collect();
        self.baselined = false;
    }
}

impl ProcessNode for MqttInputProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "MQTT Input" }
    fn inputs(&self) -> &[PortDef] { &[] }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn process(&mut self) {
        let connected = self.hub.read_topics(self.config.connection, &self.topic_ids, &mut self.reads);
        self.values[0] = level(connected);
        if !connected {
            self.baselined = false;
            self.values[1..].fill(0.0);
            return;
        }
        if !self.baselined {
            for (state, read) in self.states.iter_mut().zip(&self.reads) {
                state.last_presses = read.presses;
                state.last_releases = read.releases;
            }
            self.baselined = true;
        }
        for ((entry, read), (state, out)) in
            self.config.entries.iter().zip(&self.reads).zip(self.states.iter_mut().zip(self.values[1..].iter_mut()))
        {
            *out = match entry.mode {
                InMode::Value => read.value,
                InMode::Gate => f32::from(u8::from(read.present && read.held)),
                InMode::TriggerPress => {
                    let pulse = read.presses != state.last_presses;
                    state.last_presses = read.presses;
                    f32::from(u8::from(pulse))
                }
                InMode::TriggerRelease => {
                    let pulse = read.releases != state.last_releases;
                    state.last_releases = read.releases;
                    f32::from(u8::from(pulse))
                }
            };
        }
    }

    fn read_output(&self, pi: usize) -> f32 {
        self.values.get(pi).copied().unwrap_or(0.0)
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        serde_json::to_value(&self.config).ok()
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Ok(config) = serde_json::from_value::<MqttInputConfig>(data.clone()) {
            self.config = config;
            self.rebuild();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mqtt::{LinkState, MqttConnection, MqttTopic};

    fn node(entries: serde_json::Value) -> (MqttInputProcessNode, MqttHub) {
        let hub = MqttHub::idle();
        let mut c = MqttConnection::new(1, "Home");
        c.host = "broker".into();
        c.topics = vec![
            MqttTopic { id: 1, topic: "k/switch".into(), binary: true, ..MqttTopic::new(1) },
            MqttTopic { id: 2, topic: "k/dimmer".into(), max: 200.0, ..MqttTopic::new(2) },
        ];
        hub.set_connections(&[c]);
        let mut n = MqttInputProcessNode::new(NodeId(1), hub.clone());
        n.load_data(&serde_json::json!({ "connection": 1, "entries": entries }));
        (n, hub)
    }

    fn come_up(hub: &MqttHub) {
        hub.force_link(1, LinkState::Connected);
    }

    fn entries() -> serde_json::Value {
        serde_json::json!([
            {"id": 1, "topic": 2, "mode": "value"},
            {"id": 2, "name": "held", "topic": 1, "mode": "gate"},
            {"id": 3, "topic": 1, "mode": "trigger_press"},
            {"id": 4, "topic": 1, "mode": "trigger_release"}
        ])
    }

    #[test]
    fn ports_are_the_status_then_one_each_typed_by_mode() {
        let (n, _) = node(entries());
        let names: Vec<&str> = n.outputs().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["connected", "out 1", "held", "out 3", "out 4"]);
        let types: Vec<PortType> = n.outputs().iter().map(|p| p.port_type).collect();
        assert_eq!(types, [PortType::Logic, PortType::Untyped, PortType::Logic, PortType::Logic, PortType::Logic]);
        assert!(n.inputs().is_empty());
    }

    #[test]
    fn nothing_is_read_while_the_connection_is_down() {
        let (mut n, hub) = node(entries());
        hub.apply_message(1, "k/dimmer", b"100", false);
        n.process();
        assert!((0..5).all(|i| n.read_output(i) == 0.0));
        come_up(&hub);
        n.process();
        assert_eq!(n.read_output(0), 1.0);
        assert_eq!(n.read_output(1), 0.5);
    }

    #[test]
    fn a_switch_is_a_gate_and_its_taps_are_pulses_even_when_shorter_than_a_tick() {
        let (mut n, hub) = node(entries());
        come_up(&hub);
        hub.apply_message(1, "k/switch", b"OFF", false);
        n.process();
        hub.apply_message(1, "k/switch", b"ON", false);
        n.process();
        assert_eq!((n.read_output(2), n.read_output(3), n.read_output(4)), (1.0, 1.0, 0.0));
        n.process();
        assert_eq!((n.read_output(2), n.read_output(3)), (1.0, 0.0), "the pulse is one tick");
        hub.apply_message(1, "k/switch", b"OFF", false);
        hub.apply_message(1, "k/switch", b"ON", false);
        hub.apply_message(1, "k/switch", b"OFF", false);
        n.process();
        assert_eq!((n.read_output(2), n.read_output(3), n.read_output(4)), (0.0, 1.0, 1.0), "a whole tap inside one tick gives both");
    }

    #[test]
    fn a_state_that_was_already_on_when_the_node_came_up_is_not_a_press() {
        let (mut n, hub) = node(entries());
        hub.apply_message(1, "k/switch", b"ON", true);
        come_up(&hub);
        n.process();
        assert_eq!((n.read_output(2), n.read_output(3)), (1.0, 0.0));
    }

    #[test]
    fn the_list_is_saved_and_a_node_without_a_topic_reads_nothing() {
        let (n, _) = node(serde_json::json!([{"id": 1}]));
        let saved = n.save_data().unwrap();
        assert_eq!(saved["connection"], 1);
        assert_eq!(saved["entries"][0]["mode"], "value");
        let mut empty = MqttInputProcessNode::new(NodeId(2), MqttHub::idle());
        empty.process();
        assert_eq!(empty.read_output(0), 0.0);
    }
}
