//! Where effect layers, stack images and outputs meet.
//!
//! Effects publish layers, stacks publish their blended image, and a stack can
//! be sent to another stack. An output publishes which of them it delivers and
//! how; only outputs are written to the objects.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use parking_lot::{Mutex, MutexGuard};

use crate::color::{BlendMode, Rgb};
use crate::dmx_io::SharedObjectStore;
use crate::objects::channel::ChannelKind;

use super::output::OutputMode;
use super::{Geometry, LayerBuffer, Pixel};

/// A layer an effect node published.
pub struct LayerEntry {
    /// Name of the stack or output it is sent to.
    pub stack: String,
    pub buf: LayerBuffer,
    /// Brightest pixel, for the activity meter.
    pub level: f32,
}

/// A stack's blended image.
pub struct StackEntry {
    pub name: String,
    /// The stack or output it is sent to; empty when it is sent nowhere.
    pub parent: String,
    pub amount: f32,
    pub buf: LayerBuffer,
}

/// How one output delivers what is sent to it.
pub struct OutputEntry {
    pub name: String,
    /// The node whose picture it shows.
    pub source: Option<u64>,
    pub amount: f32,
    /// The level a fixture with a separate white gives its whites.
    pub white: f32,
    /// Streamed to another LightBeat and not written to the objects.
    pub network: bool,
    pub mode: OutputMode,
    pub priority: i32,
    pub geometry: Arc<Geometry>,
    /// When the node last ran. A node that is switched off is not processed
    /// and so cannot take its entry back; it stops delivering by going stale.
    pub refreshed: Instant,
}

/// An output refreshes its entry about 60 times a second; this long without
/// means the node is switched off, not that a frame was late.
const OUTPUT_STALE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct HubState {
    /// Geometry per output and stack name, for what is sent to it.
    pub geometry: HashMap<String, Arc<Geometry>>,
    /// Layers by effect node id.
    pub layers: HashMap<u64, LayerEntry>,
    /// Stack images by stack node id.
    pub stacks: HashMap<u64, StackEntry>,
    /// Outputs by output node id.
    pub outputs: HashMap<u64, OutputEntry>,
    /// Per child (effect or stack), what each node that lists it says: whether
    /// it shows it. There is more than one judge when two stacks have one name.
    judges: HashMap<u64, HashMap<u64, bool>>,
    /// The children that are judged and that no judge shows, kept from
    /// `judges` so that asking is cheap.
    unwanted: HashSet<u64>,
    /// Per child, the nodes that list it with Mute on: the one reason for
    /// not being shown that the user set by hand, so the child can say so.
    mutes: HashMap<u64, HashSet<u64>>,
    /// Objects written by the last flatten, to black out the ones dropped since.
    lit: HashSet<u32>,
}

impl HubState {
    /// Whether nothing shows the image of a node right now: muted, at zero
    /// opacity or in a scene that is not on. It skips rendering then. A node
    /// nobody has judged yet is wanted.
    pub fn is_unwanted(&self, child: u64) -> bool {
        self.unwanted.contains(&child)
    }

    /// Node `judge` says whether it shows `child`. One that does is enough.
    pub fn judge(&mut self, judge: u64, child: u64, wants: bool) {
        if self.judges.entry(child).or_default().insert(judge, wants) != Some(wants) {
            self.settle(child);
        }
    }

    /// Node `judge` says whether its Mute for `child` is on.
    pub fn set_muted(&mut self, judge: u64, child: u64, muted: bool) {
        if muted {
            self.mutes.entry(child).or_default().insert(judge);
        } else if let Some(by) = self.mutes.get_mut(&child) {
            by.remove(&judge);
            if by.is_empty() {
                self.mutes.remove(&child);
            }
        }
    }

    /// Whether a node that lists `child` has muted it.
    pub fn is_muted(&self, child: u64) -> bool {
        self.mutes.contains_key(&child)
    }

    /// `judge` has nothing to say about `child` any more.
    pub fn withdraw_verdict(&mut self, judge: u64, child: u64) {
        self.set_muted(judge, child, false);
        if self.judges.get_mut(&child).is_some_and(|j| j.remove(&judge).is_some()) {
            self.settle(child);
        }
    }

    fn settle(&mut self, child: u64) {
        match self.judges.get(&child) {
            Some(j) if !j.is_empty() => {
                if j.values().any(|wants| *wants) {
                    self.unwanted.remove(&child);
                } else {
                    self.unwanted.insert(child);
                }
            }
            _ => {
                self.judges.remove(&child);
                self.unwanted.remove(&child);
            }
        }
    }

    /// What a node sent to `name` has published: its image, the level it
    /// reports (an effect does) and its own amount (a stack has one).
    pub fn sent_to(&self, name: &str, node_id: u64) -> Option<(&LayerBuffer, Option<f32>, f32)> {
        if let Some(e) = self.layers.get(&node_id) {
            return (e.stack == name).then_some((&e.buf, Some(e.level), 1.0));
        }
        let e = self.stacks.get(&node_id)?;
        (e.parent == name).then_some((&e.buf, None, e.amount))
    }

    /// The picture an output delivers and what its coverage is scaled by.
    /// None while its source has no image of the output's shape.
    pub fn delivery(&self, output: &OutputEntry) -> Option<(&LayerBuffer, f32)> {
        if output.refreshed.elapsed() >= OUTPUT_STALE {
            return None;
        }
        let (buf, _, amount) = self.sent_to(&output.name, output.source?)?;
        output.geometry.fits(buf).then_some((buf, amount * output.amount))
    }
}

#[derive(Clone, Default)]
pub struct EffectHub(Arc<Mutex<HubState>>);

impl EffectHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lock(&self) -> MutexGuard<'_, HubState> {
        self.0.lock()
    }

    /// Blend the outputs into the objects' pixels, lowest priority first and
    /// by node id among equals. An output's mode says how it lies on what is
    /// there; where its picture is transparent the lower ones show.
    pub fn flatten(&self, store: &SharedObjectStore) {
        let hub = self.lock();

        let mut order: Vec<(&u64, &OutputEntry)> = hub.outputs.iter().filter(|(_, o)| !o.network).collect();
        order.sort_by_key(|(id, o)| (o.priority, **id));

        // Accumulate per object, so two outputs on one fixture blend.
        let mut canvas: HashMap<u32, Vec<Rgb>> = HashMap::new();
        // The white level is that of the highest output that writes the object.
        let mut whites: HashMap<u32, f32> = HashMap::new();
        for (_, output) in order {
            let Some((buf, scale)) = hub.delivery(output) else { continue };
            for (target, pixels) in output.geometry.targets.iter().zip(buf) {
                whites.insert(target.spec.object_id(), output.white);
                let acc = canvas
                    .entry(target.spec.object_id())
                    .or_insert_with(|| vec![Rgb::BLACK; target.count]);
                if acc.len() < pixels.len() {
                    acc.resize(pixels.len(), Rgb::BLACK);
                }
                for (a, p) in acc.iter_mut().zip(pixels) {
                    let weight = (p.alpha * scale).clamp(0.0, 1.0);
                    if weight > 0.0 {
                        *a = output.mode.blend().blend(*a, p.color, weight);
                    }
                }
            }
        }

        let mut store = store.lock();
        let mut lit_now = HashSet::new();
        for (object_id, pixels) in &canvas {
            lit_now.insert(*object_id);
            let white = whites.get(object_id).copied().unwrap_or(0.0);
            write_object(&mut store.objects, *object_id, pixels, white);
        }
        for object_id in hub.lit.iter().filter(|id| !lit_now.contains(id)) {
            write_object(&mut store.objects, *object_id, &[Rgb::BLACK], 0.0);
        }
        drop(store);
        drop(hub);
        self.lock().lit = lit_now;
    }
}

/// Puts an image on an object, by what the object has: its strip, else its
/// colour, else its dimmer (the order `Geometry::target_specs` goes by). Not
/// by a flag from the caller: an object that is no longer lit was blacked out
/// as a strip whatever it was, which left a lamp at its last colour.
fn write_object(objects: &mut [crate::objects::object::Object], id: u32, pixels: &[Rgb], white: f32) {
    let Some(obj) = objects.iter_mut().find(|o| o.id == id) else { return };
    if let Some(ch) = obj.channels.iter_mut().find(|c| matches!(c.kind, ChannelKind::LedStrip { .. })) {
        ch.white_level = white;
        // A blacked-out strip gets a single black pixel; spread it.
        for i in 0..ch.pixel_count() {
            let c = pixels.get(i).or(pixels.first()).copied().unwrap_or(Rgb::BLACK);
            ch.set_pixel(i, c.clamped());
        }
    } else if let Some(ch) = obj.channels.iter_mut().find(|c| matches!(c.kind, ChannelKind::Color { .. })) {
        ch.white_level = white;
        ch.set_color(pixels.first().copied().unwrap_or(Rgb::BLACK).clamped());
    } else if let Some(ch) = obj.channels.iter_mut().find(|c| matches!(c.kind, ChannelKind::Dimmer)) {
        // A lamp with no colour of its own is as bright as the brightest part
        // of the colour asked for, so a saturated blue is not a dim lamp.
        let c = pixels.first().copied().unwrap_or(Rgb::BLACK).clamped();
        ch.values[0] = c.r.max(c.g).max(c.b);
    }
}

/// Blend `src` over `dst`: `opacity` scales the layer's own coverage.
///
/// Colours are not premultiplied, so the layer's share of the result is its
/// coverage out of the combined coverage: over an empty pixel it is the whole
/// colour (a half-opaque layer on its own keeps its colour and only its
/// alpha is half), over an opaque one it is just the coverage.
pub fn blend_layer(dst: &mut LayerBuffer, src: &LayerBuffer, blend: BlendMode, opacity: f32) {
    for (d_strip, s_strip) in dst.iter_mut().zip(src) {
        for (d, s) in d_strip.iter_mut().zip(s_strip) {
            let w = (s.alpha * opacity).clamp(0.0, 1.0);
            if w > 0.0 {
                let alpha = w + d.alpha * (1.0 - w);
                d.color = blend.blend(d.color, s.color, w / alpha);
                d.alpha = alpha;
            }
        }
    }
}

/// Reset a buffer to fully transparent.
pub fn clear(buf: &mut LayerBuffer) {
    for strip in buf.iter_mut() {
        strip.fill(Pixel::CLEAR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(color: Rgb, alpha: f32) -> LayerBuffer {
        vec![vec![Pixel { color, alpha }]]
    }

    #[test]
    fn an_object_takes_the_image_by_what_it_has() {
        use crate::objects::channel::{Channel, ColorMode, PixelFormat};
        use crate::objects::fixture::{DmxAddress, Fixture};
        use crate::objects::object::Object;
        let object = |id, channel: Channel| {
            let mut f = Fixture::new(id, "F");
            f.add_channel(channel);
            Object::new(id, "O", &f, DmxAddress::default())
        };
        let mut objects = vec![
            object(1, Channel::dimmer("Dimmer")),
            object(2, Channel::color("Color", ColorMode::Leds(PixelFormat::rgb()))),
        ];
        let blue = Rgb::new(0.1, 0.2, 0.8);
        write_object(&mut objects, 1, &[blue], 0.0);
        write_object(&mut objects, 2, &[blue], 0.0);
        assert_eq!(objects[0].channels[0].values, [0.8], "a dimmer is as bright as the strongest part");
        assert_eq!(objects[1].channels[0].color_rgb(), blue);
        // What is no longer lit goes dark, a lamp as well as a strip.
        write_object(&mut objects, 1, &[Rgb::BLACK], 0.0);
        write_object(&mut objects, 2, &[Rgb::BLACK], 0.0);
        assert_eq!(objects[0].channels[0].values, [0.0]);
        assert_eq!(objects[1].channels[0].color_rgb(), Rgb::BLACK);
    }

    #[test]
    fn a_half_opaque_layer_alone_keeps_its_colour() {
        let mut dst = one(Rgb::BLACK, 0.0);
        blend_layer(&mut dst, &one(Rgb::WHITE, 1.0), BlendMode::Override, 0.5);
        assert_eq!(dst[0][0].color, Rgb::WHITE, "the colour is not dimmed twice");
        assert_eq!(dst[0][0].alpha, 0.5);
    }

    #[test]
    fn over_an_opaque_layer_the_coverage_is_the_share_and_alpha_stays_full() {
        let mut dst = one(Rgb::new(1.0, 0.0, 0.0), 1.0);
        blend_layer(&mut dst, &one(Rgb::new(0.0, 1.0, 0.0), 1.0), BlendMode::Override, 0.25);
        let p = dst[0][0];
        assert!((p.color.r - 0.75).abs() < 1e-6 && (p.color.g - 0.25).abs() < 1e-6);
        assert_eq!(p.alpha, 1.0);
    }

    #[test]
    fn two_translucent_layers_combine_their_coverage() {
        let mut dst = one(Rgb::BLACK, 0.0);
        blend_layer(&mut dst, &one(Rgb::new(1.0, 0.0, 0.0), 1.0), BlendMode::Override, 0.5);
        blend_layer(&mut dst, &one(Rgb::new(0.0, 0.0, 1.0), 1.0), BlendMode::Override, 0.5);
        let p = dst[0][0];
        assert!((p.alpha - 0.75).abs() < 1e-6);
        // The newer layer is a third of what is there: 0.5 of 0.75 coverage.
        assert!((p.color.b - 2.0 / 3.0).abs() < 1e-5 && (p.color.r - 1.0 / 3.0).abs() < 1e-5, "{p:?}");
    }
}
