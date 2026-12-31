//! Params exposed as input ports on demand.
//!
//! The user can promote any param of any node to an input in the inspector.
//! The node itself knows nothing about this: the graph owns the extra ports,
//! which come after the node's native inputs, and turns each incoming value
//! into a `set_param` call. Both `EngineGraph` and `InnerGraph` use this.

use serde::{Deserialize, Serialize};

use super::snapshots::{Player, SnapshotSet};
use super::types::{ParamDef, ParamValue, PortType, ProcessNode};

/// What kind of value a promoted param takes, and so what its port carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromotedKind {
    Float,
    Int,
    Bool,
    Choice,
    /// A choice between two (Up / Down, Logic / Number): a switch, so its
    /// input is a logic port. Low is the first option, high the second.
    Switch,
    /// Not a setting: the input that picks a snapshot.
    SnapshotSelect,
    /// Not a setting: the phase input that fades to the picked snapshot.
    SnapshotFade,
}

impl PromotedKind {
    pub fn of(def: &ParamDef) -> Self {
        match def {
            ParamDef::Float { .. } => PromotedKind::Float,
            ParamDef::Int { .. } => PromotedKind::Int,
            ParamDef::Bool { .. } => PromotedKind::Bool,
            ParamDef::Choice { options, .. } if options.len() == 2 => PromotedKind::Switch,
            ParamDef::Choice { .. } => PromotedKind::Choice,
        }
    }

    /// Choice reads a 0..1 signal spread across its options, so a phase or a
    /// fader can select any of them. With two options that is the same as
    /// switching at one half, which is what a logic signal does.
    pub fn port_type(self) -> PortType {
        match self {
            PromotedKind::Float | PromotedKind::Int => PortType::Untyped,
            PromotedKind::Bool | PromotedKind::Switch => PortType::Logic,
            PromotedKind::Choice | PromotedKind::SnapshotFade => PortType::Phase,
            PromotedKind::SnapshotSelect => PortType::Untyped,
        }
    }
}

/// A promoted param as the UI stores and saves it. Referenced by name so
/// saved projects survive a node reordering its params. The list's order is
/// the order of the extra ports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromotedParam {
    pub name: String,
    pub kind: PromotedKind,
}

/// The shape of a param's values: what a signal is converted to, and the
/// range it lands in. Promoted inputs and mappings share it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Spec {
    Float { min: f32, max: f32 },
    Int { min: i64, max: i64 },
    Bool,
    Choice { options: usize },
}

impl Spec {
    pub(crate) fn of(def: &ParamDef, unclamped: &[&str]) -> Self {
        match def {
            ParamDef::Float { name, .. } if unclamped.contains(&name.as_ref()) => {
                Spec::Float { min: f32::NEG_INFINITY, max: f32::INFINITY }
            }
            ParamDef::Float { min, max, .. } => Spec::Float { min: *min, max: *max },
            ParamDef::Int { min, max, .. } => Spec::Int { min: *min, max: *max },
            ParamDef::Bool { .. } => Spec::Bool,
            ParamDef::Choice { options, .. } => Spec::Choice { options: options.len() },
        }
    }

    pub(crate) fn convert(self, v: f32) -> ParamValue {
        match self {
            Spec::Float { min, max } => ParamValue::Float(v.clamp(min, max)),
            Spec::Int { min, max } => ParamValue::Int((v.round() as i64).clamp(min, max)),
            Spec::Bool => ParamValue::Bool(v >= 0.5),
            Spec::Choice { options } => {
                let last = options.saturating_sub(1);
                ParamValue::Choice(((v.clamp(0.0, 1.0) * options as f32) as usize).min(last))
            }
        }
    }

    /// A position from 0 to 1 over the whole range, as a param value: a
    /// Float or Int spans its range, a Bool switches at one half, a Choice
    /// spreads over its options.
    pub(crate) fn value_at(self, x: f32) -> ParamValue {
        let x = x.clamp(0.0, 1.0);
        match self {
            Spec::Float { min, max } => self.convert(min + x * (max - min)),
            Spec::Int { min, max } => self.convert(min as f32 + x * (max - min) as f32),
            Spec::Bool | Spec::Choice { .. } => self.convert(x),
        }
    }

    /// Where `value` sits from 0 to 1: the inverse of `from_unit` (the middle
    /// of its band for a Choice).
    pub(crate) fn to_unit(self, value: &ParamValue) -> f32 {
        let over = |v: f32, min: f32, max: f32| if max > min { ((v - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
        match self {
            Spec::Float { min, max } => over(value.as_f32(), min, max),
            Spec::Int { min, max } => over(value.as_i64() as f32, min as f32, max as f32),
            Spec::Bool => f32::from(value.as_f32() >= 0.5),
            Spec::Choice { options } => (value.as_usize() as f32 + 0.5) / options.max(1) as f32,
        }
    }

    /// The option after `value`, wrapping, for a Choice; `None` for any
    /// other shape.
    pub(crate) fn next_choice(self, value: &ParamValue) -> Option<ParamValue> {
        match self {
            Spec::Choice { options } if options > 0 => Some(ParamValue::Choice((value.as_usize() + 1) % options)),
            _ => None,
        }
    }
}

/// Whether two values of a param are the same one.
pub(crate) fn same_value(a: &ParamValue, b: &ParamValue) -> bool {
    match (a, b) {
        (ParamValue::Float(a), ParamValue::Float(b)) => a == b,
        (ParamValue::Int(a), ParamValue::Int(b)) => a == b,
        (ParamValue::Bool(a), ParamValue::Bool(b)) => a == b,
        (ParamValue::Choice(a), ParamValue::Choice(b)) => a == b,
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Param,
    SnapshotSelect,
    SnapshotFade,
}

struct Entry {
    role: Role,
    param_idx: usize,
    spec: Spec,
    /// Last value pushed, so `set_param` (which some nodes use to reset
    /// state) only runs when the signal actually moves a param.
    last: Option<ParamValue>,
    was_wired: bool,
}

/// Engine-side promoted ports of one node, in port order.
#[derive(Default)]
pub struct PromotedInputs {
    wanted: Vec<PromotedParam>,
    /// `None` where the node no longer has a param of that name; its port
    /// still exists so wire indices stay put.
    entries: Vec<Option<Entry>>,
    /// The node's `unclamped_input_params`, kept for `refresh`.
    unclamped: &'static [&'static str],
    player: Player,
}

impl PromotedInputs {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The list the UI last handed over, for a copy of the node to adopt.
    pub fn wanted(&self) -> &[PromotedParam] {
        &self.wanted
    }

    /// Adopt the UI's list, looking each name up in the node's current params.
    pub fn adopt(&mut self, wanted: &[PromotedParam], node: &dyn ProcessNode) {
        let params = node.params();
        self.unclamped = node.unclamped_input_params();
        let unclamped = self.unclamped;
        self.wanted = wanted.to_vec();
        self.entries = wanted
            .iter()
            .map(|w| {
                let special = match w.kind {
                    PromotedKind::SnapshotSelect => Some(Role::SnapshotSelect),
                    PromotedKind::SnapshotFade => Some(Role::SnapshotFade),
                    _ => None,
                };
                if let Some(role) = special {
                    return Some(Entry { role, param_idx: 0, spec: Spec::Bool, last: None, was_wired: false });
                }
                let idx = params.iter().position(|p| p.name() == w.name)?;
                Some(Entry {
                    role: Role::Param,
                    param_idx: idx,
                    spec: Spec::of(&params[idx], unclamped),
                    last: None,
                    was_wired: false,
                })
            })
            .collect();
    }

    /// Record which promoted ports have a wire this tick (`wired[slot]`).
    /// A param edited by hand while unwired may differ from `last`, so the
    /// cache is dropped whenever a wire comes (back).
    pub fn note_wiring(&mut self, wired: &[bool]) {
        for (entry, &w) in self.entries.iter_mut().zip(wired) {
            if let Some(e) = entry {
                if w && !e.was_wired {
                    e.last = None;
                }
                e.was_wired = w;
                match e.role {
                    Role::SnapshotSelect => self.player.select_wired = w,
                    Role::SnapshotFade => self.player.fade_wired = w,
                    Role::Param => {}
                }
            }
        }
    }

    /// Feed one tick's value for promoted port `slot`.
    pub fn apply(&mut self, node: &mut dyn ProcessNode, slot: usize, value: f32) {
        let Some(Some(entry)) = self.entries.get_mut(slot) else { return };
        match entry.role {
            Role::SnapshotSelect => return self.player.select_signal(value, node),
            Role::SnapshotFade => return self.player.set_fade_phase(value),
            Role::Param => {}
        }
        let converted = entry.spec.convert(value);
        let unchanged = entry.last.as_ref().is_some_and(|last| same_value(last, &converted));
        if !unchanged {
            entry.last = Some(converted.clone());
            node.set_param(entry.param_idx, converted);
        }
    }

    /// The UI's snapshot list, replacing ours.
    pub fn adopt_snapshots(&mut self, set: SnapshotSet) {
        self.player.adopt(set);
    }

    pub fn recall_snapshot(&mut self, index: usize, node: &mut dyn ProcessNode) {
        self.player.recall(index, node);
    }

    /// A select wire can recall a snapshot in the middle of a tick, writing
    /// the node's settings from inside `apply`.
    pub fn has_snapshot_select(&self) -> bool {
        self.entries.iter().flatten().any(|e| e.role == Role::SnapshotSelect)
    }

    /// A recall is fading: the player is writing settings every tick.
    pub fn snapshot_running(&self) -> bool {
        self.player.fading()
    }

    /// Once per tick, after the wires have been delivered.
    pub fn step_snapshots(&mut self, node: &mut dyn ProcessNode) {
        if !self.player.is_idle() {
            self.player.step(node);
        }
    }

    /// (active snapshot, whether a transition is running, how far it is) for
    /// the UI mirror.
    pub fn snapshot_state(&self) -> (Option<u64>, bool, f32) {
        (self.player.active(), self.player.fading(), self.player.progress())
    }

    /// Whether `refresh` has anything to do, so the caller can skip building `params`.
    pub fn wants_refresh(&self) -> bool {
        !self.wanted.is_empty()
    }

    /// Re-read ranges and indices, which can change with a node's mode.
    /// Called at UI sync rate rather than every tick since `params()` allocates.
    pub fn refresh(&mut self, params: &[ParamDef]) {
        let unclamped = self.unclamped;
        for (entry, w) in self.entries.iter_mut().zip(&self.wanted) {
            if let Some(e) = entry
                && e.role == Role::Param
                && let Some(idx) = params.iter().position(|p| p.name() == w.name)
            {
                e.param_idx = idx;
                e.spec = Spec::of(&params[idx], unclamped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_between_two_is_a_switch_with_a_logic_input() {
        let choice = |n: usize| ParamDef::Choice { name: "Direction".into(), value: 0, options: (0..n).map(|i| i.to_string().into()).collect() };
        assert_eq!(PromotedKind::of(&choice(2)), PromotedKind::Switch);
        assert_eq!(PromotedKind::Switch.port_type(), PortType::Logic);
        assert_eq!(PromotedKind::of(&choice(3)).port_type(), PortType::Phase);
        // Low is the first option and high the second.
        let spec = Spec::of(&choice(2), &[]);
        assert!(matches!(spec.convert(0.0), ParamValue::Choice(0)));
        assert!(matches!(spec.convert(1.0), ParamValue::Choice(1)));
    }

    #[test]
    fn float_is_clamped_to_its_range() {
        let spec = Spec::Float { min: 0.0, max: 2.0 };
        assert!(matches!(spec.convert(5.0), ParamValue::Float(v) if v == 2.0));
        assert!(matches!(spec.convert(-1.0), ParamValue::Float(v) if v == 0.0));
    }

    #[test]
    fn a_float_the_node_lists_as_unclamped_passes_any_value() {
        let def = ParamDef::Float { name: "Scale".into(), value: 1.0, min: -10.0, max: 10.0, step: 0.01, unit: "" };
        assert!(matches!(Spec::of(&def, &["Scale"]).convert(255.0), ParamValue::Float(v) if v == 255.0));
        assert!(matches!(Spec::of(&def, &[]).convert(255.0), ParamValue::Float(v) if v == 10.0));
    }

    #[test]
    fn int_rounds_and_clamps() {
        let spec = Spec::Int { min: -6, max: 6 };
        assert!(matches!(spec.convert(2.6), ParamValue::Int(3)));
        assert!(matches!(spec.convert(99.0), ParamValue::Int(6)));
    }

    #[test]
    fn bool_switches_at_half() {
        assert!(matches!(Spec::Bool.convert(0.49), ParamValue::Bool(false)));
        assert!(matches!(Spec::Bool.convert(0.5), ParamValue::Bool(true)));
    }

    #[test]
    fn choice_spreads_zero_to_one_over_the_options() {
        let spec = Spec::Choice { options: 5 };
        let pick = |v| match spec.convert(v) {
            ParamValue::Choice(i) => i,
            _ => unreachable!(),
        };
        assert_eq!(pick(0.0), 0);
        assert_eq!(pick(0.5), 2);
        assert_eq!(pick(0.99), 4);
        // The top of the range must not run past the last option.
        assert_eq!(pick(1.0), 4);
        assert_eq!(pick(3.0), 4);
    }

    #[test]
    fn a_unit_position_lands_on_the_whole_range_and_reads_back() {
        let float = Spec::Float { min: 10.0, max: 20.0 };
        assert!(matches!(float.value_at(0.5), ParamValue::Float(v) if v == 15.0));
        assert!(matches!(float.value_at(7.0), ParamValue::Float(v) if v == 20.0));
        assert_eq!(float.to_unit(&ParamValue::Float(12.5)), 0.25);
        let int = Spec::Int { min: -6, max: 6 };
        assert!(matches!(int.value_at(1.0), ParamValue::Int(6)));
        assert!(matches!(int.value_at(0.5), ParamValue::Int(0)));
        assert_eq!(int.to_unit(&ParamValue::Int(0)), 0.5);
        assert!(matches!(Spec::Bool.value_at(0.49), ParamValue::Bool(false)));
        assert!(matches!(Spec::Bool.value_at(0.5), ParamValue::Bool(true)));
        let choice = Spec::Choice { options: 4 };
        assert!(matches!(choice.value_at(1.0), ParamValue::Choice(3)));
        assert!(matches!(choice.value_at(0.3), ParamValue::Choice(1)));
        let mid = choice.to_unit(&ParamValue::Choice(1));
        assert!(matches!(choice.value_at(mid), ParamValue::Choice(1)), "an option reads back as itself");
        assert!(matches!(choice.next_choice(&ParamValue::Choice(3)), Some(ParamValue::Choice(0))));
        assert!(float.next_choice(&ParamValue::Float(1.0)).is_none());
    }

    #[test]
    fn snapshot_ports_recall_through_the_promoted_list() {
        use crate::engine::nodes::math::scale_offset::ScaleOffsetProcessNode;
        use crate::engine::snapshots::{SELECT_NAME, SnapshotSet, capture};
        use crate::engine::types::NodeId;

        let mut node = ScaleOffsetProcessNode::new(NodeId(1));
        let mut set = SnapshotSet::default();
        node.set_param(0, ParamValue::Float(1.0));
        set.add(None, capture(&node.params(), node.non_promotable_params()));
        node.set_param(0, ParamValue::Float(4.0));
        set.add(None, capture(&node.params(), node.non_promotable_params()));

        let mut p = PromotedInputs::default();
        p.adopt(
            &[PromotedParam { name: SELECT_NAME.into(), kind: PromotedKind::SnapshotSelect }],
            &node,
        );
        p.adopt_snapshots(set);
        p.apply(&mut node, 0, 0.0);
        let scale = |n: &ScaleOffsetProcessNode| match n.params()[0] {
            ParamDef::Float { value, .. } => value,
            _ => unreachable!(),
        };
        assert_eq!(scale(&node), 1.0);
        p.apply(&mut node, 0, 1.0);
        assert_eq!(scale(&node), 4.0);
        assert_eq!(PromotedKind::SnapshotSelect.port_type(), PortType::Untyped);
    }
}
