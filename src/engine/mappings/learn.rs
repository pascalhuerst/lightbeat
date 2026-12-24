//! "Learn mapping": wait for the user to press a key, move a control, move
//! a DMX channel or flip an MQTT topic, and say which source it was.
//!
//! The UI starts a `Learn` when the user picks the menu entry, polls it once a
//! frame with the keys that went down in that frame, and stops polling (drops
//! it) on a result, on Escape or when the user clicks away. Nothing is armed
//! anywhere, so dropping it leaves no controller in learning mode: controllers
//! are read from the activity log every device keeps (a controller's own Learn
//! button, by contrast, stops the controller from routing anything while it
//! waits, which would silence every other mapping on the same device).

use std::time::{Duration, Instant};

use super::model::Source;
use crate::dmx_input::{Change, DmxInputHub};
use crate::input_controller::{InputControllerManager, InputSource, SharedControllers, midi::MidiSource};
use crate::mqtt::MqttHub;

/// How long a DMX desk gets to move its other channels (the three of a colour
/// fader move together) before the lowest one is taken.
const DMX_SETTLE: Duration = Duration::from_millis(250);
/// How far a continuous controller input must have travelled from where it
/// was at the start to count as the one the user means.
const TRAVEL: f32 = 0.1;

/// A key that went down: egui's `Key::name()` and whether Shift was held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPress {
    pub key: String,
    pub shift: bool,
}

/// What a finished learn found.
#[derive(Debug, Clone, PartialEq)]
pub struct Learned {
    pub source: Source,
    /// A control the setup did not know yet was added to its controller as a
    /// learned input. The setup changed: the UI must save it (the app writes
    /// `setup.json` after any change; an undo snapshot of the setup covers it).
    pub setup_changed: bool,
}

struct Seen {
    controller_id: u32,
    /// How many events the controller had sent when learning began.
    seq: u64,
    /// Where each of its inputs stood then.
    values: Vec<(u32, f32)>,
}

pub struct Learn {
    controllers: Vec<Seen>,
    dmx_since: u64,
    dmx_first_seen: Option<Instant>,
    settle: Duration,
    mqtt_since: u64,
    mqtt_settle: Duration,
    /// Where each known topic stood when learning began: (connection, topic, value).
    mqtt_values: Vec<(u32, u32, f32)>,
}

enum Heard {
    Known { controller_id: u32, input_id: u32 },
    New { controller_id: u32, source: InputSource },
}

impl Learn {
    pub fn start(controllers: &SharedControllers, dmx: &DmxInputHub, mqtt: &MqttHub) -> Self {
        let controllers = controllers
            .lock()
            .iter()
            .map(|c| Seen {
                controller_id: c.id,
                seq: c.event_seq,
                values: c.inputs.iter().enumerate().map(|(i, input)| (input.id, c.values.get(i).copied().unwrap_or(0.0))).collect(),
            })
            .collect();
        // Listen to what the brokers have to say from now on.
        mqtt.watch(None);
        let mut snaps = Vec::new();
        mqtt.snapshot_into(&mut snaps);
        let mqtt_values =
            snaps.iter().flat_map(|c| c.topics.iter().map(|(id, read, _)| (c.connection_id, *id, read.value))).collect();
        Self {
            controllers,
            dmx_since: dmx.latest_seq(),
            dmx_first_seen: None,
            settle: DMX_SETTLE,
            mqtt_since: mqtt.latest_event_seq(),
            mqtt_settle: crate::mqtt::LEARN_SETTLE,
            mqtt_values,
        }
    }

    /// The first source that clearly moved, if one has. `keys` are the key
    /// presses of this frame (no repeats, none that are shortcuts), in order.
    pub fn poll(
        &mut self,
        keys: &[KeyPress],
        controllers: &mut InputControllerManager,
        dmx: &DmxInputHub,
        mqtt: &MqttHub,
    ) -> Option<Learned> {
        if let Some(k) = keys.first() {
            return Some(Learned { source: Source::Key { key: k.key.clone(), shift: k.shift }, setup_changed: false });
        }
        if let Some(heard) = self.hear_controllers(controllers) {
            return match heard {
                Heard::Known { controller_id, input_id } => {
                    Some(Learned { source: Source::Controller { controller_id, input_id }, setup_changed: false })
                }
                Heard::New { controller_id, source } => {
                    let input_id = controllers.add_input(controller_id, source)?;
                    Some(Learned { source: Source::Controller { controller_id, input_id }, setup_changed: true })
                }
            };
        }
        if let Some(learned) = self.hear_mqtt(mqtt) {
            return Some(learned);
        }
        self.hear_dmx(dmx).map(|source| Learned { source, setup_changed: false })
    }

    /// A switch that flipped, a level that travelled, or a topic nobody has
    /// set up yet that said something new (which then joins its connection).
    fn hear_mqtt(&mut self, mqtt: &MqttHub) -> Option<Learned> {
        // The filter lapses a moment after the last ask; the learn keeps asking.
        mqtt.watch(None);
        for e in mqtt.events_since(self.mqtt_since) {
            self.mqtt_since = e.seq;
            match e.topic_id {
                Some(topic_id) => {
                    let from = self.mqtt_values.iter().find(|v| v.0 == e.connection && v.1 == topic_id).map_or(0.0, |v| v.2);
                    let moved = if e.binary { e.value > 0.5 } else { (e.value - from).abs() > TRAVEL };
                    if moved {
                        return Some(Learned { source: Source::Mqtt { connection_id: e.connection, topic_id }, setup_changed: false });
                    }
                }
                None => {
                    if let Some((topic_id, added)) = mqtt.adopt(&e, self.mqtt_settle) {
                        return Some(Learned { source: Source::Mqtt { connection_id: e.connection, topic_id }, setup_changed: added });
                    }
                }
            }
        }
        None
    }

    fn hear_controllers(&mut self, controllers: &InputControllerManager) -> Option<Heard> {
        let state = controllers.shared.lock();
        for c in state.iter() {
            let seen = match self.controllers.iter_mut().find(|s| s.controller_id == c.id) {
                Some(s) => s,
                // A controller that appeared since: all it says is new.
                None => {
                    self.controllers.push(Seen { controller_id: c.id, seq: 0, values: Vec::new() });
                    self.controllers.last_mut()?
                }
            };
            let fresh = usize::try_from(c.event_seq - seen.seq).unwrap_or(usize::MAX).min(c.activity_log.len());
            seen.seq = c.event_seq;
            for entry in c.activity_log.iter().skip(c.activity_log.len() - fresh) {
                let Some((decoded, value)) = &entry.decoded else { continue };
                match entry.matched_input_idx.and_then(|i| c.inputs.get(i)) {
                    Some(input) => {
                        let from = seen.values.iter().find(|(id, _)| *id == input.id).map_or(0.0, |(_, v)| *v);
                        let relative = matches!(input.source, InputSource::Midi(MidiSource::CcRelative { .. }));
                        let moved = if input.source.is_binary() { *value > 0.5 } else { relative || (*value - from).abs() > TRAVEL };
                        if moved {
                            return Some(Heard::Known { controller_id: c.id, input_id: input.id });
                        }
                    }
                    // A binary control reports its release too; only a press counts.
                    None if decoded.is_binary() && *value <= 0.5 => {}
                    None => return Some(Heard::New { controller_id: c.id, source: decoded.clone() }),
                }
            }
        }
        None
    }

    /// The lowest channel that changed since learning began, once the desk has
    /// had a moment to move the rest of a group.
    fn hear_dmx(&mut self, dmx: &DmxInputHub) -> Option<Source> {
        let inputs: Vec<_> = dmx.export().into_iter().filter(|i| i.enabled).collect();
        let mut best: Option<((usize, usize, usize), Source)> = None;
        for (order, input) in inputs.iter().enumerate() {
            for Change { universe, channel, .. } in dmx.changes_since(self.dmx_since, input.universes()) {
                let place = input.universes().iter().position(|u| *u == universe).unwrap_or(usize::MAX);
                let rank = (order, place, channel);
                if best.as_ref().is_none_or(|(b, _)| rank < *b) {
                    best = Some((rank, Source::Dmx { input_id: input.id, universe, channel: channel as u16 + 1 }));
                }
            }
        }
        let (_, source) = best?;
        let first = *self.dmx_first_seen.get_or_insert_with(Instant::now);
        (first.elapsed() >= self.settle).then_some(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmx_input::DmxInputConfig;
    use crate::engine::mappings::sources::tests::controller;
    use crate::input_controller::ActivityLogEntry;
    use std::net::Ipv4Addr;

    struct Rig {
        mgr: InputControllerManager,
        dmx: DmxInputHub,
        mqtt: MqttHub,
    }

    impl Rig {
        fn new() -> Self {
            let mgr = InputControllerManager::new();
            mgr.shared.lock().push(controller(
                1,
                vec![
                    (10, MidiSource::Cc { channel: 1, controller: 7 }),
                    (11, MidiSource::Note { channel: 1, note: 36 }),
                    (12, MidiSource::CcRelative { channel: 1, controller: 9 }),
                ],
            ));
            let dmx = DmxInputHub::idle();
            dmx.set_inputs(&[DmxInputConfig::new_art_net(4, "Desk")]);
            let mqtt = MqttHub::idle();
            let mut home = crate::mqtt::MqttConnection::new(7, "Home");
            home.topics = vec![
                crate::mqtt::MqttTopic { id: 1, topic: "k/switch".into(), binary: true, ..crate::mqtt::MqttTopic::new(1) },
                crate::mqtt::MqttTopic { id: 2, topic: "k/dimmer".into(), max: 100.0, ..crate::mqtt::MqttTopic::new(2) },
            ];
            mqtt.set_connections(&[home]);
            Self { mgr, dmx, mqtt }
        }

        fn learn(&self) -> Learn {
            let mut l = Learn::start(&self.mgr.shared, &self.dmx, &self.mqtt);
            l.settle = Duration::ZERO;
            l.mqtt_settle = Duration::ZERO;
            l
        }

        /// The device sent `source` at `value`; `matched` is the learned input it hit.
        fn event(&self, source: MidiSource, value: f32, matched: Option<usize>) {
            let mut state = self.mgr.shared.lock();
            let c = &mut state[0];
            c.log_event(ActivityLogEntry { raw: None, decoded: Some((InputSource::Midi(source), value)), matched_input_idx: matched });
        }

        fn poll(&mut self, l: &mut Learn) -> Option<Learned> {
            l.poll(&[], &mut self.mgr, &self.dmx, &self.mqtt)
        }
    }

    fn controller_source(input_id: u32) -> Source {
        Source::Controller { controller_id: 1, input_id }
    }

    #[test]
    fn the_first_key_down_is_the_source() {
        let mut rig = Rig::new();
        let mut l = rig.learn();
        assert_eq!(rig.poll(&mut l), None);
        let keys = [KeyPress { key: "Q".into(), shift: true }, KeyPress { key: "W".into(), shift: false }];
        assert_eq!(
            l.poll(&keys, &mut rig.mgr, &rig.dmx, &rig.mqtt),
            Some(Learned { source: Source::Key { key: "Q".into(), shift: true }, setup_changed: false })
        );
    }

    #[test]
    fn a_known_fader_has_to_travel_to_count() {
        let mut rig = Rig::new();
        rig.mgr.shared.lock()[0].values = vec![0.5, 0.0, 0.0];
        let mut l = rig.learn();
        rig.event(MidiSource::Cc { channel: 1, controller: 7 }, 0.52, Some(0));
        assert_eq!(rig.poll(&mut l), None, "a touch is not a move");
        rig.event(MidiSource::Cc { channel: 1, controller: 7 }, 0.9, Some(0));
        assert_eq!(rig.poll(&mut l), Some(Learned { source: controller_source(10), setup_changed: false }));
    }

    #[test]
    fn a_button_counts_when_pressed_not_when_released() {
        let mut rig = Rig::new();
        let mut l = rig.learn();
        rig.event(MidiSource::Note { channel: 1, note: 36 }, 0.0, Some(1));
        assert_eq!(rig.poll(&mut l), None);
        rig.event(MidiSource::Note { channel: 1, note: 36 }, 1.0, Some(1));
        assert_eq!(rig.poll(&mut l), Some(Learned { source: controller_source(11), setup_changed: false }));
    }

    #[test]
    fn an_encoder_counts_on_any_turn() {
        let mut rig = Rig::new();
        let mut l = rig.learn();
        rig.event(MidiSource::Cc { channel: 1, controller: 9 }, 0.01, Some(2));
        assert_eq!(rig.poll(&mut l), Some(Learned { source: controller_source(12), setup_changed: false }));
    }

    #[test]
    fn what_was_said_before_learning_began_is_not_heard() {
        let mut rig = Rig::new();
        rig.event(MidiSource::Note { channel: 1, note: 36 }, 1.0, Some(1));
        let mut l = rig.learn();
        assert_eq!(rig.poll(&mut l), None);
    }

    #[test]
    fn an_unknown_control_is_added_to_its_controller() {
        let mut rig = Rig::new();
        let mut l = rig.learn();
        rig.event(MidiSource::Note { channel: 2, note: 50 }, 0.0, None);
        assert_eq!(rig.poll(&mut l), None, "its release says nothing");
        rig.event(MidiSource::Note { channel: 2, note: 50 }, 1.0, None);
        let found = rig.poll(&mut l).expect("heard");
        assert!(found.setup_changed);
        let Source::Controller { controller_id: 1, input_id } = found.source else { panic!("not a controller input") };
        let state = rig.mgr.shared.lock();
        let added = state[0].inputs.iter().find(|i| i.id == input_id).expect("the input exists now");
        assert_eq!(added.source, InputSource::Midi(MidiSource::Note { channel: 2, note: 50 }));
        assert_eq!(state[0].values.len(), state[0].inputs.len(), "and has a value slot");
        assert!(!state[0].learning, "nothing was armed");
    }

    #[test]
    fn the_lowest_dmx_channel_that_moved_wins_after_the_desk_settles() {
        let mut rig = Rig::new();
        rig.dmx.apply_dmx(0, &[0; 8], Ipv4Addr::new(2, 0, 0, 1));
        let mut l = rig.learn();
        assert_eq!(rig.poll(&mut l), None);
        rig.dmx.apply_dmx(0, &[0, 0, 0, 10, 0, 20, 0, 0], Ipv4Addr::new(2, 0, 0, 1));
        let found = rig.poll(&mut l).expect("heard");
        assert_eq!(found, Learned { source: Source::Dmx { input_id: 4, universe: 0, channel: 4 }, setup_changed: false });
    }

    #[test]
    fn dmx_waits_for_the_settle_time() {
        let mut rig = Rig::new();
        rig.dmx.apply_dmx(0, &[0; 4], Ipv4Addr::new(2, 0, 0, 1));
        let mut l = Learn::start(&rig.mgr.shared, &rig.dmx, &rig.mqtt);
        rig.dmx.apply_dmx(0, &[0, 9, 0, 0], Ipv4Addr::new(2, 0, 0, 1));
        assert_eq!(rig.poll(&mut l), None, "the other channels of a group may still be on their way");
        l.settle = Duration::ZERO;
        assert!(rig.poll(&mut l).is_some());
    }

    fn mqtt_source(topic_id: u32) -> Source {
        Source::Mqtt { connection_id: 7, topic_id }
    }

    #[test]
    fn a_known_switch_counts_when_it_goes_on_and_a_known_level_when_it_has_travelled() {
        let mut rig = Rig::new();
        rig.mqtt.apply_message(7, "k/switch", b"OFF", false);
        rig.mqtt.apply_message(7, "k/dimmer", b"50", false);
        let mut l = rig.learn();
        rig.mqtt.apply_message(7, "k/switch", b"OFF", false);
        rig.mqtt.apply_message(7, "k/dimmer", b"55", false);
        assert_eq!(rig.poll(&mut l), None, "a touch is not a move, and no news is none");
        rig.mqtt.apply_message(7, "k/dimmer", b"90", false);
        assert_eq!(rig.poll(&mut l), Some(Learned { source: mqtt_source(2), setup_changed: false }));
        let mut l = rig.learn();
        rig.mqtt.apply_message(7, "k/switch", b"ON", false);
        assert_eq!(rig.poll(&mut l), Some(Learned { source: mqtt_source(1), setup_changed: false }));
        let mut l = rig.learn();
        rig.mqtt.apply_message(7, "k/switch", b"OFF", false);
        assert_eq!(rig.poll(&mut l), None, "a release alone says nothing");
    }

    #[test]
    fn an_unknown_topic_is_added_to_its_connection_once_the_filter_has_settled() {
        let mut rig = Rig::new();
        let mut l = rig.learn();
        // The broker has not answered the subscription yet: nothing counts.
        rig.mqtt.apply_message(7, "garage/door/state", b"open", false);
        assert_eq!(rig.poll(&mut l), None);
        rig.mqtt.set_filter_ready(7, true);
        // What the broker kept is state and carries the retain flag.
        rig.mqtt.apply_message(7, "garage/door/state", b"closed", true);
        assert_eq!(rig.poll(&mut l), None, "retained messages are not events");
        rig.mqtt.apply_message(7, "garage/door/state", b"open", false);
        let found = rig.poll(&mut l).expect("heard");
        assert!(found.setup_changed);
        let Source::Mqtt { connection_id: 7, topic_id } = found.source else { panic!("not an mqtt topic") };
        let topics = rig.mqtt.export()[0].topics.clone();
        let added = topics.iter().find(|t| t.id == topic_id).expect("it exists now");
        assert_eq!((added.topic.as_str(), added.name.as_str(), added.binary), ("garage/door/state", "garage door", true));
    }

    #[test]
    fn what_arrives_inside_the_settling_time_is_not_heard() {
        let mut rig = Rig::new();
        let mut l = Learn::start(&rig.mgr.shared, &rig.dmx, &rig.mqtt);
        rig.mqtt.set_filter_ready(7, true);
        rig.mqtt.apply_message(7, "a/b", b"ON", false);
        assert_eq!(rig.poll(&mut l), None, "the broker may be handing over what it kept");
        l.mqtt_settle = Duration::ZERO;
        rig.mqtt.apply_message(7, "a/c", b"ON", false);
        assert!(rig.poll(&mut l).is_some());
    }

    #[test]
    fn a_dropped_learn_leaves_every_controller_as_it_was() {
        let mut rig = Rig::new();
        {
            let mut l = rig.learn();
            let _ = rig.poll(&mut l);
        }
        assert!(rig.mgr.shared.lock().iter().all(|c| !c.learning && c.learn_buffer.is_empty()));
    }
}
