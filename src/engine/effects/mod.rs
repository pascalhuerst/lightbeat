//! Light effects for groups of LED strips and fixtures.
//!
//! An *effect* node renders its own layer of pixels about 60 times a second
//! and hands it to the `EffectHub` under the name of the stack it is linked
//! to. A *stack* node blends its effects' layers, and the stacks sent to it,
//! in order and publishes one image; stacks form a tree. The top of a tree is
//! sent to an *output* node, which owns the layout and says which fixtures get
//! the picture. Once per frame the hub writes the outputs into the objects'
//! pixels, by priority. Effects never touch the objects themselves, so they
//! cannot fight over them and their order is explicit.
//!
//! Each stack also tells its children whether anything shows them (a muted
//! layer, a scene that is not on), and those skip rendering.
//!
//! Effects come in two kinds: a **Loop** is a function of a phase (a wave that
//! travels once per bar), a **Burst** is spawned by a trigger and lives for
//! a while (a ripple from the kick).

pub mod bar;
pub mod chase;
pub mod comet;
pub mod direction;
pub mod fill;
pub mod flash;
pub mod geometry;
pub mod hub;
pub mod node;
pub mod output;
pub mod remote;
pub mod ripple;
pub mod spark;
pub mod stack;
pub mod wave;

use std::time::{Duration, Instant};

use crate::color::Rgb;

pub use geometry::{Geometry, TargetSpec};
pub use hub::EffectHub;

/// One pixel of a layer: colour plus how much of the pixel the layer covers.
#[derive(Debug, Clone, Copy)]
pub struct Pixel {
    pub color: Rgb,
    pub alpha: f32,
}

impl Pixel {
    pub const CLEAR: Self = Self { color: Rgb::BLACK, alpha: 0.0 };
}

/// One buffer per target of a geometry, one pixel per LED.
pub type LayerBuffer = Vec<Vec<Pixel>>;

/// How often layers are rendered and the result is written to the LEDs. The
/// interfaces send at about 44 Hz, so rendering a thousand times a second, as
/// the old group nodes did, only burns CPU.
pub const RENDER_HZ: f64 = 60.0;

/// Lets a node render at `RENDER_HZ` while it still processes inputs every tick.
pub struct RenderGate {
    interval: Duration,
    last: Option<Instant>,
}

impl RenderGate {
    pub fn new() -> Self {
        Self { interval: Duration::from_secs_f64(1.0 / RENDER_HZ), last: None }
    }

    pub fn due(&mut self) -> bool {
        let now = Instant::now();
        match self.last {
            Some(t) if now.duration_since(t) < self.interval => false,
            _ => {
                self.last = Some(now);
                true
            }
        }
    }
}

impl Default for RenderGate {
    fn default() -> Self {
        Self::new()
    }
}

/// Brightest value in a layer, for activity meters.
pub fn layer_level(buf: &LayerBuffer) -> f32 {
    buf.iter()
        .flatten()
        .map(|p| p.alpha * p.color.r.max(p.color.g).max(p.color.b))
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use parking_lot::Mutex;
    use std::time::Duration;

    use super::fill::Fill;
    use super::hub::{OutputEntry, StackEntry};
    use super::node::EffectNode;
    use super::output::{OutputMode, OutputProcessNode};
    use super::ripple::Ripple;
    use super::stack::EffectStackProcessNode;
    use super::*;
    use crate::dmx_io::{ObjectStore, SharedObjectStore};
    use crate::engine::types::{NodeId, ProcessNode};
    use crate::objects::channel::{Channel, PixelFormat};
    use crate::objects::fixture::{DmxAddress, Fixture};
    use crate::objects::object::Object;

    fn store_with_strips(counts: &[usize]) -> SharedObjectStore {
        let mut objects = Vec::new();
        for (i, &n) in counts.iter().enumerate() {
            let mut f = Fixture::new(1, "strip");
            f.add_channel(Channel::led_strip("px", n, PixelFormat::rgb()));
            objects.push(Object::new(i as u32 + 1, "o", &f, DmxAddress::default()));
        }
        Arc::new(Mutex::new(ObjectStore { objects }))
    }

    fn pixel(store: &SharedObjectStore, object: u32, i: usize) -> Rgb {
        let s = store.lock();
        let v = &s.objects.iter().find(|o| o.id == object).unwrap().channels[0].values;
        Rgb::new(v[i * 3], v[i * 3 + 1], v[i * 3 + 2])
    }

    fn strips_json(targets: &[(u32, f32, f32)]) -> Vec<serde_json::Value> {
        targets.iter().map(|(id, a, b)| serde_json::json!({
            "kind": "strip", "object_id": id, "logical_start": a, "logical_end": b })).collect()
    }

    /// An output named "out" (node 100) over `targets`, showing `senders`.
    fn output(store: &SharedObjectStore, hub: &EffectHub, senders: &[u64], targets: &[(u32, f32, f32)]) -> OutputProcessNode {
        let mut out = OutputProcessNode::new(NodeId(100), hub.clone(), store.clone());
        out.load_data(&serde_json::json!({ "name": "out", "senders": senders, "targets": strips_json(targets) }));
        out
    }

    /// A stack sent to "out".
    fn stack_config(name: &str, layers: &[u64]) -> serde_json::Value {
        serde_json::json!({
            "name": name,
            "parent": "out",
            "layers": layers.iter().map(|id| serde_json::json!({ "node_id": id })).collect::<Vec<_>>(),
        })
    }

    /// The output and the stack "shelf" (node 1) it shows, over strip 1.
    fn shelf(store: &SharedObjectStore, hub: &EffectHub, layers: &[u64]) -> (OutputProcessNode, EffectStackProcessNode) {
        let out = output(store, hub, &[1], &[(1, 0.0, 1.0)]);
        let mut stack = EffectStackProcessNode::new(NodeId(1), hub.clone());
        stack.load_data(&stack_config("shelf", layers));
        (out, stack)
    }

    /// Run the nodes for a few frames, as the engine would.
    fn run(nodes: &mut [&mut dyn ProcessNode], hub: &EffectHub, store: &SharedObjectStore, frames: usize) {
        for _ in 0..frames {
            std::thread::sleep(Duration::from_millis(20));
            for n in nodes.iter_mut() {
                n.process();
            }
            hub.flatten(store);
        }
    }

    #[test]
    fn a_fill_in_a_stack_lights_the_strip() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[10]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "shelf" }));

        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        for i in 0..10 {
            assert!(pixel(&store, 1, i).r > 0.99, "pixel {i}");
        }
    }

    #[test]
    fn the_outputs_white_reaches_a_separate_white_fixture() {
        use crate::engine::types::ParamValue;
        use crate::objects::channel::WhiteMode;
        let mut f = Fixture::new(1, "strip");
        f.add_channel(Channel::led_strip("px", 2, PixelFormat::rgbw(3000).with_white(WhiteMode::Separate)));
        let store = Arc::new(Mutex::new(ObjectStore { objects: vec![Object::new(1, "o", &f, DmxAddress::default())] }));
        let hub = EffectHub::new();
        let (mut out, mut master, mut colour, mut base, _direct) = tree(&store, &hub);
        out.set_param(0, ParamValue::Float(0.5));

        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 8);
        let mut buf = [0u8; 512];
        store.lock().objects[0].write_dmx(&mut buf);
        // Full white fill: RGB as it is, the white byte is the output's level.
        assert_eq!(buf[..8], [255, 255, 255, 128, 255, 255, 255, 128]);
    }

    #[test]
    fn muting_a_layer_removes_it_from_the_image() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut config = stack_config("shelf", &[2]);
        config["layers"][0]["muted"] = true.into();
        stack.load_data(&config);
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "shelf" }));

        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        assert!(pixel(&store, 1, 0).r < 0.01);
    }

    #[test]
    fn a_trigger_sends_a_ring_out_from_the_origin_which_then_fades() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[101]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut ripple = EffectNode::new(NodeId(2), Ripple::default(), hub.clone());
        ripple.load_data(&serde_json::json!({ "stack": "shelf" }));
        // Narrow and fast, so a short test sees the ring move.
        ripple.set_param(1, crate::engine::types::ParamValue::Float(4.0));
        ripple.set_param(2, crate::engine::types::ParamValue::Float(0.2));
        ripple.set_param(3, crate::engine::types::ParamValue::Float(0.6));

        run(&mut [&mut out, &mut stack, &mut ripple], &hub, &store, 2);
        assert!(pixel(&store, 1, 50).r < 0.01, "nothing before the trigger");

        ripple.write_input(0, 1.0);
        ripple.write_input(0, 0.0);
        // The stack blends the layers of the frame before, so allow two frames.
        run(&mut [&mut out, &mut stack, &mut ripple], &hub, &store, 2);
        let near_centre: f32 = (20..=80).map(|i| pixel(&store, 1, i).r).fold(0.0, f32::max);
        assert!(near_centre > 0.5, "a ring is moving out from the centre ({near_centre})");
        assert!(pixel(&store, 1, 3).r < 0.01, "and has not reached the end");

        run(&mut [&mut out, &mut stack, &mut ripple], &hub, &store, 8);
        let lit: f32 = (0..101).map(|i| pixel(&store, 1, i).r).sum();
        assert!(lit < 0.01, "gone once its decay time has passed, but {lit} is left");
    }

    #[test]
    fn a_trigger_throws_sparks_that_light_the_strip_and_burn_out() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[101]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut sparks = EffectNode::new(NodeId(2), super::spark::SparkBurst::default(), hub.clone());
        sparks.load_data(&serde_json::json!({ "stack": "shelf" }));
        // Short lived, so a short test sees them burn out.
        sparks.set_param(5, crate::engine::types::ParamValue::Float(0.2));
        run(&mut [&mut out, &mut stack, &mut sparks], &hub, &store, 2);
        assert!((0..101).all(|i| pixel(&store, 1, i).r < 0.01), "dark before the trigger");

        sparks.write_input(0, 1.0);
        sparks.write_input(0, 0.0);
        run(&mut [&mut out, &mut stack, &mut sparks], &hub, &store, 3);
        let lit = (0..101).filter(|&i| pixel(&store, 1, i).r > 0.05).count();
        assert!(lit > 0, "something is burning");

        run(&mut [&mut out, &mut stack, &mut sparks], &hub, &store, 15);
        let left: f32 = (0..101).map(|i| pixel(&store, 1, i).r).sum();
        assert!(left < 0.01, "all burnt out, but {left} is left");
    }

    #[test]
    fn a_trigger_pulse_shorter_than_a_frame_is_not_lost() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[11]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut ripple = EffectNode::new(NodeId(2), Ripple::default(), hub.clone());
        ripple.load_data(&serde_json::json!({ "stack": "shelf" }));
        run(&mut [&mut out, &mut stack, &mut ripple], &hub, &store, 2);

        // High and low within one tick, before the effect ever sees a frame.
        ripple.write_input(0, 1.0);
        ripple.write_input(0, 0.0);
        ripple.process();
        assert_eq!(ripple.read_input(0), 0.0);
        run(&mut [&mut out, &mut stack, &mut ripple], &hub, &store, 2);
        let lit: f32 = (0..11).map(|i| pixel(&store, 1, i).r).sum();
        assert!(lit > 0.1, "the ripple was spawned");
    }

    fn strip_geometry(store: &SharedObjectStore, object_id: u32) -> Arc<Geometry> {
        Arc::new(Geometry::resolve(
            &[geometry::TargetSpec::Strip { object_id, logical_start: 0.0, logical_end: 1.0, y: None }],
            &store.lock(),
        ))
    }

    /// Output `id` on strip `object`, fed by stack `id + 1000` with a solid
    /// colour of the given coverage.
    fn feed(hub: &EffectHub, store: &SharedObjectStore, id: u64, object: u32, color: Rgb, alpha: f32) {
        let geometry = strip_geometry(store, object);
        let mut state = hub.lock();
        state.stacks.insert(id + 1000, StackEntry {
            name: format!("s{id}"),
            parent: format!("o{id}"),
            amount: 1.0,
            buf: geometry.targets.iter().map(|t| vec![Pixel { color, alpha }; t.count]).collect(),
        });
        state.outputs.insert(id, OutputEntry {
            name: format!("o{id}"),
            source: Some(id + 1000),
            amount: 1.0,
            white: 0.0,
            network: false,
            mode: OutputMode::Override,
            priority: 0,
            geometry,
            refreshed: std::time::Instant::now(),
        });
    }

    fn with_output(hub: &EffectHub, id: u64, f: impl FnOnce(&mut OutputEntry)) {
        f(hub.lock().outputs.get_mut(&id).unwrap());
    }

    fn close(a: Rgb, b: Rgb) -> bool {
        (a.r - b.r).abs() < 0.01 && (a.g - b.g).abs() < 0.01 && (a.b - b.b).abs() < 0.01
    }

    #[test]
    fn a_network_output_is_not_written_to_the_objects_while_one_next_to_it_is() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3, 3]));
        feed(&hub, &store, 1, 1, RED, 1.0);
        feed(&hub, &store, 2, 2, RED, 1.0);
        with_output(&hub, 2, |o| o.network = true);
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), RED);
        assert_eq!(pixel(&store, 2, 0), Rgb::BLACK, "the network output leaves its objects alone");

        // Switching an output to the network lets go of what it lit.
        with_output(&hub, 1, |o| o.network = true);
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), Rgb::BLACK);
    }

    #[test]
    fn outputs_on_one_fixture_lie_by_priority_and_then_by_node_id() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3]));
        // Inserted the later one first, so only the ids can decide the order.
        feed(&hub, &store, 2, 1, BLUE, 1.0);
        feed(&hub, &store, 1, 1, RED, 1.0);
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), BLUE, "equal priority: the higher node id is on top");

        with_output(&hub, 1, |o| o.priority = 1);
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), RED, "priority beats the id");

        with_output(&hub, 2, |o| o.priority = 2);
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), BLUE);

        with_output(&hub, 2, |o| o.amount = 0.5);
        hub.flatten(&store);
        assert!(close(pixel(&store, 1, 0), Rgb::new(0.5, 0.0, 0.5)), "{:?}", pixel(&store, 1, 0));
    }

    #[test]
    fn an_override_output_shows_the_lower_one_where_it_is_transparent() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3]));
        feed(&hub, &store, 1, 1, RED, 1.0);
        feed(&hub, &store, 2, 1, BLUE, 0.0);
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), RED);
        hub.lock().stacks.get_mut(&1002).unwrap().buf[0][1].alpha = 1.0;
        hub.flatten(&store);
        assert_eq!((pixel(&store, 1, 0), pixel(&store, 1, 1)), (RED, BLUE));
    }

    #[test]
    fn htp_takes_the_brighter_and_add_adds() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3]));
        feed(&hub, &store, 1, 1, Rgb::new(0.6, 0.2, 0.0), 1.0);
        feed(&hub, &store, 2, 1, Rgb::new(0.2, 0.6, 0.2), 1.0);
        with_output(&hub, 2, |o| o.mode = OutputMode::Htp);
        hub.flatten(&store);
        assert!(close(pixel(&store, 1, 0), Rgb::new(0.6, 0.6, 0.2)), "{:?}", pixel(&store, 1, 0));

        with_output(&hub, 2, |o| o.mode = OutputMode::Add);
        hub.flatten(&store);
        assert!(close(pixel(&store, 1, 0), Rgb::new(0.8, 0.8, 0.2)), "{:?}", pixel(&store, 1, 0));

        // The mode is that of the upper output: the lower one's has nothing under it.
        with_output(&hub, 2, |o| o.mode = OutputMode::Override);
        with_output(&hub, 1, |o| o.mode = OutputMode::Add);
        hub.flatten(&store);
        assert!(close(pixel(&store, 1, 0), Rgb::new(0.2, 0.6, 0.2)), "{:?}", pixel(&store, 1, 0));
    }

    #[test]
    fn the_white_level_is_that_of_the_highest_output_on_the_fixture() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3]));
        feed(&hub, &store, 1, 1, RED, 1.0);
        feed(&hub, &store, 2, 1, BLUE, 1.0);
        with_output(&hub, 1, |o| {
            o.white = 0.75;
            o.priority = 5;
        });
        with_output(&hub, 2, |o| o.white = 0.25);
        hub.flatten(&store);
        assert_eq!(store.lock().objects[0].channels[0].white_level, 0.75);
    }

    #[test]
    fn an_output_shows_only_its_source_and_the_others_are_not_rendered() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let mut out = output(&store, &hub, &[2, 3], &[(1, 0.0, 1.0)]);
        let mut first = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        first.load_data(&serde_json::json!({ "stack": "out" }));
        let mut second = EffectNode::new(NodeId(3), Fill::default(), hub.clone());
        second.load_data(&serde_json::json!({ "stack": "out" }));
        run(&mut [&mut out, &mut first, &mut second], &hub, &store, 4);
        assert!(pixel(&store, 1, 0).r > 0.99, "an effect can be sent to an output directly");
        let state = hub.lock();
        assert!(state.layers.contains_key(&2) && !state.layers.contains_key(&3));
        assert!(state.is_unwanted(3) && !state.is_unwanted(2));
    }

    #[test]
    fn a_source_that_is_not_sent_to_the_output_shows_nothing() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        feed(&hub, &store, 1, 1, RED, 1.0);
        hub.lock().stacks.get_mut(&1001).unwrap().parent = "elsewhere".into();
        hub.flatten(&store);
        assert_eq!(pixel(&store, 1, 0), Rgb::BLACK);
    }

    #[test]
    fn a_fixtures_target_spreads_strips_over_the_axis_and_lights_the_picked_ones() {
        use crate::objects::group::Group;
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4, 4, 4]));
        let mut picked = Group::new(0, "");
        picked.object_ids = vec![1, 3];
        let specs = Geometry::target_specs(&picked, &store.lock().objects);
        assert_eq!(specs, vec![
            geometry::TargetSpec::Strip { object_id: 1, logical_start: 0.0, logical_end: 1.0, y: None },
            geometry::TargetSpec::Strip { object_id: 3, logical_start: 0.0, logical_end: 1.0, y: None },
        ]);
        let mut out = OutputProcessNode::new(NodeId(100), hub.clone(), store.clone());
        out.load_data(&serde_json::json!({ "name": "out", "target": "fixtures", "fixture_ids": [1, 3], "senders": [2], "targets": specs }));
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "out" }));
        run(&mut [&mut out, &mut fill], &hub, &store, 4);
        assert!(pixel(&store, 1, 3).r > 0.99 && pixel(&store, 3, 3).r > 0.99);
        assert_eq!(pixel(&store, 2, 0), Rgb::BLACK);
    }

    /// An output over strip 1 showing the stack `Master`, a child stack
    /// `Colour` sent to that, and effects linked to each.
    fn tree(store: &SharedObjectStore, hub: &EffectHub) -> (OutputProcessNode, EffectStackProcessNode, EffectStackProcessNode, EffectNode<Fill>, EffectNode<Fill>) {
        let out = output(store, hub, &[1], &[(1, 0.0, 1.0)]);
        let mut master = EffectStackProcessNode::new(NodeId(1), hub.clone());
        master.load_data(&stack_config("Master", &[2]));
        let mut colour = EffectStackProcessNode::new(NodeId(2), hub.clone());
        colour.load_data(&serde_json::json!({ "name": "Colour", "parent": "Master", "layers": [{"node_id": 3}] }));
        let mut base = EffectNode::new(NodeId(3), Fill::default(), hub.clone());
        base.load_data(&serde_json::json!({ "stack": "Colour" }));
        let mut direct = EffectNode::new(NodeId(4), Fill::default(), hub.clone());
        direct.load_data(&serde_json::json!({ "stack": "Master" }));
        (out, master, colour, base, direct)
    }

    fn muted_colour() -> serde_json::Value {
        serde_json::json!({ "name": "Master", "parent": "out", "layers": [{"node_id": 2, "muted": true}] })
    }

    #[test]
    fn a_stack_sent_to_another_blends_into_it_and_inherits_its_groups() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[6]));
        let (mut out, mut master, mut colour, mut base, _direct) = tree(&store, &hub);
        // The child has no groups of its own; the fill reaches the strip through two levels.
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 8);
        for i in 0..6 {
            assert!(pixel(&store, 1, i).r > 0.99, "pixel {i}");
        }
        // Nothing is written by the stacks themselves: remove the output and it goes dark.
        drop(out);
        hub.flatten(&store);
        assert!(pixel(&store, 1, 0).r < 0.01);
    }

    #[test]
    fn a_child_stacks_amount_and_its_opacity_in_the_parent_scale_its_image() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master, mut colour, mut base, _direct) = tree(&store, &hub);
        colour.write_input(0, 0.5);
        colour.set_input_connections(&[true, false, false]);
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 8);
        assert!((pixel(&store, 1, 0).r - 0.5).abs() < 0.02, "half of white over black");
    }

    #[test]
    fn muting_a_child_stack_in_the_parent_removes_it() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master, mut colour, mut base, _direct) = tree(&store, &hub);
        master.load_data(&muted_colour());
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 8);
        assert!(pixel(&store, 1, 0).r < 0.01);
    }

    #[test]
    fn a_stack_whose_parent_is_missing_shows_nothing() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (_out, _master, mut colour, mut base, _direct) = tree(&store, &hub);
        run(&mut [&mut colour, &mut base], &hub, &store, 6);
        assert!(!hub.lock().stacks.contains_key(&2), "nothing to inherit geometry from, so nothing is published");
    }

    #[test]
    fn a_stack_sent_nowhere_publishes_nothing_and_what_is_under_it_is_not_rendered() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "shelf" }));
        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        assert!(pixel(&store, 1, 0).r > 0.99);

        stack.load_data(&serde_json::json!({ "name": "shelf", "layers": [{"node_id": 2}] }));
        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        let state = hub.lock();
        assert!(!state.stacks.contains_key(&1) && !state.geometry.contains_key("shelf"));
        assert!(state.is_unwanted(2) && !state.layers.contains_key(&2));
        drop(state);
        assert!(pixel(&store, 1, 0).r < 0.01);
    }

    /// An output showing `Master`, a stack in scenes mode with `colours` as
    /// scenes, each published as if by a stack sent to it (node ids 2, 3, ...).
    fn scenes(store: &SharedObjectStore, hub: &EffectHub, colours: &[Rgb]) -> (OutputProcessNode, EffectStackProcessNode) {
        let out = output(store, hub, &[1], &[(1, 0.0, 1.0)]);
        let mut master = EffectStackProcessNode::new(NodeId(1), hub.clone());
        master.load_data(&serde_json::json!({
            "name": "Master",
            "parent": "out",
            "mode": "scenes",
            "layers": (0..colours.len()).map(|i| serde_json::json!({ "node_id": i as u64 + 2 })).collect::<Vec<_>>(),
        }));
        let geometry = strip_geometry(store, 1);
        for (i, c) in colours.iter().enumerate() {
            hub.lock().stacks.insert(
                i as u64 + 2,
                StackEntry {
                    name: format!("Scene {i}"),
                    parent: "Master".into(),
                    amount: 1.0,
                    buf: geometry.targets.iter().map(|t| vec![Pixel { color: *c, alpha: 1.0 }; t.count]).collect(),
                },
            );
        }
        (out, master)
    }

    const RED: Rgb = Rgb::new(1.0, 0.0, 0.0);
    const BLUE: Rgb = Rgb::new(0.0, 0.0, 1.0);

    #[test]
    fn scenes_show_the_one_the_scene_input_names_and_a_change_without_a_fade_is_a_cut() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master) = scenes(&store, &hub, &[RED, BLUE]);
        run(&mut [&mut out, &mut master], &hub, &store, 4);
        assert_eq!(pixel(&store, 1, 0), RED, "scene 0 is the first in the list");

        master.set_input_connections(&[false, true, false]);
        master.write_input(1, 1.0);
        run(&mut [&mut out, &mut master], &hub, &store, 4);
        assert_eq!(pixel(&store, 1, 0), BLUE);
    }

    #[test]
    fn a_fade_is_a_straight_crossfade_and_a_scene_alone_is_not_dimmed_by_the_ones_it_leaves() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master) = scenes(&store, &hub, &[RED, BLUE]);
        master.set_input_connections(&[false, true, true]);
        master.write_input(2, 1.0);
        run(&mut [&mut out, &mut master], &hub, &store, 3);

        // The scene changes, and the fade restarts a moment later.
        master.write_input(1, 1.0);
        master.process();
        master.process();
        master.write_input(2, 0.0);
        // Ticks pass faster than frames; let the fade's start settle.
        for _ in 0..12 {
            master.process();
        }
        run(&mut [&mut out, &mut master], &hub, &store, 3);
        assert_eq!(pixel(&store, 1, 0), RED, "nothing has faded yet");

        master.write_input(2, 0.5);
        run(&mut [&mut out, &mut master], &hub, &store, 3);
        let p = pixel(&store, 1, 0);
        assert!((p.r - 0.5).abs() < 0.01 && (p.b - 0.5).abs() < 0.01 && p.g < 0.01, "halfway: {p:?}");

        master.write_input(2, 1.0);
        run(&mut [&mut out, &mut master], &hub, &store, 3);
        assert_eq!(pixel(&store, 1, 0), BLUE);
    }

    #[test]
    fn a_crossfade_between_equal_scenes_does_not_dip() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let white = Rgb::new(1.0, 1.0, 1.0);
        let (mut out, mut master) = scenes(&store, &hub, &[white, white, white]);
        master.set_input_connections(&[false, true, true]);
        master.write_input(2, 1.0);
        run(&mut [&mut out, &mut master], &hub, &store, 2);
        master.write_input(1, 2.0);
        master.process();
        master.process();
        master.write_input(2, 0.0);
        for _ in 0..12 {
            master.process();
        }
        for fade in [0.0, 0.2, 0.5, 0.8] {
            master.write_input(2, fade);
            run(&mut [&mut out, &mut master], &hub, &store, 3);
            let p = pixel(&store, 1, 0);
            assert!(p.r > 0.99 && p.g > 0.99 && p.b > 0.99, "at {fade}: {p:?}");
        }
    }

    #[test]
    fn a_scenes_own_amount_and_opacity_dim_it() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master) = scenes(&store, &hub, &[RED, BLUE]);
        hub.lock().stacks.get_mut(&2).unwrap().amount = 0.5;
        run(&mut [&mut out, &mut master], &hub, &store, 4);
        let p = pixel(&store, 1, 0);
        assert!((p.r - 0.5).abs() < 0.02 && p.b < 0.01, "{p:?}");
    }

    #[test]
    fn a_muted_scene_shows_nothing_and_leaves_the_others_alone() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master) = scenes(&store, &hub, &[RED, BLUE]);
        master.load_data(&serde_json::json!({
            "name": "Master", "parent": "out", "mode": "scenes",
            "layers": [{"node_id": 2, "muted": true}, {"node_id": 3}],
        }));
        run(&mut [&mut out, &mut master], &hub, &store, 4);
        assert!(pixel(&store, 1, 0).r < 0.01, "scene 0 is muted, so it is dark");
        master.set_input_connections(&[false, true, false]);
        master.write_input(1, 1.0);
        run(&mut [&mut out, &mut master], &hub, &store, 4);
        assert_eq!(pixel(&store, 1, 0), BLUE);
    }

    /// An output showing `Master`, a stack in scenes mode with two child
    /// stacks `A` and `B`, each with a fill of its own (node ids 2 and 3 for
    /// the stacks, 4 and 5 for the fills).
    fn two_scenes(store: &SharedObjectStore, hub: &EffectHub) -> (OutputProcessNode, EffectStackProcessNode, EffectStackProcessNode, EffectStackProcessNode, EffectNode<Fill>, EffectNode<Fill>) {
        let out = output(store, hub, &[1], &[(1, 0.0, 1.0)]);
        let mut master = EffectStackProcessNode::new(NodeId(1), hub.clone());
        master.load_data(&serde_json::json!({
            "name": "Master", "parent": "out", "mode": "scenes",
            "layers": [{"node_id": 2}, {"node_id": 3}],
        }));
        let mut a = EffectStackProcessNode::new(NodeId(2), hub.clone());
        a.load_data(&serde_json::json!({ "name": "A", "parent": "Master", "layers": [{"node_id": 4}] }));
        let mut b = EffectStackProcessNode::new(NodeId(3), hub.clone());
        b.load_data(&serde_json::json!({ "name": "B", "parent": "Master", "layers": [{"node_id": 5}] }));
        // B is half as bright, so the two scenes can be told apart.
        b.write_input(0, 0.5);
        b.set_input_connections(&[true, false, false]);
        let mut fa = EffectNode::new(NodeId(4), Fill::default(), hub.clone());
        fa.load_data(&serde_json::json!({ "stack": "A" }));
        let mut fb = EffectNode::new(NodeId(5), Fill::default(), hub.clone());
        fb.load_data(&serde_json::json!({ "stack": "B" }));
        (out, master, a, b, fa, fb)
    }

    #[test]
    fn only_the_scene_that_shows_is_rendered() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master, mut a, mut b, mut fa, mut fb) = two_scenes(&store, &hub);
        run(&mut [&mut out, &mut master, &mut a, &mut b, &mut fa, &mut fb], &hub, &store, 12);
        assert!((pixel(&store, 1, 0).r - 1.0).abs() < 0.01, "scene A shows");
        {
            let hub = hub.lock();
            assert!(hub.layers.contains_key(&4), "A's fill draws");
            assert!(!hub.layers.contains_key(&5), "B's fill does not");
            assert!(hub.is_unwanted(3) && hub.is_unwanted(5));
        }

        // A cut to B: A keeps showing until B has drawn, never a black frame.
        master.set_input_connections(&[false, true, false]);
        master.write_input(1, 1.0);
        for _ in 0..12 {
            let mut frames = Vec::new();
            run(&mut [&mut out, &mut master, &mut a, &mut b, &mut fa, &mut fb], &hub, &store, 1);
            frames.push(pixel(&store, 1, 0).r);
            assert!(frames[0] > 0.4, "never dark while switching: {frames:?}");
        }
        assert!((pixel(&store, 1, 0).r - 0.5).abs() < 0.02, "B shows, at half");
        let hub = hub.lock();
        assert!(hub.layers.contains_key(&5) && !hub.layers.contains_key(&4), "and now only B draws");
    }

    #[test]
    fn a_muted_child_is_not_rendered_and_comes_back_when_unmuted() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master, mut colour, mut base, _direct) = tree(&store, &hub);
        master.load_data(&muted_colour());
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 10);
        assert!(!hub.lock().layers.contains_key(&3), "the effect under a muted stack does not draw");
        // The stack is the one that is muted and can say so; its effect is only not shown.
        assert!(hub.lock().is_muted(2) && !hub.lock().is_muted(3));

        master.load_data(&stack_config("Master", &[2]));
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 10);
        assert!(pixel(&store, 1, 0).r > 0.99);
        assert!(!hub.lock().is_muted(2));
    }

    #[test]
    fn an_output_or_its_source_with_no_amount_renders_nothing() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut master, mut colour, mut base, _direct) = tree(&store, &hub);
        out.write_input(0, 0.0);
        out.set_input_connections(&[true]);
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 10);
        assert!(!hub.lock().layers.contains_key(&3));
        assert!(pixel(&store, 1, 0).r < 0.01);

        out.write_input(0, 1.0);
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 10);
        assert!(pixel(&store, 1, 0).r > 0.99);
        master.write_input(0, 0.0);
        master.set_input_connections(&[true, false, false]);
        run(&mut [&mut out, &mut master, &mut colour, &mut base], &hub, &store, 10);
        assert!(!hub.lock().layers.contains_key(&3));
        assert!(pixel(&store, 1, 0).r < 0.01);
    }

    #[test]
    fn a_trigger_is_still_counted_while_an_effect_is_not_shown() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[11]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut config = stack_config("shelf", &[2]);
        config["layers"][0]["muted"] = true.into();
        stack.load_data(&config);
        let mut ripple = EffectNode::new(NodeId(2), Ripple::default(), hub.clone());
        ripple.load_data(&serde_json::json!({ "stack": "shelf" }));
        run(&mut [&mut out, &mut stack, &mut ripple], &hub, &store, 3);
        assert!(!hub.lock().layers.contains_key(&2), "not drawing");
        ripple.write_input(0, 1.0);
        ripple.write_input(0, 0.0);
        ripple.process();
        assert_eq!(ripple.read_input(0), 0.0, "the pulse was taken");
    }

    #[test]
    fn a_removed_output_blacks_out_its_strips() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "shelf" }));
        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        assert!(pixel(&store, 1, 0).r > 0.9);

        drop(out);
        hub.flatten(&store);
        assert!(pixel(&store, 1, 0).r < 0.01);
    }

    #[test]
    fn an_output_that_is_switched_off_stops_writing() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[3]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "shelf" }));
        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        assert!(pixel(&store, 1, 0).r > 0.9);

        // Switched off, the output is no longer processed; the rest goes on.
        run(&mut [&mut stack, &mut fill], &hub, &store, 5);
        assert!(pixel(&store, 1, 0).r > 0.9, "a late frame is not switched off");
        std::thread::sleep(Duration::from_millis(500));
        run(&mut [&mut stack, &mut fill], &hub, &store, 1);
        assert!(pixel(&store, 1, 0).r < 0.01);
        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 2);
        assert!(pixel(&store, 1, 0).r > 0.9, "and writes again when switched on");
    }

    /// Two stacks named "first", sent to "mid", which shows one and mutes the
    /// other; both list the one Fill. The muted one must not take the Fill
    /// away from the other, whichever of the two is processed last.
    #[test]
    fn a_muted_stack_of_the_same_name_does_not_silence_a_shared_effect() {
        for muted_last in [true, false] {
            let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
            let mut out = output(&store, &hub, &[1], &[(1, 0.0, 1.0)]);
            let mut mid = EffectStackProcessNode::new(NodeId(1), hub.clone());
            mid.load_data(&serde_json::json!({
                "name": "mid", "parent": "out",
                "layers": [{"node_id": 2}, {"node_id": 3, "muted": true}],
            }));
            let first = |id| {
                let mut s = EffectStackProcessNode::new(NodeId(id), hub.clone());
                s.load_data(&serde_json::json!({ "name": "first", "parent": "mid", "layers": [{"node_id": 4}] }));
                s
            };
            let (mut shown, mut muted) = (first(2), first(3));
            let mut fill = EffectNode::new(NodeId(4), Fill::default(), hub.clone());
            fill.load_data(&serde_json::json!({ "stack": "first" }));

            for frame in 0..16 {
                let (a, b): (&mut dyn ProcessNode, &mut dyn ProcessNode) =
                    if muted_last { (&mut shown, &mut muted) } else { (&mut muted, &mut shown) };
                run(&mut [&mut out, &mut mid, a, b, &mut fill], &hub, &store, 1);
                if frame >= 6 {
                    let covered = hub.lock().stacks.get(&2).is_some_and(|s| super::layer_level(&s.buf) > 0.99);
                    assert!(covered, "muted processed last: {muted_last}, frame {frame}");
                    assert!(pixel(&store, 1, 0).r > 0.99);
                }
            }

            // With the judge that wanted it gone, the muted one's word stands.
            drop(shown);
            run(&mut [&mut out, &mut mid, &mut muted, &mut fill], &hub, &store, 3);
            assert!(hub.lock().is_unwanted(4));
            drop(muted);
            assert!(!hub.lock().is_unwanted(4), "nobody judges it any more");
        }
    }

    /// A stack of the same name that is sent nowhere takes the shared entry
    /// of the layout away once; the other puts it back.
    #[test]
    fn a_namesake_that_goes_away_leaves_the_layout_for_the_effects() {
        let (hub, store) = (EffectHub::new(), store_with_strips(&[4]));
        let (mut out, mut stack) = shelf(&store, &hub, &[2]);
        let mut namesake = EffectStackProcessNode::new(NodeId(3), hub.clone());
        namesake.load_data(&stack_config("shelf", &[2]));
        let mut fill = EffectNode::new(NodeId(2), Fill::default(), hub.clone());
        fill.load_data(&serde_json::json!({ "stack": "shelf" }));
        run(&mut [&mut out, &mut stack, &mut namesake, &mut fill], &hub, &store, 4);
        drop(namesake);
        run(&mut [&mut out, &mut stack, &mut fill], &hub, &store, 4);
        assert!(hub.lock().geometry.contains_key("shelf"));
        assert!(pixel(&store, 1, 0).r > 0.99);
    }
}
