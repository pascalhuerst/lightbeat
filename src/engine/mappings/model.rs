//! What a mapping is, as the UI edits and the project saves it.
//!
//! A mapping belongs to one node: a source (a key, a controller input, a DMX
//! channel, an MQTT topic) drives a target (a setting of the node, or what the mouse does on
//! a control node). Names, not indices, point at targets, like promoted params
//! and snapshots do, so a node reordering its settings loses nothing.

use serde::{Deserialize, Serialize};

/// What drives a mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// A keyboard key by egui's stable name (`Key::name()`), held with or
    /// without Shift.
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shift: bool,
    },
    /// A learned input of a setup-level input controller.
    Controller { controller_id: u32, input_id: u32 },
    /// One channel of a DMX input (Art-Net from a desk). `channel` is 1 to 512.
    Dmx { input_id: u32, universe: u16, channel: u16 },
    /// A topic of an MQTT connection (a switch or a sensor on a broker).
    Mqtt { connection_id: u32, topic_id: u32 },
}

/// What a mapping drives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// One of the node's `params()`, by name.
    Setting { name: String },
    /// What the mouse does on a control node (`ProcessNode::hand_controls`).
    Hand { name: String },
}

impl Target {
    pub fn name(&self) -> &str {
        match self {
            Target::Setting { name } | Target::Hand { name } => name,
        }
    }
}

/// How a continuous source meets the target's current value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Takeover {
    /// The target jumps to the source.
    #[default]
    Immediate,
    /// The target stays until the source has crossed its value.
    Pickup,
}

/// What a press of a binary source does to a value target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryMode {
    /// At `max` while held, at `min` when released.
    #[default]
    Hold,
    /// Each press flips between `min` and `max`.
    Toggle,
    /// Each press goes to the next option of a Choice, wrapping. Elsewhere it
    /// acts as Toggle.
    Step,
}

fn zero() -> f32 {
    0.0
}

fn one() -> f32 {
    1.0
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    /// Unique within the node; live state and the UI refer to it.
    pub id: u32,
    pub source: Source,
    pub target: Target,
    /// The part of the target's range that counts, 0..1 of it. A `max` below
    /// `min` inverts.
    #[serde(default = "zero", skip_serializing_if = "is_zero")]
    pub min: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub max: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub takeover: Takeover,
    #[serde(default, skip_serializing_if = "is_default")]
    pub binary: BinaryMode,
}

impl Mapping {
    pub fn new(id: u32, source: Source, target: Target, kind: TargetKind) -> Self {
        Self { id, source, target, min: 0.0, max: 1.0, takeover: Takeover::Immediate, binary: kind.default_binary_mode() }
    }

    /// The id for a mapping added to `list`.
    pub fn next_id(list: &[Mapping]) -> u32 {
        list.iter().map(|m| m.id).max().map_or(1, |m| m + 1)
    }
}

/// What a control node offers as a hand target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandKind {
    /// A value from 0 to 1 (a fader, a pad axis).
    Level,
    /// Something pressed and released (a button).
    Press,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandControl {
    pub name: String,
    pub kind: HandKind,
    /// Drawn as a cell of its own (a group's fader or button), which carries
    /// its own LED, so the node's corner does not stand for it.
    pub cell: bool,
}

impl HandControl {
    pub fn level(name: impl Into<String>) -> Self {
        Self { name: name.into(), kind: HandKind::Level, cell: false }
    }

    pub fn press(name: impl Into<String>) -> Self {
        Self { name: name.into(), kind: HandKind::Press, cell: false }
    }

    pub fn in_cell(mut self) -> Self {
        self.cell = true;
        self
    }
}

/// The shape of a target, which decides what options make sense for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Float,
    Int,
    Bool,
    /// With this many options.
    Choice(usize),
    Level,
    Press,
}

/// The options that mean something for one pair of target and source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applicable {
    /// `min` and `max` scale the value.
    pub range: bool,
    /// `Pickup` is offered.
    pub takeover: bool,
    /// The binary modes to offer; empty for a continuous source and for a
    /// press, which the source passes through.
    pub modes: &'static [BinaryMode],
}

impl TargetKind {
    /// What a new mapping to this target starts with.
    pub fn default_binary_mode(self) -> BinaryMode {
        match self {
            TargetKind::Bool => BinaryMode::Toggle,
            TargetKind::Choice(_) => BinaryMode::Step,
            _ => BinaryMode::Hold,
        }
    }

    /// A target a source switches rather than moves: a continuous source is
    /// turned into on and off at one half.
    pub fn is_switch(self) -> bool {
        matches!(self, TargetKind::Bool | TargetKind::Press)
    }

    pub fn applicable(self, source_is_binary: bool) -> Applicable {
        const STEPPING: &[BinaryMode] = &[BinaryMode::Hold, BinaryMode::Toggle, BinaryMode::Step];
        const PLAIN: &[BinaryMode] = &[BinaryMode::Hold, BinaryMode::Toggle];
        let press = self == TargetKind::Press;
        Applicable {
            range: !press,
            takeover: !source_is_binary && !self.is_switch(),
            modes: match (source_is_binary, press) {
                (false, _) | (_, true) => &[],
                (true, false) if matches!(self, TargetKind::Choice(_)) => STEPPING,
                (true, false) => PLAIN,
            },
        }
    }
}

/// A target of a node, as the UI lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetInfo {
    pub target: Target,
    pub kind: TargetKind,
}

/// What the engine publishes about one mapping, every few ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MappingLive {
    pub id: u32,
    /// The last value the source gave (0 or 1 for a binary one); `None` while
    /// the source is missing.
    pub value: Option<f32>,
    /// Counts what the source did (moved, pressed, released); the UI blinks
    /// when it changes, which a press and release between two frames cannot hide.
    pub events: u32,
    pub source_exists: bool,
    pub target_exists: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mapping_at_its_defaults_saves_only_what_it_is() {
        let m = Mapping::new(
            3,
            Source::Key { key: "Q".into(), shift: false },
            Target::Setting { name: "Rate".into() },
            TargetKind::Float,
        );
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "id": 3, "source": { "kind": "key", "key": "Q" }, "target": { "kind": "setting", "name": "Rate" } })
        );
        assert_eq!(serde_json::from_value::<Mapping>(v).unwrap(), m);
    }

    #[test]
    fn every_option_survives_a_round_trip() {
        let m = Mapping {
            id: 9,
            source: Source::Dmx { input_id: 2, universe: 5, channel: 14 },
            target: Target::Hand { name: "fader 3".into() },
            min: 0.25,
            max: 0.0,
            takeover: Takeover::Pickup,
            binary: BinaryMode::Step,
        };
        let back: Mapping = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
        let c = Source::Controller { controller_id: 1, input_id: 7 };
        assert_eq!(serde_json::from_value::<Source>(serde_json::to_value(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn the_options_follow_the_pair_of_target_and_source() {
        let fader = TargetKind::Level.applicable(false);
        assert!(fader.range && fader.takeover && fader.modes.is_empty());
        let key_on_bool = TargetKind::Bool.applicable(true);
        assert!(key_on_bool.range && !key_on_bool.takeover && key_on_bool.modes == [BinaryMode::Hold, BinaryMode::Toggle]);
        assert!(TargetKind::Choice(3).applicable(true).modes.contains(&BinaryMode::Step));
        let press = TargetKind::Press.applicable(true);
        assert!(!press.range && press.modes.is_empty());
        assert!(!TargetKind::Bool.applicable(false).takeover, "a switch has no value to pick up");
    }

    #[test]
    fn new_mappings_start_with_the_mode_that_suits_the_target() {
        assert_eq!(TargetKind::Bool.default_binary_mode(), BinaryMode::Toggle);
        assert_eq!(TargetKind::Choice(4).default_binary_mode(), BinaryMode::Step);
        assert_eq!(TargetKind::Float.default_binary_mode(), BinaryMode::Hold);
    }

    #[test]
    fn ids_are_handed_out_above_the_largest() {
        let mk = |id| Mapping::new(id, Source::Key { key: "A".into(), shift: false }, Target::Setting { name: "x".into() }, TargetKind::Bool);
        assert_eq!(Mapping::next_id(&[]), 1);
        assert_eq!(Mapping::next_id(&[mk(2), mk(7)]), 8);
    }
}
