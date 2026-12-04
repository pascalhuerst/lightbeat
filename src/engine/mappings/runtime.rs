//! The engine half of a node's mappings.
//!
//! Every tick each mapping looks at its source and acts only when the source
//! changed (a continuous value moved, a binary one went down or up), so the
//! inspector, a wire into a promoted input, a snapshot recall and a mapping can
//! all set the same setting and the last one in simply wins. The first value a
//! source shows is only remembered: loading a project, plugging a controller in
//! or a desk starting to send never throws a setting around.

use super::model::{
    BinaryMode, HandControl, HandKind, Mapping, MappingLive, Takeover, Target, TargetKind,
};
use super::sources::{self, Reading};
use crate::engine::lanes::Lane;
use crate::engine::promoted::{Spec, same_value};
use crate::engine::types::{ParamDef, ParamValue, ProcessNode};

/// A switch target (a Bool, a button) driven by a continuous source turns on
/// above one half plus this and off below one half minus it.
const HYSTERESIS: f32 = 0.05;
/// A source this close to a target's value has reached it, for Pickup.
const PICKUP_REACH: f32 = 0.02;
/// A target this far from what a mapping last wrote was changed by something else.
const REWRITTEN: f32 = 1e-3;

#[derive(Clone, Copy)]
enum Resolved {
    /// The node has no such setting or control (any more); the mapping waits.
    Missing,
    Param { idx: usize, spec: Spec },
    Hand { idx: usize, kind: HandKind },
}

impl Resolved {
    fn kind(self) -> Option<TargetKind> {
        match self {
            Resolved::Missing => None,
            Resolved::Param { spec: Spec::Float { .. }, .. } => Some(TargetKind::Float),
            Resolved::Param { spec: Spec::Int { .. }, .. } => Some(TargetKind::Int),
            Resolved::Param { spec: Spec::Bool, .. } => Some(TargetKind::Bool),
            Resolved::Param { spec: Spec::Choice { options }, .. } => Some(TargetKind::Choice(options)),
            Resolved::Hand { kind: HandKind::Level, .. } => Some(TargetKind::Level),
            Resolved::Hand { kind: HandKind::Press, .. } => Some(TargetKind::Press),
        }
    }
}

/// What the source showed last tick.
enum Prev {
    Nothing,
    Level(f32),
    Pressed { held: bool, counts: Option<(u64, u64)> },
}

struct Entry {
    m: Mapping,
    target: Resolved,
    key_slot: Option<usize>,
    prev: Prev,
    /// Where a switch target stands, for the hysteresis.
    switched_on: bool,
    /// Pickup: the source has met the target's value.
    picked: bool,
    /// The target's value (0..1) after the last write, to notice another hand on it.
    written: Option<f32>,
    last_param: Option<ParamValue>,
    last_level: Option<f32>,
    /// A press and release both came within one tick: the release waits for
    /// the next, so the node sees the press at all.
    deferred_release: bool,
    seen: Option<f32>,
    /// How many times the source did something (moved, pressed, released), so
    /// the UI can blink for a tap that ended between two of its frames.
    events: u32,
}

impl Entry {
    fn new(m: Mapping) -> Self {
        Self {
            m,
            target: Resolved::Missing,
            key_slot: None,
            prev: Prev::Nothing,
            switched_on: false,
            picked: false,
            written: None,
            last_param: None,
            last_level: None,
            deferred_release: false,
            seen: None,
            events: 0,
        }
    }

    fn resolve(&mut self, params: &[ParamDef], hand: &[HandControl], not_settable: &[&str]) {
        self.target = match &self.m.target {
            Target::Setting { name } if !not_settable.contains(&name.as_str()) => params
                .iter()
                .position(|p| p.name() == name)
                .map_or(Resolved::Missing, |idx| Resolved::Param { idx, spec: Spec::of(&params[idx], &[]) }),
            Target::Hand { name } => hand
                .iter()
                .position(|h| h.name == *name)
                .map_or(Resolved::Missing, |idx| Resolved::Hand { idx, kind: hand[idx].kind }),
            Target::Setting { .. } => Resolved::Missing,
        };
        if self.key_slot.is_none() {
            self.key_slot = sources::key_slot(&self.m.source);
        }
    }

    /// `x` (0..1) through the mapping's range.
    fn scaled(&self, x: f32) -> f32 {
        self.m.min + (self.m.max - self.m.min) * x
    }

    fn step(&mut self, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        match sources::read(&self.m.source, self.key_slot) {
            Reading::Missing => {
                self.prev = Prev::Nothing;
                self.seen = None;
                self.deferred_release = false;
            }
            Reading::Continuous(x) => {
                self.seen = Some(x);
                match std::mem::replace(&mut self.prev, Prev::Level(x)) {
                    Prev::Level(before) if before != x => {
                        self.events = self.events.wrapping_add(1);
                        self.on_level(before, x, node, copies)
                    }
                    Prev::Level(_) => {}
                    _ => self.switched_on = self.scaled(x) >= 0.5,
                }
            }
            Reading::Binary { held, counts } => {
                self.seen = Some(f32::from(held));
                let (pressed, released) = match std::mem::replace(&mut self.prev, Prev::Pressed { held, counts }) {
                    Prev::Pressed { held: was, counts: before } => match (counts, before) {
                        (Some((p, r)), Some((bp, br))) => (p > bp, r > br),
                        _ => (held && !was, !held && was),
                    },
                    _ => (false, false),
                };
                self.events = self.events.wrapping_add(u32::from(pressed) + u32::from(released));
                if std::mem::take(&mut self.deferred_release) {
                    self.on_release(node, copies);
                }
                if pressed {
                    self.on_press(node, copies);
                    self.deferred_release = released && !held;
                } else if released {
                    self.on_release(node, copies);
                }
            }
        }
    }

    // -- a continuous source ---------------------------------------------------

    fn on_level(&mut self, before: f32, x: f32, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        let Some(kind) = self.target.kind() else { return };
        if kind.is_switch() {
            let y = self.scaled(x);
            let on = if self.switched_on { y >= 0.5 - HYSTERESIS } else { y >= 0.5 + HYSTERESIS };
            if on != self.switched_on {
                self.switched_on = on;
                self.set_switch(on, node, copies);
            }
            return;
        }
        if self.m.takeover == Takeover::Pickup && !self.has_picked_up(before, x, node) {
            return;
        }
        self.apply_unit(self.scaled(x), true, node, copies);
    }

    fn has_picked_up(&mut self, before: f32, x: f32, node: &dyn ProcessNode) -> bool {
        let Some(current) = self.current_unit(node) else { return false };
        if self.picked && self.written.is_some_and(|w| (current - w).abs() > REWRITTEN) {
            self.picked = false;
        }
        if !self.picked {
            let span = self.m.max - self.m.min;
            let at = if span.abs() > f32::EPSILON { (current - self.m.min) / span } else { current }.clamp(0.0, 1.0);
            self.picked = (before - at) * (x - at) <= 0.0 || (x - at).abs() <= PICKUP_REACH;
        }
        self.picked
    }

    // -- a binary source -------------------------------------------------------

    fn on_press(&mut self, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        match self.target {
            Resolved::Missing => {}
            Resolved::Hand { idx, kind: HandKind::Press } => node.set_hand_control(idx, 1.0),
            _ => match self.m.binary {
                BinaryMode::Hold => self.apply_unit(self.m.max, false, node, copies),
                BinaryMode::Toggle => self.toggle(node, copies),
                BinaryMode::Step => match self.target {
                    Resolved::Param { idx, spec } => {
                        let next = node.params().get(idx).and_then(|d| spec.next_choice(&d.as_value()));
                        match next {
                            Some(v) => self.put_param(idx, spec, v, false, node, copies),
                            None => self.toggle(node, copies),
                        }
                    }
                    _ => self.toggle(node, copies),
                },
            },
        }
    }

    fn on_release(&mut self, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        match self.target {
            Resolved::Hand { idx, kind: HandKind::Press } => node.set_hand_control(idx, 0.0),
            Resolved::Missing => {}
            _ if self.m.binary == BinaryMode::Hold => self.apply_unit(self.m.min, false, node, copies),
            _ => {}
        }
    }

    /// To the end of the range the target is not nearer to.
    fn toggle(&mut self, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        let Some(current) = self.current_unit(node) else { return };
        let to = if (current - self.m.max).abs() <= (current - self.m.min).abs() { self.m.min } else { self.m.max };
        self.apply_unit(to, false, node, copies);
    }

    // -- writing -----------------------------------------------------------------

    fn current_unit(&self, node: &dyn ProcessNode) -> Option<f32> {
        match self.target {
            Resolved::Param { idx, spec } => node.params().get(idx).map(|d| spec.to_unit(&d.as_value())),
            Resolved::Hand { idx, .. } => Some(node.hand_value(idx)),
            Resolved::Missing => None,
        }
    }

    /// A value from 0 to 1 of the target's range. `quiet` skips a write that
    /// repeats the last one, for a source that moves a little at a time.
    fn apply_unit(&mut self, y: f32, quiet: bool, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        match self.target {
            Resolved::Param { idx, spec } => {
                let v = spec.value_at(y);
                self.put_param(idx, spec, v, quiet, node, copies);
            }
            Resolved::Hand { idx, kind: HandKind::Level } => {
                let y = y.clamp(0.0, 1.0);
                if quiet && self.last_level == Some(y) {
                    return;
                }
                self.last_level = Some(y);
                self.written = Some(y);
                node.set_hand_control(idx, y);
            }
            Resolved::Hand { kind: HandKind::Press, .. } | Resolved::Missing => {}
        }
    }

    fn set_switch(&mut self, on: bool, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        match self.target {
            Resolved::Param { idx, spec } => self.put_param(idx, spec, ParamValue::Bool(on), true, node, copies),
            Resolved::Hand { idx, kind: HandKind::Press } => node.set_hand_control(idx, f32::from(on)),
            _ => {}
        }
    }

    fn put_param(&mut self, idx: usize, spec: Spec, v: ParamValue, quiet: bool, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        if quiet && self.last_param.as_ref().is_some_and(|last| same_value(last, &v)) {
            return;
        }
        self.written = Some(spec.to_unit(&v));
        for lane in copies.iter_mut() {
            lane.node.set_param(idx, v.clone());
        }
        node.set_param(idx, v.clone());
        self.last_param = Some(v);
    }
}

/// The mappings of one node, as the engine runs them.
#[derive(Default)]
pub struct NodeMappings {
    entries: Vec<Entry>,
}

impl NodeMappings {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Take the UI's list. A mapping that stays what it was (same id, source
    /// and target) keeps its state, so editing its range does not make the
    /// source start over.
    pub fn adopt(&mut self, list: &[Mapping], node: &dyn ProcessNode) {
        let mut old = std::mem::take(&mut self.entries);
        let params = node.params();
        let hand = node.hand_controls();
        let not_settable = node.non_promotable_params();
        self.entries = list
            .iter()
            .map(|m| {
                let kept = old.iter().position(|e| e.m.id == m.id && e.m.source == m.source && e.m.target == m.target);
                let mut e = match kept {
                    Some(i) => old.swap_remove(i),
                    None => Entry::new(m.clone()),
                };
                if e.m.takeover != m.takeover {
                    e.picked = false;
                }
                e.m = m.clone();
                e.last_param = None;
                e.last_level = None;
                e.resolve(&params, &hand, not_settable);
                e
            })
            .collect();
    }

    /// Look the targets up again: a mode change moves ranges and indices.
    pub fn refresh(&mut self, params: &[ParamDef], hand: &[HandControl], not_settable: &[&str]) {
        for e in &mut self.entries {
            e.resolve(params, hand, not_settable);
        }
    }

    /// Back to "never looked at the sources": the next reading is only
    /// remembered. For a graph that did not run for a while (a disabled
    /// subgraph), because key counters and controller values moved meanwhile
    /// and would otherwise all fire at once on its first tick back.
    pub fn forget(&mut self) {
        for e in &mut self.entries {
            e.prev = Prev::Nothing;
            e.seen = None;
            e.deferred_release = false;
            e.picked = false;
        }
    }

    /// Once per tick, before the nodes are processed.
    pub fn step(&mut self, node: &mut dyn ProcessNode, copies: &mut [Lane]) {
        for e in &mut self.entries {
            e.step(node, copies);
        }
    }

    pub fn live(&self, out: &mut Vec<MappingLive>) {
        out.clear();
        out.extend(self.entries.iter().map(|e| MappingLive {
            id: e.m.id,
            value: e.seen,
            events: e.events,
            source_exists: e.seen.is_some(),
            target_exists: !matches!(e.target, Resolved::Missing),
        }));
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
