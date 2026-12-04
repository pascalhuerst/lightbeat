//! The live node of the help view: the real widget of the selected node,
//! drawn with its frame, title and port dots anywhere on screen, outside the
//! canvas. It is the same widget with the same shared state as the one on the
//! canvas, so its controls reach the engine like any other.
//!
//! The canvas is not drawn while the help is open (like with the Desk), so a
//! widget never has two places to draw itself on in one frame.

use super::*;
use crate::help::facts::facts_of;
use crate::help::page::NodeFacts;

/// Where the port dots of the node were drawn, by port index. A hidden port
/// has no dot.
pub struct HelpDots {
    pub inputs: Vec<Option<Pos2>>,
    pub outputs: Vec<Option<Pos2>>,
}

impl NodeGraph {
    /// The one selected node of the open level, which is what F1 is for.
    pub fn selected_single_node(&self) -> Option<(NodeId, &'static str)> {
        let [i] = self.selected_nodes[..] else { return None };
        let level = self.active();
        Some((level.states.get(i)?.id, level.nodes.get(i)?.type_name()))
    }

    fn help_index(&self, id: NodeId) -> Option<usize> {
        self.active().states.iter().position(|s| s.id == id)
    }

    /// The node's size at zoom 1, ports and content together. None when the
    /// node is gone (deleted while its help was open).
    pub fn help_node_size(&self, id: NodeId) -> Option<Vec2> {
        let i = self.help_index(id)?;
        let level = self.active();
        Some(node_size(level.nodes[i].as_ref(), level.states[i].size_override))
    }

    /// The ports and settings of the node as they are now, with the widths
    /// of the buses the wires made.
    pub fn help_node_facts(&self, id: NodeId, category: &str) -> Option<NodeFacts> {
        let i = self.help_index(id)?;
        let level = self.active();
        let node = level.nodes[i].as_ref();
        let params = node.shared_state().lock().current_params.clone();
        let mut facts = facts_of(node, category, &params, false);
        let lanes = level.bus.widths.of_node(id);
        if lanes > 1 {
            facts.outputs.iter_mut().for_each(|p| p.lanes = lanes);
        }
        if !level.bus.widths.wire.is_empty() {
            for (k, p) in facts.inputs.iter_mut().enumerate() {
                p.lanes = p.lanes.max(level.bus.widths.of_wire(make_port_id(id, PortDir::Input, k)));
            }
        }
        Some(facts)
    }

    /// What the graph does each frame besides drawing, for the frames the
    /// canvas is not drawn.
    pub fn help_backdrop(&mut self) {
        self.maintain();
        // Nothing here would ever switch the hover scope off.
        self.hover_port = None;
        self.hover_samples.clear();
        crate::engine::probe::set_target(None);
    }

    /// Draws node `id` into `rect` (its whole frame) at `zoom` and returns
    /// where its ports are. `rect` has the size `help_node_size(id) * zoom`.
    pub fn show_help_node(&mut self, ui: &mut Ui, id: NodeId, rect: Rect, zoom: f32) -> Option<HelpDots> {
        let i = self.help_index(id)?;
        let active = self.active_level;
        let painter = ui.painter().with_clip_rect(ui.clip_rect());
        let now = ui.ctx().input(|i| i.time);

        {
            let level = &self.levels[active];
            let node = &level.nodes[i];
            let mut inputs = node.ui_inputs_full();
            let mut outputs = node.ui_outputs();
            let lanes = level.bus.widths.of_node(id);
            if lanes > 1 {
                outputs.iter_mut().for_each(|p| p.def.lanes = lanes);
            }
            if !level.bus.widths.wire.is_empty() {
                for (k, p) in inputs.iter_mut().enumerate() {
                    p.def.lanes = p.def.lanes.max(level.bus.widths.of_wire(make_port_id(id, PortDir::Input, k)));
                }
            }
            let disabled = node.shared_state().lock().disabled;
            draw_node_chrome(
                &painter,
                node.display_title(),
                false,
                node.accent_color(),
                node.accent_icon(),
                &inputs,
                &outputs,
                &node.hidden_ports(PortDir::Input),
                &node.hidden_ports(PortDir::Output),
                &[],
                &[],
                disabled,
                rect,
                &node.layout(),
                false,
                false,
                node.show_port_labels(),
                now,
                lanes,
                zoom,
            );
        }

        let layout = self.levels[active].nodes[i].layout();
        let content = content_rect(rect, &layout, zoom);
        let clip = content.intersect(ui.clip_rect());
        if content.width() > 0.0 && content.height() > 0.0 && clip.width() > 0.0 && clip.height() > 0.0 {
            let style = zoomed_style(ui.style(), zoom);
            let mut content_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("help_node", id.0))
                    .max_rect(content)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            content_ui.set_clip_rect(clip);
            content_ui.set_style(style.clone());
            // A Subgraph with a front panel draws the controls of its inner
            // nodes, whose widgets are taken out of their level meanwhile.
            let inner = panel::panel_owner(self.levels[active].nodes[i].as_mut())
                .and_then(|id| self.levels.iter().position(|l| l.subgraph_id == Some(id)));
            let mut taken = inner.map(|k| std::mem::take(&mut self.levels[k].nodes));
            self.levels[active].nodes[i].show_content(&mut content_ui, zoom);
            if let (Some(k), Some(inner_nodes)) = (inner, taken.as_mut()) {
                let region = panel::panel_region(content, zoom);
                if let Some(w) = self.levels[active].nodes[i].as_any_mut().downcast_mut::<SubgraphWidget>() {
                    w.set_panel_screen(Some(region.intersect(clip)));
                }
                let mut paint = panel::PanelPaint { ui: &mut *ui, clip, style: &style, zoom, tags: false };
                panel::draw_panel(&mut self.levels, k, inner_nodes, region, &mut paint, 0);
            }
            if let (Some(k), Some(nodes)) = (inner, taken) {
                self.levels[k].nodes = nodes;
            }
        }

        let node = &self.levels[active].nodes[i];
        if node.shared_state().lock().disabled {
            let body = Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + layout.title_h * zoom), rect.max);
            painter.rect_filled(body, NODE_CORNER_RADIUS, theme::DISABLED_WASH);
        }
        let dots = |dir: PortDir, count: usize| -> Vec<Option<Pos2>> {
            (0..count).map(|k| (!node.is_port_hidden(dir, k)).then(|| node.port_pos(rect, dir, k, zoom))).collect()
        };
        Some(HelpDots {
            inputs: dots(PortDir::Input, node.ui_inputs_full().len()),
            outputs: dots(PortDir::Output, node.ui_outputs().len()),
        })
    }
}
