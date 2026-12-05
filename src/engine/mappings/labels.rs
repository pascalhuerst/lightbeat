//! Words for lists: what a source and a target are called, from the setup.

use super::model::{HandKind, Source, Target, TargetInfo, TargetKind};
use super::sources::SourceHub;
use crate::dmx_input::format_address;
use crate::engine::types::{NodeSharedState, ParamDef};

#[derive(Debug, Clone, PartialEq)]
pub struct InputNames {
    pub id: u32,
    pub name: String,
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControllerNames {
    pub id: u32,
    pub name: String,
    pub inputs: Vec<InputNames>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DmxNames {
    pub id: u32,
    pub name: String,
    pub universes: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MqttNames {
    pub id: u32,
    pub name: String,
    /// (id, name, binary)
    pub topics: Vec<(u32, String, bool)>,
}

/// The names the setup gives the things a source can be. Built once per frame
/// (or whenever a list is drawn) from the shared state and handed to the label
/// functions, so a list does not lock a controller mutex per row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetupNames {
    pub controllers: Vec<ControllerNames>,
    pub dmx: Vec<DmxNames>,
    pub mqtt: Vec<MqttNames>,
}

impl SetupNames {
    pub fn capture(hub: &SourceHub) -> Self {
        let controllers = hub
            .controllers
            .lock()
            .iter()
            .map(|c| ControllerNames {
                id: c.id,
                name: c.name.clone(),
                inputs: c
                    .inputs
                    .iter()
                    .map(|i| InputNames { id: i.id, name: i.name.clone(), binary: i.source.is_binary() })
                    .collect(),
            })
            .collect();
        let dmx = hub
            .dmx
            .export()
            .into_iter()
            .filter(|i| i.enabled)
            .map(|i| DmxNames { id: i.id, name: i.name.clone(), universes: i.universes().to_vec() })
            .collect();
        let mqtt = hub
            .mqtt
            .export()
            .into_iter()
            .filter(|c| c.enabled)
            .map(|c| MqttNames {
                id: c.id,
                name: c.name.clone(),
                topics: c.topics.iter().map(|t| (t.id, t.display_name().to_string(), t.binary)).collect(),
            })
            .collect();
        Self { controllers, dmx, mqtt }
    }

    fn topic(&self, connection_id: u32, topic_id: u32) -> Option<(&MqttNames, &(u32, String, bool))> {
        let c = self.mqtt.iter().find(|c| c.id == connection_id)?;
        Some((c, c.topics.iter().find(|t| t.0 == topic_id)?))
    }

    fn input(&self, controller_id: u32, input_id: u32) -> Option<(&ControllerNames, &InputNames)> {
        let c = self.controllers.iter().find(|c| c.id == controller_id)?;
        Some((c, c.inputs.iter().find(|i| i.id == input_id)?))
    }
}

/// A name for a list, and whether the thing it names is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub text: String,
    pub missing: bool,
}

/// "Key Q", "BCF2000: Fader 3", "Desk 0.0.1 ch 14", "Home: Kitchen switch"; the
/// same with "(missing)" where the controller, input, DMX input or MQTT topic
/// is not in the setup.
pub fn source_label(source: &Source, names: &SetupNames) -> Label {
    let (text, missing) = match source {
        Source::Key { key, shift } => (format!("Key {}{key}", if *shift { "Shift+" } else { "" }), false),
        Source::Controller { controller_id, input_id } => match names.input(*controller_id, *input_id) {
            Some((c, i)) => (format!("{}: {}", c.name, i.name), false),
            None => match names.controllers.iter().find(|c| c.id == *controller_id) {
                Some(c) => (format!("{}: (missing) input {input_id}", c.name), true),
                None => (format!("(missing) controller {controller_id}, input {input_id}"), true),
            },
        },
        Source::Mqtt { connection_id, topic_id } => match names.topic(*connection_id, *topic_id) {
            Some((c, t)) => (format!("{}: {}", c.name, t.1), false),
            None => match names.mqtt.iter().find(|c| c.id == *connection_id) {
                Some(c) => (format!("{}: (missing) topic {topic_id}", c.name), true),
                None => (format!("(missing) MQTT connection {connection_id}, topic {topic_id}"), true),
            },
        },
        Source::Dmx { input_id, universe, channel } => {
            let place = format!("{} ch {channel}", format_address(*universe));
            match names.dmx.iter().find(|d| d.id == *input_id) {
                Some(d) if d.universes.contains(universe) => (format!("{} {place}", d.name), false),
                Some(d) => (format!("(missing) {} {place}", d.name), true),
                None => (format!("(missing) DMX input {input_id}, {place}"), true),
            }
        }
    };
    Label { text, missing }
}

/// Whether the source gives on and off (a key, a controller button) rather than
/// a value; `None` for a controller input that is not in the setup.
pub fn source_is_binary(source: &Source, names: &SetupNames) -> Option<bool> {
    match source {
        Source::Key { .. } => Some(true),
        Source::Dmx { .. } => Some(false),
        Source::Mqtt { connection_id, topic_id } => names.topic(*connection_id, *topic_id).map(|(_, t)| t.2),
        Source::Controller { controller_id, input_id } => names.input(*controller_id, *input_id).map(|(_, i)| i.binary),
    }
}

/// "Rate" or "fader 3": the target by its name.
pub fn target_label(target: &Target) -> Label {
    Label { text: target.name().to_string(), missing: false }
}

/// A list row's label for a target against what the node offers now; the
/// "(missing)" variant when it no longer offers it.
pub fn target_label_in(target: &Target, offered: &[TargetInfo]) -> Label {
    if offered.iter().any(|t| t.target == *target) {
        target_label(target)
    } else {
        Label { text: format!("(missing) {}", target.name()), missing: true }
    }
}

fn setting_kind(def: &ParamDef) -> TargetKind {
    match def {
        ParamDef::Float { .. } => TargetKind::Float,
        ParamDef::Int { .. } => TargetKind::Int,
        ParamDef::Bool { .. } => TargetKind::Bool,
        ParamDef::Choice { options, .. } => TargetKind::Choice(options.len()),
    }
}

/// What a node can be mapped to: its settings that may be turned into inputs
/// (the others reshape the node) and what the mouse does on it, as the engine
/// last published them.
pub fn targets_of(shared: &NodeSharedState) -> Vec<TargetInfo> {
    let settings = shared
        .current_params
        .iter()
        .filter(|p| !shared.non_promotable.contains(&p.name()))
        .map(|p| TargetInfo { target: Target::Setting { name: p.name().to_string() }, kind: setting_kind(p) });
    let hand = shared.hand_controls.iter().map(|h| TargetInfo {
        target: Target::Hand { name: h.name.clone() },
        kind: match h.kind {
            HandKind::Level => TargetKind::Level,
            HandKind::Press => TargetKind::Press,
        },
    });
    settings.chain(hand).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::model::HandControl;

    fn names() -> SetupNames {
        SetupNames {
            controllers: vec![ControllerNames {
                id: 1,
                name: "BCF2000".into(),
                inputs: vec![
                    InputNames { id: 3, name: "Fader 3".into(), binary: false },
                    InputNames { id: 4, name: "Button 1".into(), binary: true },
                ],
            }],
            dmx: vec![DmxNames { id: 2, name: "Desk".into(), universes: vec![1] }],
            mqtt: vec![MqttNames { id: 5, name: "Home".into(), topics: vec![(1, "Kitchen switch".into(), true), (2, "Dimmer".into(), false)] }],
        }
    }

    #[test]
    fn sources_read_as_words() {
        let n = names();
        let l = |s: Source| source_label(&s, &n);
        assert_eq!(l(Source::Key { key: "Q".into(), shift: false }).text, "Key Q");
        assert_eq!(l(Source::Key { key: "Q".into(), shift: true }).text, "Key Shift+Q");
        assert_eq!(l(Source::Controller { controller_id: 1, input_id: 3 }), Label { text: "BCF2000: Fader 3".into(), missing: false });
        assert_eq!(l(Source::Dmx { input_id: 2, universe: 1, channel: 14 }), Label { text: "Desk 0.0.1 ch 14".into(), missing: false });
        assert_eq!(l(Source::Mqtt { connection_id: 5, topic_id: 1 }), Label { text: "Home: Kitchen switch".into(), missing: false });
    }

    #[test]
    fn a_source_that_is_gone_says_so() {
        let n = names();
        let l = |s: Source| source_label(&s, &n);
        let gone_input = l(Source::Controller { controller_id: 1, input_id: 99 });
        assert!(gone_input.missing && gone_input.text.starts_with("BCF2000: (missing)"));
        assert!(l(Source::Controller { controller_id: 7, input_id: 1 }).text.starts_with("(missing) controller 7"));
        assert!(l(Source::Dmx { input_id: 5, universe: 1, channel: 1 }).missing);
        let other_universe = l(Source::Dmx { input_id: 2, universe: 9, channel: 1 });
        assert!(other_universe.missing && other_universe.text.contains("Desk"));
        let gone_topic = l(Source::Mqtt { connection_id: 5, topic_id: 9 });
        assert!(gone_topic.missing && gone_topic.text.starts_with("Home: (missing)"));
        assert!(l(Source::Mqtt { connection_id: 8, topic_id: 1 }).text.starts_with("(missing) MQTT connection 8"));
    }

    #[test]
    fn what_kind_of_source_it_is() {
        let n = names();
        assert_eq!(source_is_binary(&Source::Key { key: "A".into(), shift: false }, &n), Some(true));
        assert_eq!(source_is_binary(&Source::Dmx { input_id: 2, universe: 1, channel: 1 }, &n), Some(false));
        assert_eq!(source_is_binary(&Source::Controller { controller_id: 1, input_id: 4 }, &n), Some(true));
        assert_eq!(source_is_binary(&Source::Controller { controller_id: 1, input_id: 3 }, &n), Some(false));
        assert_eq!(source_is_binary(&Source::Controller { controller_id: 1, input_id: 8 }, &n), None);
        assert_eq!(source_is_binary(&Source::Mqtt { connection_id: 5, topic_id: 1 }, &n), Some(true));
        assert_eq!(source_is_binary(&Source::Mqtt { connection_id: 5, topic_id: 2 }, &n), Some(false));
        assert_eq!(source_is_binary(&Source::Mqtt { connection_id: 5, topic_id: 3 }, &n), None);
    }

    #[test]
    fn a_node_offers_its_settings_except_the_ones_that_reshape_it_and_its_hand_controls() {
        let mut shared = NodeSharedState::new(0, 0);
        shared.current_params = vec![
            ParamDef::Float { name: "Rate".into(), value: 1.0, min: 0.0, max: 2.0, step: 0.1, unit: "" },
            ParamDef::Bool { name: "Input enabled".into(), value: false },
            ParamDef::Choice { name: "Shape".into(), value: 0, options: vec!["a".into(), "b".into()] },
        ];
        shared.non_promotable = &["Input enabled"];
        shared.hand_controls = vec![HandControl::level("value"), HandControl::press("press")];
        let t = targets_of(&shared);
        let kinds: Vec<_> = t.iter().map(|t| (t.target.name().to_string(), t.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                ("Rate".to_string(), TargetKind::Float),
                ("Shape".to_string(), TargetKind::Choice(2)),
                ("value".to_string(), TargetKind::Level),
                ("press".to_string(), TargetKind::Press),
            ]
        );
        let gone = Target::Setting { name: "Old".into() };
        assert!(target_label_in(&gone, &t).missing);
        assert!(!target_label_in(&t[0].target, &t).missing);
    }
}
