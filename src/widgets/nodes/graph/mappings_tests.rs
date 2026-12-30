//! Mappings with a real engine behind a real graph: the widgets come from the
//! app's node table, the engine commands are applied to a root `InnerGraph`,
//! and the keys and controllers are the shared state the app would publish.

use std::sync::Arc;

use parking_lot::Mutex;

use super::bus_through_tests::Rig;
use super::*;
use crate::dmx_input::{DmxInputConfig, DmxInputHub};
use crate::engine::mappings::sources::{SourceHub, install, tests::controller};
use crate::engine::mappings::{BinaryMode, Mapping, Source, Target};
use crate::engine::nodes::meta::subgraph::SubgraphProcessNode;
use crate::engine::types::{ProcessNode, SharedState};
use crate::input_controller::midi::MidiSource;

struct World {
    r: Rig,
    hub: SourceHub,
}

const FADER_IN: Source = Source::Controller { controller_id: 1, input_id: 10 };

fn key(name: &str) -> Source {
    Source::Key { key: name.into(), shift: false }
}

fn setting(name: &str) -> Target {
    Target::Setting { name: name.into() }
}

fn hand(name: &str) -> Target {
    Target::Hand { name: name.into() }
}

fn world() -> World {
    let controllers = Arc::new(Mutex::new(vec![controller(
        1,
        vec![(10, MidiSource::Cc { channel: 1, controller: 7 }), (11, MidiSource::Note { channel: 1, note: 36 })],
    )]));
    let dmx = DmxInputHub::idle();
    dmx.set_inputs(&[DmxInputConfig::new_art_net(4, "Desk")]);
    let hub = SourceHub::new(controllers, dmx, crate::mqtt::MqttHub::idle());
    install(hub.clone());
    World { r: Rig::new(), hub }
}

impl World {
    /// The engine has the nodes and has published their settings and controls.
    fn settle(&mut self) {
        self.r.pump();
        self.r.tick(40);
    }

    fn shared(&self, id: NodeId) -> SharedState {
        let level = self.r.g.active();
        let i = level.states.iter().position(|s| s.id == id).unwrap();
        level.nodes[i].shared_state().clone()
    }

    /// Map a target of a node of the open level, as the UI does, and let the
    /// engine take its first look at the source.
    fn map(&mut self, node: NodeId, source: Source, target: Target) -> u32 {
        let id = self.shared(node).lock().add_mapping(source, target).expect("the node offers the target");
        self.r.tick(2);
        id
    }

    fn engine_node(&self, path: &[NodeId], id: NodeId) -> &dyn ProcessNode {
        let mut graph = &self.r.root;
        for step in path {
            let i = graph.index_of(*step).expect("a subgraph");
            graph = &graph.nodes[i].as_any().downcast_ref::<SubgraphProcessNode>().expect("a subgraph").inner;
        }
        graph.nodes[graph.index_of(id).expect("a node")].as_ref()
    }

    fn param(&self, path: &[NodeId], id: NodeId, index: usize) -> ParamValue {
        self.engine_node(path, id).params()[index].as_value()
    }

    fn flag(&self, path: &[NodeId], fader: NodeId) -> bool {
        // Fader: Orientation, Input enabled, Mouse override, Bipolar.
        matches!(self.param(path, fader, 3), ParamValue::Bool(true))
    }

    fn fader_input(&self, v: f32) {
        self.hub.controllers.lock()[0].values[0] = v;
    }
}

#[test]
fn a_key_toggles_a_bool_setting() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    assert!(!w.flag(&[], fader));
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    assert!(w.flag(&[], fader));
    w.hub.keyboard.release("Q");
    w.r.tick(2);
    assert!(w.flag(&[], fader), "a toggle stays");
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    assert!(!w.flag(&[], fader));
}

#[test]
fn a_controller_fader_drives_a_float_over_part_of_its_range() {
    let mut w = world();
    let c = w.r.add("Const Value", &[]);
    w.settle();
    let (lo, hi) = match w.shared(c).lock().current_params[0] {
        ParamDef::Float { min, max, .. } => (min, max),
        _ => panic!("Value is a float"),
    };
    let id = w.map(c, FADER_IN, setting("Value"));
    w.shared(c).lock().edit_mapping(id, |m| {
        m.min = 0.25;
        m.max = 0.75;
    });
    w.fader_input(0.0);
    w.r.tick(2);
    w.fader_input(1.0);
    w.r.tick(2);
    let at = |x: f32| lo + (0.25 + 0.5 * x) * (hi - lo);
    assert!((w.r.read(c, 0) - at(1.0)).abs() < 1e-5);
    w.fader_input(0.5);
    w.r.tick(2);
    assert!((w.r.read(c, 0) - at(0.5)).abs() < 1e-5);
    // The engine tells the UI what the source is doing.
    w.r.tick(20);
    let live = w.shared(c).lock().mapping_live.clone();
    assert_eq!(live.len(), 1);
    assert_eq!((live[0].value, live[0].source_exists, live[0].target_exists), (Some(0.5), true, true));
}

#[test]
fn a_mapping_on_a_node_inside_a_subgraph_runs() {
    let mut w = world();
    let sub = w.r.subgraph(0, 0);
    w.r.enter(sub);
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    assert!(!w.flag(&[sub], fader));
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    assert!(w.flag(&[sub], fader));
}

#[test]
fn keys_pressed_while_a_subgraph_is_disabled_do_not_fire_when_it_comes_back() {
    let mut w = world();
    let sub = w.r.subgraph(0, 0);
    w.r.enter(sub);
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    let sub_state = {
        let root = &w.r.g.levels[0];
        let i = root.states.iter().position(|s| s.id == sub).unwrap();
        root.nodes[i].shared_state().clone()
    };
    sub_state.lock().disabled = true;
    w.r.tick(3);
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    w.hub.keyboard.release("Q");
    w.r.tick(2);
    sub_state.lock().disabled = false;
    w.r.tick(3);
    assert!(!w.flag(&[sub], fader), "the tap during the pause is not replayed");
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    assert!(w.flag(&[sub], fader), "a press after it is back works");
}

#[test]
fn a_fader_follows_a_source_through_its_hand_control() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    assert_eq!(w.shared(fader).lock().hand_controls.len(), 1, "the engine published what the mouse does");
    w.map(fader, FADER_IN, hand("value"));
    w.fader_input(0.3);
    w.r.tick(2);
    assert_eq!(w.r.read(fader, 0), 0.3);
    w.fader_input(0.8);
    w.r.tick(2);
    assert_eq!(w.r.read(fader, 0), 0.8);
}

#[test]
fn a_fader_with_an_input_and_no_override_does_not_follow_a_mapping() {
    let mut w = world();
    let fader = w.r.add("Fader", &[(1, ParamValue::Bool(true))]);
    w.settle();
    w.map(fader, FADER_IN, hand("value"));
    w.fader_input(0.9);
    w.r.tick(2);
    assert_eq!(w.r.read(fader, 0), 0.0, "the mouse would not sense it either");
}

fn button_output(w: &World, b: NodeId) -> f32 {
    w.r.read(b, 0)
}

#[test]
fn a_key_clicks_a_trigger_button_once_per_press() {
    let mut w = world();
    let b = w.r.add("Button", &[]);
    w.settle();
    w.map(b, key("G"), hand("press"));
    w.hub.keyboard.press("G", false);
    w.r.tick(1);
    assert_eq!(button_output(&w, b), 1.0);
    w.r.tick(1);
    assert_eq!(button_output(&w, b), 0.0, "a trigger is a pulse");
    w.hub.keyboard.release("G");
    w.r.tick(3);
    assert_eq!(button_output(&w, b), 0.0);
}

#[test]
fn a_key_flips_a_toggle_button_on_each_press() {
    let mut w = world();
    let b = w.r.add("Button", &[(0, ParamValue::Choice(1))]);
    w.settle();
    w.map(b, key("G"), hand("press"));
    for expected in [1.0, 0.0, 1.0] {
        w.hub.keyboard.press("G", false);
        w.r.tick(2);
        w.hub.keyboard.release("G");
        w.r.tick(2);
        assert_eq!(button_output(&w, b), expected);
    }
}

#[test]
fn a_tap_shorter_than_a_tick_still_fires_the_button_and_pulses_a_held_setting() {
    let mut w = world();
    let b = w.r.add("Button", &[]);
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(b, key("G"), hand("press"));
    let id = w.map(fader, key("H"), setting("Bipolar"));
    w.shared(fader).lock().edit_mapping(id, |m| m.binary = BinaryMode::Hold);
    w.r.tick(2);

    w.hub.keyboard.press("G", false);
    w.hub.keyboard.release("G");
    w.hub.keyboard.press("H", false);
    w.hub.keyboard.release("H");
    w.r.tick(1);
    assert_eq!(button_output(&w, b), 1.0, "the click was not lost");
    assert!(w.flag(&[], fader), "the setting was on for a tick");
    w.r.tick(1);
    assert!(!w.flag(&[], fader), "and off again");
    assert_eq!(button_output(&w, b), 0.0);
}

#[test]
fn a_dmx_channel_drives_a_fader() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.hub.dmx.apply_dmx(0, &[0, 0, 0], std::net::Ipv4Addr::new(2, 0, 0, 1));
    w.r.tick(2);
    w.map(fader, Source::Dmx { input_id: 4, universe: 0, channel: 3 }, hand("value"));
    w.hub.dmx.apply_dmx(0, &[0, 0, 255], std::net::Ipv4Addr::new(2, 0, 0, 1));
    w.r.tick(2);
    assert_eq!(w.r.read(fader, 0), 1.0);
}

#[test]
fn the_list_of_what_a_node_offers_comes_from_the_engine() {
    let mut w = world();
    let b = w.r.add("Button", &[]);
    let fader = w.r.add("Fader", &[]);
    w.settle();
    let names = |id| -> Vec<String> {
        crate::engine::mappings::labels::targets_of(&w.shared(id).lock()).iter().map(|t| t.target.name().to_string()).collect()
    };
    assert_eq!(names(b), ["Button mode", "Allow mouse override", "Reset", "press"], "Input enabled reshapes the node and is left out");
    assert_eq!(names(fader), ["Orientation", "Mouse override", "Bipolar", "Steps", "value"]);
    assert!(w.shared(b).lock().add_mapping(key("Z"), setting("Input enabled")).is_none());
}

#[test]
fn mappings_are_saved_with_the_node_and_come_back_on_load() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    let id = w.map(fader, key("Q"), setting("Bipolar"));
    w.shared(fader).lock().edit_mapping(id, |m| m.binary = BinaryMode::Hold);
    w.map(fader, FADER_IN, hand("value"));
    w.r.tick(20);
    let saved = crate::project::save_graph(&w.r.g);
    let json = serde_json::to_string(&saved).unwrap();
    assert!(json.contains("\"mappings\""));

    let mut again = world();
    let project: crate::project::ProjectFile = serde_json::from_str(&json).unwrap();
    crate::project::load_graph(&mut again.r.g, &project);
    again.settle();
    let shared = again.shared(fader);
    let s = shared.lock();
    assert_eq!(s.mappings, w.shared(fader).lock().mappings);
    assert_eq!(s.mappings.len(), 2);
    drop(s);
    // And they run: the loaded node is driven by the key.
    again.hub.keyboard.press("Q", false);
    again.r.tick(2);
    assert!(again.flag(&[], fader));
}

#[test]
fn a_node_without_mappings_saves_no_field() {
    let mut w = world();
    w.r.add("Fader", &[]);
    w.settle();
    let json = serde_json::to_string(&crate::project::save_graph(&w.r.g)).unwrap();
    assert!(!json.contains("mappings"), "an old reader and an old file need no change");
}

#[test]
fn duplicating_a_node_does_not_copy_what_drives_it() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    w.r.g.selected_nodes = vec![0];
    w.r.g.duplicate_selected();
    w.r.pump();
    let level = w.r.g.active();
    assert_eq!(level.nodes.len(), 2);
    let counts: Vec<usize> = level.nodes.iter().map(|n| n.shared_state().lock().mappings.len()).collect();
    assert_eq!(counts, [1, 0]);
}

#[test]
fn copy_paste_and_a_subgraph_copy_carry_no_mappings() {
    let mut w = world();
    let sub = w.r.subgraph(0, 0);
    w.r.enter(sub);
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    w.r.up();
    w.r.g.selected_nodes = vec![0];
    w.r.g.duplicate_selected();
    w.r.pump();
    let copy = w.r.g.root_level().nodes.iter().map(|n| n.node_id()).find(|id| *id != sub).expect("the copy");
    let inner = w.r.g.find_level_for_subgraph(copy).expect("its inner level");
    assert!(inner.nodes.iter().all(|n| n.shared_state().lock().mappings.is_empty()));
    let original = w.r.g.find_level_for_subgraph(sub).unwrap();
    assert!(original.nodes.iter().any(|n| !n.shared_state().lock().mappings.is_empty()), "the original keeps them");
}

#[test]
fn a_macro_made_from_a_subgraph_carries_no_mappings() {
    let mut w = world();
    let sub = w.r.subgraph(0, 0);
    w.r.enter(sub);
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    let mut inner = crate::project::save_level(w.r.g.find_level_for_subgraph(sub).unwrap(), &w.r.g);
    assert!(inner.nodes.iter().any(|n| !n.mappings.is_empty()));
    crate::project::strip_placements(&mut inner);
    assert!(inner.nodes.iter().all(|n| n.mappings.is_empty()));
}

#[test]
fn moving_a_node_into_a_subgraph_hands_its_mappings_to_the_new_engine_half() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    w.map(fader, key("Q"), setting("Bipolar"));
    w.r.g.selected_nodes = vec![0];
    w.r.g.move_selection_to_subgraph();
    w.r.pump();
    w.r.tick(40);
    let sub = w.r.g.root_level().nodes.iter().map(|n| n.node_id()).find(|id| *id != fader).expect("the new subgraph");
    let moved = w.r.g.find_level_for_subgraph(sub).unwrap().nodes.iter().find(|n| n.node_id() == fader).map(|n| n.shared_state().clone());
    assert_eq!(moved.expect("the node is inside").lock().mappings.len(), 1);
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    assert!(w.flag(&[sub], fader));
}

#[test]
fn a_mapping_list_edit_reaches_the_engine_and_removing_one_stops_it() {
    let mut w = world();
    let fader = w.r.add("Fader", &[]);
    w.settle();
    let id = w.map(fader, key("Q"), setting("Bipolar"));
    w.shared(fader).lock().remove_mapping(id);
    w.r.tick(2);
    w.hub.keyboard.press("Q", false);
    w.r.tick(2);
    assert!(!w.flag(&[], fader));
    let m: Vec<Mapping> = w.shared(fader).lock().mappings.clone();
    assert!(m.is_empty());
}
