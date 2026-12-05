//! MQTT Output: publishes its inputs to topics of one broker connection, for
//! the lamp of a switch, a status light or a Home Assistant helper. Only wired
//! inputs are sent, only when the text to send changes, and no entry sends more
//! than `MAX_PER_SECOND` messages a second; the last value always goes out.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::engine::nodes::io::status::{level, status_port};
use crate::engine::types::*;
use crate::mqtt::MqttHub;

/// The most one entry publishes in a second.
pub const MAX_PER_SECOND: u32 = 20;

/// How an input becomes a payload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutFormat {
    /// The number, 0..1.
    #[default]
    Unit,
    /// 0..1 spread over `min` to `max` (0..255 for a dimmer, say).
    Scaled,
    /// The words ON (at or above one half) and OFF.
    OnOff,
}

impl OutFormat {
    pub const ALL: [OutFormat; 3] = [OutFormat::Unit, OutFormat::Scaled, OutFormat::OnOff];

    pub fn label(self) -> &'static str {
        match self {
            OutFormat::Unit => "Number 0 to 1",
            OutFormat::Scaled => "Number from min to max",
            OutFormat::OnOff => "ON / OFF",
        }
    }

    pub fn port_type(self) -> PortType {
        match self {
            OutFormat::OnOff => PortType::Logic,
            _ => PortType::Untyped,
        }
    }
}

fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutEntry {
    /// Stays with the entry when others are added or removed.
    pub id: u32,
    #[serde(default)]
    pub name: String,
    /// Where it is published. No wildcards: a topic name.
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub format: OutFormat,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    /// Ask the broker to keep the message and hand it to whoever subscribes later.
    #[serde(default)]
    pub retain: bool,
}

impl OutEntry {
    pub fn new(id: u32) -> Self {
        Self { id, name: String::new(), topic: String::new(), format: OutFormat::Unit, min: 0.0, max: 1.0, retain: false }
    }

    pub fn port_name(&self, index: usize) -> String {
        if self.name.is_empty() { format!("in {}", index + 1) } else { self.name.clone() }
    }

    /// Whether the topic can be published to at all.
    pub fn has_topic(&self) -> bool {
        let t = self.topic.trim();
        !t.is_empty() && !t.contains(['+', '#'])
    }

    /// The text to send for an input at `value`.
    pub fn payload(&self, value: f32) -> String {
        let v = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
        match self.format {
            OutFormat::Unit => format_number(v),
            OutFormat::Scaled => format_number(self.min + v * (self.max - self.min)),
            OutFormat::OnOff => if v >= 0.5 { "ON" } else { "OFF" }.to_string(),
        }
    }
}

/// A number the way a person would write it: at most three decimals, none
/// when it is whole.
pub fn format_number(v: f32) -> String {
    let text = format!("{v:.3}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MqttOutputConfig {
    /// The connection of the setup; 0 for none.
    #[serde(default)]
    pub connection: u32,
    #[serde(default)]
    pub entries: Vec<OutEntry>,
}

/// The node's input ports for `entries`.
pub fn input_ports(entries: &[OutEntry]) -> Vec<PortDef> {
    entries.iter().enumerate().map(|(i, e)| PortDef::new(e.port_name(i), e.format.port_type())).collect()
}

pub struct MqttOutputProcessNode {
    id: NodeId,
    hub: MqttHub,
    config: MqttOutputConfig,
    inputs: Vec<PortDef>,
    outputs: Vec<PortDef>,
    values: Vec<f32>,
    wired: Vec<bool>,
    /// What was last sent for each entry, to send only changes.
    sent: Vec<Option<String>>,
    sent_at: Vec<Option<Instant>>,
    /// Which time the connection came up, so a broker that has forgotten
    /// everything is told everything again.
    session: u64,
    connected: bool,
}

impl MqttOutputProcessNode {
    pub fn new(id: NodeId, hub: MqttHub) -> Self {
        let mut n = Self {
            id,
            hub,
            config: MqttOutputConfig::default(),
            inputs: Vec::new(),
            outputs: vec![status_port()],
            values: Vec::new(),
            wired: Vec::new(),
            sent: Vec::new(),
            sent_at: Vec::new(),
            session: 0,
            connected: false,
        };
        n.rebuild();
        n
    }

    fn rebuild(&mut self) {
        self.inputs = input_ports(&self.config.entries);
        self.values.resize(self.inputs.len(), 0.0);
        self.wired.resize(self.inputs.len(), false);
        self.sent = vec![None; self.inputs.len()];
        self.sent_at = vec![None; self.inputs.len()];
    }

    fn step(&mut self, now: Instant) {
        let connection = self.config.connection;
        self.connected = self.hub.connected(connection);
        if !self.connected {
            self.sent.fill(None);
            return;
        }
        let session = self.hub.session(connection);
        if session != self.session {
            self.session = session;
            self.sent.fill(None);
        }
        let gap = Duration::from_secs(1) / MAX_PER_SECOND;
        for (i, entry) in self.config.entries.iter().enumerate() {
            // Only what is wired; an unconnected input would otherwise send
            // zeros over a topic something else is writing.
            if !entry.has_topic() || !self.wired.get(i).copied().unwrap_or(false) {
                continue;
            }
            let payload = entry.payload(self.values[i]);
            if self.sent[i].as_deref() == Some(payload.as_str()) {
                continue;
            }
            // Too soon: the input is looked at again next tick, so the last
            // value is what goes out when the pause is over.
            if self.sent_at[i].is_some_and(|t| now.duration_since(t) < gap) {
                continue;
            }
            self.hub.publish(connection, entry.topic.trim(), &payload, entry.retain);
            self.sent[i] = Some(payload);
            self.sent_at[i] = Some(now);
        }
    }
}

impl ProcessNode for MqttOutputProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "MQTT Output" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn write_input(&mut self, pi: usize, v: f32) {
        if let Some(slot) = self.values.get_mut(pi) {
            *slot = v;
        }
    }

    fn read_input(&self, pi: usize) -> f32 {
        self.values.get(pi).copied().unwrap_or(0.0)
    }

    fn set_input_connections(&mut self, connected: &[bool]) {
        for (w, c) in self.wired.iter_mut().zip(connected) {
            *w = *c;
        }
    }

    fn process(&mut self) {
        self.step(Instant::now());
    }

    fn read_output(&self, pi: usize) -> f32 {
        if pi == 0 { level(self.connected) } else { 0.0 }
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        serde_json::to_value(&self.config).ok()
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Ok(config) = serde_json::from_value::<MqttOutputConfig>(data.clone()) {
            self.config = config;
            self.rebuild();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mqtt::{LinkState, MqttConnection};

    fn node(entries: serde_json::Value, wired: &[bool]) -> (MqttOutputProcessNode, MqttHub) {
        let hub = MqttHub::idle();
        let mut c = MqttConnection::new(1, "Home");
        c.host = "broker".into();
        hub.set_connections(&[c]);
        let mut n = MqttOutputProcessNode::new(NodeId(1), hub.clone());
        n.load_data(&serde_json::json!({ "connection": 1, "entries": entries }));
        n.set_input_connections(wired);
        (n, hub)
    }

    fn sent(hub: &MqttHub) -> Vec<(String, String, bool)> {
        hub.take_outbox(1).into_iter().map(|m| (m.topic, String::from_utf8(m.payload).unwrap(), m.retain)).collect()
    }

    #[test]
    fn numbers_are_written_the_way_a_person_would() {
        assert_eq!(format_number(0.5), "0.5");
        assert_eq!(format_number(1.0), "1");
        assert_eq!(format_number(0.0), "0");
        assert_eq!(format_number(127.5), "127.5");
        assert_eq!(format_number(0.3333333), "0.333");
        assert_eq!(format_number(-0.0001), "0");
    }

    #[test]
    fn each_format_turns_an_input_into_its_payload() {
        let mut e = OutEntry::new(1);
        assert_eq!(e.payload(0.25), "0.25");
        assert_eq!(e.payload(7.0), "1", "clamped");
        e.format = OutFormat::Scaled;
        e.max = 255.0;
        assert_eq!(e.payload(0.5), "127.5");
        e.format = OutFormat::OnOff;
        assert_eq!((e.payload(0.49).as_str(), e.payload(0.5).as_str()), ("OFF", "ON"));
        assert_eq!(e.payload(f32::NAN), "OFF");
    }

    #[test]
    fn a_topic_with_a_wildcard_or_no_text_is_not_published_to() {
        let mut e = OutEntry::new(1);
        assert!(!e.has_topic());
        e.topic = "a/#".into();
        assert!(!e.has_topic());
        e.topic = " a/b ".into();
        assert!(e.has_topic());
    }

    #[test]
    fn inputs_are_typed_by_format_and_the_only_output_is_the_status() {
        let (n, _) = node(
            serde_json::json!([{"id": 1, "topic": "a"}, {"id": 2, "name": "lamp", "topic": "b", "format": "on_off"}]),
            &[],
        );
        assert_eq!(n.inputs().iter().map(|p| p.port_type).collect::<Vec<_>>(), vec![PortType::Untyped, PortType::Logic]);
        assert_eq!(n.inputs().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["in 1", "lamp"]);
        assert_eq!(n.outputs().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["connected"]);
    }

    #[test]
    fn only_wired_inputs_are_sent_and_only_when_they_change() {
        let (mut n, hub) = node(
            serde_json::json!([{"id": 1, "topic": "lamp/set", "format": "on_off", "retain": true}, {"id": 2, "topic": "other"}]),
            &[true, false],
        );
        let t0 = Instant::now();
        n.step(t0);
        assert!(sent(&hub).is_empty(), "no connection, nothing queued");
        assert_eq!(n.read_output(0), 0.0);
        hub.force_link(1, LinkState::Connected);
        n.step(t0);
        assert_eq!(sent(&hub), [("lamp/set".to_string(), "OFF".to_string(), true)]);
        assert_eq!(n.read_output(0), 1.0);
        n.step(t0 + Duration::from_millis(500));
        assert!(sent(&hub).is_empty(), "nothing changed, nothing sent");
        n.write_input(0, 1.0);
        n.step(t0 + Duration::from_millis(600));
        assert_eq!(sent(&hub), [("lamp/set".to_string(), "ON".to_string(), true)]);
    }

    #[test]
    fn a_fast_input_is_held_to_twenty_messages_a_second_and_ends_on_the_last_value() {
        let (mut n, hub) = node(serde_json::json!([{"id": 1, "topic": "dim"}]), &[true]);
        hub.force_link(1, LinkState::Connected);
        let t0 = Instant::now();
        n.step(t0);
        sent(&hub);
        let mut count = 0;
        for ms in 1..=1000u64 {
            n.write_input(0, (ms % 100) as f32 / 100.0);
            n.step(t0 + Duration::from_millis(ms));
            count += sent(&hub).len();
        }
        assert!(count <= 20, "{count} messages in a second");
        assert!(count >= 19, "but not fewer than the limit allows: {count}");
        n.write_input(0, 0.9);
        n.step(t0 + Duration::from_millis(1000));
        n.write_input(0, 0.1);
        n.step(t0 + Duration::from_millis(1020));
        n.step(t0 + Duration::from_millis(1100));
        let last = sent(&hub);
        assert_eq!(last.last().map(|m| m.1.as_str()), Some("0.1"), "the value it came to rest on is sent");
    }

    #[test]
    fn a_broker_that_was_gone_is_sent_everything_again() {
        let (mut n, hub) = node(serde_json::json!([{"id": 1, "topic": "a"}]), &[true]);
        hub.force_link(1, LinkState::Connected);
        let t0 = Instant::now();
        n.step(t0);
        assert_eq!(sent(&hub).len(), 1);
        hub.force_link(1, LinkState::Error("lost".into()));
        n.step(t0 + Duration::from_secs(1));
        hub.force_link(1, LinkState::Connected);
        n.step(t0 + Duration::from_secs(2));
        assert_eq!(sent(&hub).len(), 1, "a new session starts from nothing");
    }
}
