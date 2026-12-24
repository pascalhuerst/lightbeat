use super::*;
use crate::engine::mappings::model::Source;
use crate::engine::mappings::sources::{SourceHub, begin_tick, install, tests::controller};
use crate::engine::types::{NodeId, PortDef};
use crate::input_controller::midi::MidiSource;
use parking_lot::Mutex;
use std::sync::Arc;

/// A node with one setting of each kind and two hand controls, which
/// remembers what was done to it.
struct Probe {
    id: NodeId,
    amount: f32,
    count: i64,
    flag: bool,
    shape: usize,
    level: f32,
    down: bool,
    sets: usize,
    hand_log: Vec<f32>,
}

impl Probe {
    fn new() -> Self {
        Self { id: NodeId(1), amount: 0.0, count: 0, flag: false, shape: 0, level: 0.0, down: false, sets: 0, hand_log: Vec::new() }
    }
}

impl ProcessNode for Probe {
    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Probe" }
    fn inputs(&self) -> &[PortDef] { &[] }
    fn outputs(&self) -> &[PortDef] { &[] }
    fn process(&mut self) {}
    fn non_promotable_params(&self) -> &'static [&'static str] { &["Locked"] }
    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Float { name: "Amount".into(), value: self.amount, min: 0.0, max: 10.0, step: 0.1, unit: "" },
            ParamDef::Int { name: "Count".into(), value: self.count, min: 0, max: 4 },
            ParamDef::Bool { name: "Flag".into(), value: self.flag },
            ParamDef::Choice { name: "Shape".into(), value: self.shape, options: vec!["a".into(), "b".into(), "c".into(), "d".into()] },
            ParamDef::Bool { name: "Locked".into(), value: false },
        ]
    }
    fn set_param(&mut self, index: usize, value: ParamValue) {
        self.sets += 1;
        match index {
            0 => self.amount = value.as_f32(),
            1 => self.count = value.as_i64(),
            2 => self.flag = value.as_usize() != 0,
            3 => self.shape = value.as_usize(),
            _ => {}
        }
    }
    fn hand_controls(&self) -> Vec<HandControl> {
        vec![HandControl::level("fader"), HandControl::press("go")]
    }
    fn hand_value(&self, _: usize) -> f32 { self.level }
    fn set_hand_control(&mut self, index: usize, value: f32) {
        self.hand_log.push(value);
        match index {
            0 => self.level = value,
            _ => self.down = value >= 0.5,
        }
    }
}

struct Rig {
    node: Probe,
    mappings: NodeMappings,
    hub: SourceHub,
}

const FADER: Source = Source::Controller { controller_id: 1, input_id: 10 };
const PAD: Source = Source::Controller { controller_id: 1, input_id: 11 };

fn key(name: &str) -> Source {
    Source::Key { key: name.into(), shift: false }
}

fn setting(name: &str) -> Target {
    Target::Setting { name: name.into() }
}

fn hand(name: &str) -> Target {
    Target::Hand { name: name.into() }
}

impl Rig {
    fn new() -> Self {
        let controllers = Arc::new(Mutex::new(vec![controller(
            1,
            vec![(10, MidiSource::Cc { channel: 1, controller: 7 }), (11, MidiSource::Note { channel: 1, note: 36 })],
        )]));
        let hub = SourceHub::new(controllers, crate::dmx_input::DmxInputHub::idle(), crate::mqtt::MqttHub::idle());
        install(hub.clone());
        Self { node: Probe::new(), mappings: NodeMappings::default(), hub }
    }

    fn list(&self) -> Vec<Mapping> {
        self.mappings.entries.iter().map(|e| e.m.clone()).collect()
    }

    /// Add a mapping and let one tick take the source's first value.
    fn map(&mut self, source: Source, target: Target, edit: impl FnOnce(&mut Mapping)) -> &mut Self {
        let mut list = self.list();
        let id = Mapping::next_id(&list);
        let mut m = Mapping::new(id, source, target, TargetKind::Float);
        edit(&mut m);
        list.push(m);
        self.mappings.adopt(&list, &self.node);
        self.tick();
        self
    }

    fn tick(&mut self) {
        begin_tick();
        self.mappings.step(&mut self.node, &mut []);
    }

    fn fader(&mut self, v: f32) {
        self.hub.controllers.lock()[0].values[0] = v;
        self.tick();
    }

    fn pad(&mut self, held: bool) {
        self.hub.controllers.lock()[0].values[1] = f32::from(held);
        self.tick();
    }

    fn tap(&mut self, k: &str) {
        self.hub.keyboard.press(k, false);
        self.tick();
        self.hub.keyboard.release(k);
        self.tick();
    }
}

#[test]
fn the_first_value_a_source_shows_is_only_remembered() {
    let mut r = Rig::new();
    r.hub.controllers.lock()[0].values[0] = 0.8;
    r.map(FADER, setting("Amount"), |_| {});
    r.tick();
    assert_eq!((r.node.amount, r.node.sets), (0.0, 0));
    r.fader(0.5);
    assert_eq!(r.node.amount, 5.0);
}

#[test]
fn a_fader_lands_on_each_kind_of_setting_the_way_a_wire_would() {
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |_| {}).map(FADER, setting("Count"), |_| {}).map(FADER, setting("Flag"), |_| {}).map(FADER, setting("Shape"), |_| {});
    r.fader(0.6);
    assert_eq!((r.node.count, r.node.flag, r.node.shape), (2, true, 2));
    assert!((r.node.amount - 6.0).abs() < 1e-5);
    r.fader(0.49);
    assert!(r.node.flag, "a Bool stays on inside the dead band");
    r.fader(0.4);
    assert!(!r.node.flag);
    r.fader(1.0);
    assert_eq!((r.node.amount, r.node.count, r.node.shape), (10.0, 4, 3));
}

#[test]
fn a_range_scales_the_source_and_a_larger_minimum_inverts_it() {
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |m| {
        m.min = 0.2;
        m.max = 0.6;
    });
    r.fader(1.0);
    assert!((r.node.amount - 6.0).abs() < 1e-5);
    r.fader(0.5);
    assert!((r.node.amount - 4.0).abs() < 1e-5);
    let mut inv = Rig::new();
    inv.map(FADER, setting("Amount"), |m| {
        m.min = 1.0;
        m.max = 0.0;
    });
    inv.fader(0.25);
    assert!((inv.node.amount - 7.5).abs() < 1e-5);
}

#[test]
fn a_hand_level_takes_the_scaled_value() {
    let mut r = Rig::new();
    r.map(FADER, hand("fader"), |_| {});
    r.fader(0.3);
    assert_eq!(r.node.level, 0.3);
}

#[test]
fn a_continuous_source_switches_a_press_with_hysteresis() {
    let mut r = Rig::new();
    r.map(FADER, hand("go"), |_| {});
    r.fader(0.52);
    assert!(!r.node.down, "inside the dead band");
    r.fader(0.56);
    assert!(r.node.down);
    r.fader(0.48);
    assert!(r.node.down, "and it stays down inside it");
    r.fader(0.4);
    assert!(!r.node.down);
    assert_eq!(r.node.hand_log, vec![1.0, 0.0]);
}

#[test]
fn pickup_waits_until_the_source_crosses_the_value_and_starts_over_when_something_else_moves_it() {
    let mut r = Rig::new();
    r.node.amount = 5.0;
    r.map(FADER, setting("Amount"), |m| m.takeover = Takeover::Pickup);
    r.fader(0.1);
    r.fader(0.3);
    assert_eq!(r.node.amount, 5.0, "below the target: nothing yet");
    r.fader(0.7);
    assert!((r.node.amount - 7.0).abs() < 1e-5, "it crossed 0.5 on the way and now follows");
    r.fader(0.2);
    assert!((r.node.amount - 2.0).abs() < 1e-5);
    // Another hand moves the setting: the fader has to find it again.
    r.node.amount = 9.0;
    r.fader(0.4);
    assert_eq!(r.node.amount, 9.0);
    r.fader(0.95);
    assert!((r.node.amount - 9.5).abs() < 1e-5);
}

#[test]
fn pickup_takes_hold_where_the_source_reaches_the_value_without_crossing() {
    let mut r = Rig::new();
    r.node.amount = 5.0;
    r.map(FADER, setting("Amount"), |m| m.takeover = Takeover::Pickup);
    r.fader(0.4);
    r.fader(0.49);
    assert!((r.node.amount - 4.9).abs() < 1e-5);
}

#[test]
fn hold_follows_the_key_down_and_up() {
    let mut r = Rig::new();
    r.map(key("Q"), setting("Flag"), |m| m.binary = BinaryMode::Hold);
    r.hub.keyboard.press("Q", false);
    r.tick();
    assert!(r.node.flag);
    r.hub.keyboard.release("Q");
    r.tick();
    assert!(!r.node.flag);
}

#[test]
fn hold_swings_a_float_between_the_ends_of_its_range() {
    let mut r = Rig::new();
    r.map(PAD, setting("Amount"), |m| {
        m.min = 0.1;
        m.max = 0.9;
    });
    r.pad(true);
    assert!((r.node.amount - 9.0).abs() < 1e-5);
    r.pad(false);
    assert!((r.node.amount - 1.0).abs() < 1e-5);
}

#[test]
fn toggle_flips_from_where_the_target_is_now() {
    let mut r = Rig::new();
    r.map(key("T"), setting("Flag"), |m| m.binary = BinaryMode::Toggle);
    r.tap("T");
    assert!(r.node.flag);
    r.tap("T");
    assert!(!r.node.flag);
    // Set by hand to the end a press would have gone to: the press goes the other way.
    r.node.flag = true;
    r.tap("T");
    assert!(!r.node.flag);
}

#[test]
fn toggle_on_a_float_goes_to_the_end_it_is_not_nearer_to() {
    let mut r = Rig::new();
    r.map(key("T"), setting("Amount"), |m| {
        m.binary = BinaryMode::Toggle;
        m.min = 0.2;
        m.max = 0.8;
    });
    r.tap("T");
    assert!((r.node.amount - 8.0).abs() < 1e-5);
    r.tap("T");
    assert!((r.node.amount - 2.0).abs() < 1e-5);
}

#[test]
fn step_walks_the_options_and_wraps() {
    let mut r = Rig::new();
    r.map(key("S"), setting("Shape"), |m| m.binary = BinaryMode::Step);
    let seen: Vec<usize> = (0..5)
        .map(|_| {
            r.tap("S");
            r.node.shape
        })
        .collect();
    assert_eq!(seen, [1, 2, 3, 0, 1]);
}

#[test]
fn a_press_hand_control_gets_the_source_passed_through() {
    let mut r = Rig::new();
    r.map(key("G"), hand("go"), |m| m.binary = BinaryMode::Toggle);
    r.hub.keyboard.press("G", false);
    r.tick();
    assert!(r.node.down);
    r.hub.keyboard.release("G");
    r.tick();
    assert!(!r.node.down, "whatever the mode, a press is a press");
}

#[test]
fn a_tap_inside_one_tick_still_shows_the_node_a_press_and_then_a_release() {
    let mut r = Rig::new();
    r.map(key("G"), hand("go"), |_| {});
    r.map(key("G"), setting("Flag"), |m| m.binary = BinaryMode::Hold);
    r.hub.keyboard.press("G", false);
    r.hub.keyboard.release("G");
    r.tick();
    assert!(r.node.down && r.node.flag, "the press is delivered");
    r.tick();
    assert!(!r.node.down && !r.node.flag, "and the release a tick later");
    r.tick();
    assert_eq!(r.node.hand_log, vec![1.0, 0.0]);
}

#[test]
fn a_missing_source_does_nothing_and_a_returning_one_starts_over() {
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |_| {});
    r.fader(0.5);
    r.hub.controllers.lock().clear();
    r.tick();
    assert_eq!(r.node.amount, 5.0);
    let mut live = Vec::new();
    r.mappings.live(&mut live);
    assert_eq!(live, vec![MappingLive { id: 1, value: None, events: 1, source_exists: false, target_exists: true }]);
    r.hub.controllers.lock().push(controller(1, vec![(10, MidiSource::Cc { channel: 1, controller: 7 })]));
    r.hub.controllers.lock()[0].values[0] = 0.9;
    r.tick();
    assert_eq!(r.node.amount, 5.0, "the first value is only remembered again");
}

#[test]
fn a_target_that_is_gone_or_refused_is_kept_and_does_nothing() {
    let mut r = Rig::new();
    r.map(FADER, setting("Locked"), |_| {});
    r.map(FADER, setting("Old name"), |_| {});
    r.map(FADER, hand("nothing"), |_| {});
    r.fader(0.9);
    r.fader(0.1);
    assert_eq!(r.node.sets, 0);
    let mut live = Vec::new();
    r.mappings.live(&mut live);
    assert_eq!(live.len(), 3);
    assert!(live.iter().all(|l| !l.target_exists && l.source_exists));
}

#[test]
fn editing_a_mapping_keeps_what_the_source_last_showed() {
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |_| {});
    r.fader(0.5);
    let mut list = r.list();
    list[0].max = 0.5;
    r.mappings.adopt(&list, &r.node);
    r.tick();
    assert_eq!(r.node.amount, 5.0, "no jump when only the range changed");
    r.fader(1.0);
    assert_eq!(r.node.amount, 5.0, "the new range is half of 10");
}

#[test]
fn a_setting_reaches_the_copies_of_a_laned_node_too() {
    use crate::engine::lanes::Lane;
    use crate::engine::promoted::PromotedInputs;
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |_| {});
    let mut copies = vec![Lane { node: Box::new(Probe::new()), promoted: PromotedInputs::default() }];
    r.hub.controllers.lock()[0].values[0] = 0.5;
    begin_tick();
    r.mappings.step(&mut r.node, &mut copies);
    let copy = copies[0].node.params();
    assert!(matches!(copy[0], ParamDef::Float { value, .. } if (value - 5.0).abs() < 1e-5));
    assert!((r.node.amount - 5.0).abs() < 1e-5);
}

#[test]
fn a_write_that_repeats_the_last_is_not_made_again() {
    let mut r = Rig::new();
    r.map(FADER, setting("Count"), |_| {});
    r.fader(0.50);
    let sets = r.node.sets;
    r.fader(0.51);
    r.fader(0.52);
    assert_eq!(r.node.sets, sets, "the same integer, so no set_param");
}

#[test]
fn the_live_state_names_the_value_the_source_gave() {
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |_| {});
    r.map(key("Q"), setting("Flag"), |_| {});
    r.fader(0.25);
    r.hub.keyboard.press("Q", false);
    r.tick();
    let mut live = Vec::new();
    r.mappings.live(&mut live);
    assert_eq!(
        live,
        vec![
            MappingLive { id: 1, value: Some(0.25), events: 1, source_exists: true, target_exists: true },
            MappingLive { id: 2, value: Some(1.0), events: 1, source_exists: true, target_exists: true },
        ]
    );
}

#[test]
fn the_events_count_every_move_press_and_release_even_a_tap_within_one_tick() {
    let mut r = Rig::new();
    r.map(FADER, setting("Amount"), |_| {});
    r.map(key("Q"), setting("Flag"), |_| {});
    r.fader(0.5);
    r.hub.keyboard.press("Q", false);
    r.hub.keyboard.release("Q");
    r.tick();
    let mut live = Vec::new();
    r.mappings.live(&mut live);
    assert_eq!(live[1].events, 2, "a press and a release that ended inside one tick are both seen");
    assert!(live[0].events >= 1, "a move counts");
}
