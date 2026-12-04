//! Every mapping of the project, for the Mappings window and for the app's
//! keys: the levels are walked the way Find and the Outline walk them, so that
//! levels nobody has open are included, and the result is cached against a
//! fingerprint so a quiet frame only pays for computing that.

use super::*;
use crate::widgets::mappings_window::MappingRow;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

#[derive(Default)]
pub struct MappingIndex {
    pub rows: Vec<MappingRow>,
    /// The keys some mapping has as its source, with Shift or without: the
    /// keys the app's own shortcuts must leave alone.
    pub keys: HashSet<(String, bool)>,
    /// The nodes that have a mapping, by the address of their shared state, so
    /// that drawing a node without one costs a lookup and not a lock.
    pub mapped: std::sync::Arc<HashSet<usize>>,
}

impl NodeGraph {
    /// What the index shows depends on the mappings (a revision counted by the
    /// engine half whenever any list is edited) and on which nodes exist, what
    /// they are called and where they are.
    fn mapping_signature(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        crate::engine::mappings::revision().hash(&mut h);
        self.levels.len().hash(&mut h);
        for level in &self.levels {
            level.subgraph_id.map(|id| id.0).hash(&mut h);
            level.parent_level_idx.hash(&mut h);
            for node in &level.nodes {
                node.node_id().0.hash(&mut h);
                node.title().hash(&mut h);
            }
        }
        h.finish()
    }

    /// All mappings of the project, rebuilt only when the fingerprint moved.
    pub fn mapping_index(&mut self) -> &MappingIndex {
        let signature = self.mapping_signature();
        if self.mapping_cache.as_ref().is_none_or(|(s, _)| *s != signature) {
            let index = self.build_mapping_index();
            self.mapping_cache = Some((signature, index));
        }
        &self.mapping_cache.as_ref().expect("filled above").1
    }

    fn build_mapping_index(&self) -> MappingIndex {
        let mut index = MappingIndex::default();
        let mut mapped = HashSet::new();
        for (li, level) in self.levels.iter().enumerate() {
            let Some(titles) = self.level_titles(li) else { continue };
            let place = std::iter::once("Root".to_string()).chain(titles).collect::<Vec<_>>().join(" / ");
            for node in &level.nodes {
                let id = node.node_id();
                if id == BRIDGE_IN_NODE_ID || id == BRIDGE_OUT_NODE_ID {
                    continue;
                }
                let list = node.shared_state().lock().mappings.clone();
                if !list.is_empty() {
                    mapped.insert(std::sync::Arc::as_ptr(node.shared_state()) as usize);
                }
                for mapping in list {
                    if let crate::engine::mappings::Source::Key { key, shift } = &mapping.source {
                        index.keys.insert((key.clone(), *shift));
                    }
                    index.rows.push(MappingRow {
                        node_id: id,
                        shared: node.shared_state().clone(),
                        node_title: node.display_title().to_string(),
                        node_type: node.type_name().to_string(),
                        place: place.clone(),
                        mapping,
                    });
                }
            }
        }
        index.mapped = std::sync::Arc::new(mapped);
        index
    }

    /// The shared state and the name of a node on any level, for a menu that
    /// is about a node it only knows by id (the Desk's).
    pub(super) fn node_state_by_id(&self, id: NodeId) -> Option<(crate::engine::types::SharedState, String)> {
        self.levels
            .iter()
            .flat_map(|l| l.nodes.iter())
            .find(|n| n.node_id() == id)
            .map(|n| (n.shared_state().clone(), n.display_title().to_string()))
    }

    /// Whether `shared` belongs to a node that is still in the project.
    pub fn has_node_state(&self, shared: &crate::engine::types::SharedState) -> bool {
        self.levels.iter().any(|l| l.nodes.iter().any(|n| std::sync::Arc::ptr_eq(n.shared_state(), shared)))
    }

    /// Select the node `shared` belongs to if it is on the open level, so
    /// that its inspector shows what was just done to it.
    pub fn select_node_state(&mut self, shared: &crate::engine::types::SharedState) -> bool {
        let Some(i) = self.active().nodes.iter().position(|n| std::sync::Arc::ptr_eq(n.shared_state(), shared)) else {
            return false;
        };
        self.selected_nodes = vec![i];
        self.selected_frames.clear();
        self.selected_connections.clear();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::{Source, Target};
    use crate::engine::types::new_shared_state;
    use crate::widgets::nodes::ui::fader::FaderWidget;

    fn graph_with_fader() -> (NodeGraph, NodeId) {
        let mut g = NodeGraph::new();
        g.register_node("Input", "Fader", |id| Box::new(FaderWidget::new(id, new_shared_state(1, 1))));
        let id = g.alloc_id();
        let node = g.create_from_registry("Fader", id).unwrap();
        g.add_node(node, Pos2::ZERO);
        (g, id)
    }

    fn state_of(g: &NodeGraph, id: NodeId) -> crate::engine::types::SharedState {
        let level = g.active();
        level.nodes[level.states.iter().position(|s| s.id == id).unwrap()].shared_state().clone()
    }

    #[test]
    fn the_index_follows_the_mappings_and_the_keys_among_them() {
        let (mut g, id) = graph_with_fader();
        assert!(g.mapping_index().rows.is_empty());
        let shared = state_of(&g, id);
        {
            let mut s = shared.lock();
            s.hand_controls = vec![crate::engine::mappings::HandControl::level("value")];
            s.add_mapping(Source::Key { key: "Q".into(), shift: false }, Target::Hand { name: "value".into() }).unwrap();
            s.add_mapping(Source::Controller { controller_id: 1, input_id: 2 }, Target::Hand { name: "value".into() }).unwrap();
        }
        let index = g.mapping_index();
        assert_eq!(index.rows.len(), 2);
        assert_eq!(index.rows[0].place, "Root");
        assert!(index.keys.contains(&("Q".to_string(), false)));
        assert_eq!(index.keys.len(), 1, "a controller input is not a key");
        shared.lock().remove_mapping(1);
        assert!(g.mapping_index().keys.is_empty(), "removing the mapping frees its key at once");
    }

    /// Frames of the canvas with a pointer, to press where an LED is.
    fn canvas_frame(g: &mut NodeGraph, ctx: &egui::Context, time: f64, events: Vec<egui::Event>) {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0));
        let input = egui::RawInput { time: Some(time), screen_rect: Some(screen), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| g.show(ui, false));
        });
    }

    fn click(g: &mut NodeGraph, ctx: &egui::Context, at: Pos2, time: &mut f64) {
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
            *time += 0.05;
            canvas_frame(g, ctx, *time, events);
        }
    }

    #[test]
    fn a_click_on_the_led_of_a_node_opens_its_popover_and_leaves_the_node_alone() {
        use crate::widgets::mapping_led;
        let (mut g, id) = graph_with_fader();
        {
            let shared = state_of(&g, id);
            let mut s = shared.lock();
            s.hand_controls = vec![crate::engine::mappings::HandControl::level("value")];
            s.add_mapping(Source::Key { key: "Q".into(), shift: false }, Target::Hand { name: "value".into() }).unwrap();
        }
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for _ in 0..3 {
            time += 0.05;
            canvas_frame(&mut g, &ctx, time, vec![]);
        }
        let hit = *mapping_led::hit_areas(&ctx).first().expect("the mapped node shows an LED");
        click(&mut g, &ctx, hit.center(), &mut time);
        assert!(mapping_led::popover_open(&ctx));
        assert!(g.selected_nodes.is_empty(), "the click was the LED's, not the node's");
        // The same press a little aside, on the node, does select it.
        click(&mut g, &ctx, hit.center() + Vec2::new(-12.0, 12.0), &mut time);
        assert_eq!(g.selected_nodes, vec![0]);
    }

    #[test]
    fn a_deleted_node_takes_its_mappings_out_of_the_index() {
        let (mut g, id) = graph_with_fader();
        let shared = state_of(&g, id);
        {
            let mut s = shared.lock();
            s.hand_controls = vec![crate::engine::mappings::HandControl::level("value")];
            s.add_mapping(Source::Key { key: "A".into(), shift: true }, Target::Hand { name: "value".into() }).unwrap();
        }
        assert!(g.mapping_index().keys.contains(&("A".to_string(), true)));
        assert!(g.has_node_state(&shared));
        g.selected_nodes = vec![0];
        g.delete_selected();
        assert!(g.mapping_index().rows.is_empty());
        assert!(!g.has_node_state(&shared));
    }

    #[test]
    fn selecting_a_node_by_its_state_works_on_the_open_level() {
        let (mut g, id) = graph_with_fader();
        let shared = state_of(&g, id);
        assert!(g.select_node_state(&shared));
        assert_eq!(g.selected_nodes, vec![0]);
        assert!(!g.select_node_state(&new_shared_state(0, 0)));
    }
}
