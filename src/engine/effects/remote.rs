//! Remote Layer: the image another LightBeat sends, as one more layer of a
//! stack here.
//!
//! The guest's Output (target Network) streams its final picture over
//! `net::layer`; this effect picks one guest and one of its layers by name
//! and copies the latest frame into its own layer. The stack that lists it
//! blends it like any other effect. It draws only when the frame has exactly
//! the stack's pixel count, since a picture of another setup cannot be
//! mapped onto this one without guessing.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Instant;

use crate::engine::types::*;
use crate::net::layer::frame::dequantize;
use crate::net::layer::hub::{LayerHub, Source};

use super::node::{EffectKind, EffectStatus, RenderCtx};
use super::LayerBuffer;

pub struct RemoteLayer {
    layers: Arc<LayerHub>,
    guest: String,
    layer: String,
    amount: f32,
    /// What the last render found; the node shows it.
    status: RefCell<Option<EffectStatus>>,
}

impl RemoteLayer {
    pub fn new(layers: Arc<LayerHub>) -> Self {
        Self { layers, guest: String::new(), layer: String::new(), amount: 1.0, status: RefCell::new(None) }
    }
}

fn info(text: String) -> Option<EffectStatus> {
    Some(EffectStatus { text, warning: false })
}

fn warning(text: String) -> Option<EffectStatus> {
    Some(EffectStatus { text, warning: true })
}

impl EffectKind for RemoteLayer {
    fn type_name(&self) -> &'static str { "Remote Layer" }

    fn inputs(&self) -> Vec<PortDef> { Vec::new() }

    fn params(&self) -> Vec<ParamDef> {
        vec![ParamDef::Float { name: "amount".into(), value: self.amount, min: 0.0, max: 1.0, step: 0.01, unit: "" }]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        if index == 0 {
            self.amount = value.as_f32().clamp(0.0, 1.0);
        }
    }

    fn render(&self, _ctx: &RenderCtx, buf: &mut LayerBuffer) {
        let wanted: usize = buf.iter().map(Vec::len).sum();
        if self.guest.is_empty() || self.layer.is_empty() {
            *self.status.borrow_mut() = info("choose a guest and a layer".to_string());
            return;
        }
        let amount = self.amount;
        let status = self.layers.read(&self.guest, &self.layer, Instant::now(), |source, pixels| match source {
            Source::NoGuest => info(format!("waiting for {} to connect", self.guest)),
            Source::NoLayer => info(format!("waiting for {} to send {}", self.guest, self.layer)),
            Source::Silent => info(format!("waiting for {} / {}", self.guest, self.layer)),
            Source::Live(count) if count != wanted => warning(format!(
                "{} sends {count} pixels, this stack has {wanted}: both need the same setup and groups",
                self.guest
            )),
            Source::Live(_) if pixels.len() != wanted => info(format!("waiting for {} / {}", self.guest, self.layer)),
            Source::Live(_) => {
                for (px, sample) in buf.iter_mut().flatten().zip(pixels) {
                    *px = dequantize(sample);
                    px.alpha *= amount;
                }
                info(format!("{} / {}", self.guest, self.layer))
            }
        });
        *self.status.borrow_mut() = status;
    }

    fn config(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        let mut map = serde_json::Map::new();
        map.insert("guest".into(), self.guest.clone().into());
        map.insert("layer".into(), self.layer.clone().into());
        Some(map)
    }

    fn load_config(&mut self, data: &serde_json::Value) {
        if let Some(guest) = data.get("guest").and_then(|v| v.as_str()) {
            self.guest = guest.to_string();
        }
        if let Some(layer) = data.get("layer").and_then(|v| v.as_str()) {
            self.layer = layer.to_string();
        }
    }

    fn status(&self) -> Option<EffectStatus> {
        self.status.borrow().clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use parking_lot::Mutex;

    use super::*;
    use crate::dmx_io::{ObjectStore, SharedObjectStore};
    use crate::engine::effects::node::{EffectDisplay, EffectNode};
    use crate::engine::effects::stack::EffectStackProcessNode;
    use crate::engine::effects::{EffectHub, Geometry, TargetSpec};
    use crate::net::layer::frame::{Frame, Sample};
    use crate::objects::channel::{Channel, PixelFormat};
    use crate::objects::fixture::{DmxAddress, Fixture};
    use crate::objects::object::Object;

    fn store(count: usize) -> SharedObjectStore {
        let mut f = Fixture::new(1, "strip");
        f.add_channel(Channel::led_strip("px", count, PixelFormat::rgb()));
        Arc::new(Mutex::new(ObjectStore { objects: vec![Object::new(1, "o", &f, DmxAddress::default())] }))
    }

    struct Rig {
        hub: EffectHub,
        stack: EffectStackProcessNode,
        node: EffectNode<RemoteLayer>,
        guard: Option<crate::net::layer::hub::GuestGuard>,
    }

    /// A stack "shelf" over a strip, with a Remote Layer fed by the guest "Anna".
    fn rig(pixels: usize, layer_opacity: f32) -> Rig {
        let (hub, layers) = (EffectHub::new(), Arc::new(LayerHub::default()));
        // The layout an output over the strip would publish.
        let strip = TargetSpec::Strip { object_id: 1, logical_start: 0.0, logical_end: 1.0, y: None };
        let geometry = Geometry::resolve(&[strip], &store(pixels).lock());
        hub.lock().geometry.insert("out".into(), Arc::new(geometry));
        let mut stack = EffectStackProcessNode::new(NodeId(1), hub.clone());
        stack.load_data(&serde_json::json!({
            "name": "shelf",
            "parent": "out",
            "layers": [{ "node_id": 2, "opacity": layer_opacity }],
        }));
        let mut node = EffectNode::new(NodeId(2), RemoteLayer::new(layers.clone()), hub.clone());
        node.load_data(&serde_json::json!({ "stack": "shelf", "guest": "Anna", "layer": "Main" }));
        let guard = Some(layers.join("a1", "Anna").unwrap());
        Rig { hub, stack, node, guard }
    }

    impl Rig {
        fn offer(&self, frame: Frame, at: Instant) {
            self.guard.as_ref().unwrap().offer(frame, at);
        }
    }

    fn red(n: usize) -> Frame {
        Frame::Pixels { name: "Main".into(), pixels: vec![[65535, 0, 0, 65535]; n] }
    }

    fn run(rig: &mut Rig, frames: usize) {
        for _ in 0..frames {
            std::thread::sleep(Duration::from_millis(20));
            rig.node.process();
            rig.stack.process();
        }
    }

    fn published(rig: &Rig) -> Vec<Sample> {
        let hub = rig.hub.lock();
        hub.stacks.get(&1).map(|s| s.buf.iter().flatten().map(crate::net::layer::frame::quantize).collect()).unwrap_or_default()
    }

    fn kind_status(node: &EffectNode<RemoteLayer>) -> Option<EffectStatus> {
        let shared = new_shared_state(0, 0);
        node.update_display(&mut shared.lock());
        let shared = shared.lock();
        shared.display.as_ref().and_then(|d| d.downcast_ref::<EffectDisplay>()).and_then(|d| d.status.clone())
    }

    fn status(rig: &Rig) -> String {
        kind_status(&rig.node).map(|s| s.text).unwrap_or_default()
    }

    #[test]
    fn a_received_frame_shows_in_the_stack_image() {
        let mut rig = rig(4, 1.0);
        rig.offer(red(4), Instant::now());
        run(&mut rig, 4);
        let image = published(&rig);
        assert_eq!(image.len(), 4);
        assert!(image.iter().all(|p| p[0] == 65535 && p[3] == 65535), "{image:?}");
        assert_eq!(status(&rig), "Anna / Main");
    }

    #[test]
    fn the_stack_blends_it_with_the_opacity_of_its_list_entry() {
        let mut rig = rig(2, 0.5);
        rig.offer(red(2), Instant::now());
        run(&mut rig, 4);
        let image = published(&rig);
        // Half of the layer's coverage over nothing: the colour stays, the alpha halves.
        assert_eq!(image[0][0], 65535);
        assert!((i32::from(image[0][3]) - 32768).abs() < 4, "{image:?}");
    }

    #[test]
    fn the_amount_scales_the_coverage() {
        let mut rig = rig(2, 1.0);
        rig.node.set_param(0, ParamValue::Float(0.25));
        rig.offer(red(2), Instant::now());
        run(&mut rig, 4);
        assert!((i32::from(published(&rig)[0][3]) - 16384).abs() < 4);
    }

    #[test]
    fn a_frame_of_another_size_draws_nothing_and_says_why() {
        let mut rig = rig(4, 1.0);
        rig.offer(red(6), Instant::now());
        run(&mut rig, 4);
        assert!(published(&rig).iter().all(|p| p[3] == 0));
        let s = kind_status(&rig.node).unwrap();
        assert!(s.warning);
        assert_eq!(s.text, "Anna sends 6 pixels, this stack has 4: both need the same setup and groups");
    }

    #[test]
    fn silence_for_more_than_a_second_makes_the_layer_transparent() {
        let mut rig = rig(3, 1.0);
        // The last frame came long ago.
        rig.offer(red(3), Instant::now() - Duration::from_millis(1500));
        run(&mut rig, 4);
        assert!(published(&rig).iter().all(|p| p[3] == 0));
        assert!(status(&rig).starts_with("waiting"), "{}", status(&rig));
        rig.offer(red(3), Instant::now());
        run(&mut rig, 4);
        assert!(published(&rig).iter().all(|p| p[3] == 65535));
    }

    #[test]
    fn a_missing_guest_or_layer_waits() {
        let mut rig = rig(3, 1.0);
        run(&mut rig, 3);
        assert_eq!(status(&rig), "waiting for Anna to send Main");
        rig.guard = None;
        run(&mut rig, 3);
        assert_eq!(status(&rig), "waiting for Anna to connect");
    }

    #[test]
    fn the_source_is_saved_with_the_node() {
        let rig = rig(3, 1.0);
        let data = rig.node.save_data().unwrap();
        assert_eq!(data, serde_json::json!({ "stack": "shelf", "name": "", "guest": "Anna", "layer": "Main" }));
    }
}
