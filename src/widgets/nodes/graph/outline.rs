//! The Outline tab of the left panel: every level of the project as a tree
//! (Root, then each Subgraph by its title), with its frames and its named
//! nodes. A click goes there. It reads the levels the way Find does
//! (`level_titles`, no bridges, the same titles), so both agree on what exists.

use super::find::{FindTarget, search_score};
use super::*;
use std::hash::{Hash, Hasher};

/// Only a guard against a loop in the parent links; real nesting stops far before.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub target: FindTarget,
    pub title: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutlineLevel {
    /// Index into the graph's levels.
    pub level: usize,
    pub title: String,
    pub frames: Vec<OutlineItem>,
    /// Nodes the user gave a name; the Subgraphs are the levels below.
    pub nodes: Vec<OutlineItem>,
    /// Nodes that have no name of their own and so are not listed.
    pub unnamed: usize,
    pub children: Vec<OutlineLevel>,
}

impl OutlineLevel {
    /// Whether `level` is this one or lies below it.
    pub fn contains_level(&self, level: usize) -> bool {
        self.level == level || self.children.iter().any(|c| c.contains_level(level))
    }

    /// What is left when only what matches `query` stays: matching frames and
    /// nodes, and every level that either matches by its title or still has
    /// something below it. `None` when nothing is left.
    pub fn filtered(&self, query: &str) -> Option<OutlineLevel> {
        let keep = |items: &[OutlineItem]| -> Vec<OutlineItem> {
            items.iter().filter(|i| search_score(query, &i.title, "", &i.kind).is_some()).cloned().collect()
        };
        let frames = keep(&self.frames);
        let nodes = keep(&self.nodes);
        let children: Vec<OutlineLevel> = self.children.iter().filter_map(|c| c.filtered(query)).collect();
        let own = search_score(query, &self.title, "", "").is_some();
        (own || !frames.is_empty() || !nodes.is_empty() || !children.is_empty()).then(|| OutlineLevel {
            level: self.level,
            title: self.title.clone(),
            frames,
            nodes,
            unnamed: self.unnamed,
            children,
        })
    }
}

impl NodeGraph {
    /// A cheap fingerprint of everything the outline shows, to know when the
    /// cached tree is stale without building it.
    fn outline_signature(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.levels.len().hash(&mut h);
        for level in &self.levels {
            level.subgraph_id.map(|id| id.0).hash(&mut h);
            level.parent_level_idx.hash(&mut h);
            level.label.hash(&mut h);
            for node in &level.nodes {
                node.node_id().0.hash(&mut h);
                node.title().hash(&mut h);
            }
            for frame in &level.frames {
                frame.id.hash(&mut h);
                frame.title.hash(&mut h);
            }
        }
        h.finish()
    }

    /// The tree of the whole project.
    pub(super) fn build_outline(&self) -> OutlineLevel {
        self.outline_level(0, "Root".to_string(), 0)
    }

    fn outline_level(&self, li: usize, title: String, depth: usize) -> OutlineLevel {
        let level = &self.levels[li];
        let mut out = OutlineLevel {
            level: li,
            title,
            frames: level.frames.iter().map(|f| OutlineItem {
                target: FindTarget::Frame(f.id),
                title: if f.title.is_empty() { "Frame".to_string() } else { f.title.clone() },
                kind: "Frame".to_string(),
            }).collect(),
            nodes: Vec::new(),
            unnamed: 0,
            children: Vec::new(),
        };
        for node in &level.nodes {
            let id = node.node_id();
            if id == BRIDGE_IN_NODE_ID || id == BRIDGE_OUT_NODE_ID { continue; }
            let inner = self.levels.iter().position(|l| l.subgraph_id == Some(id) && l.parent_level_idx == Some(li));
            match inner {
                Some(inner) if depth < MAX_DEPTH => {
                    out.children.push(self.outline_level(inner, node.display_title().to_string(), depth + 1));
                }
                Some(_) => {}
                None if node.title().is_empty() => out.unnamed += 1,
                None => out.nodes.push(OutlineItem {
                    target: FindTarget::Node(id),
                    title: node.title().to_string(),
                    kind: node.type_name().to_string(),
                }),
            }
        }
        out
    }

    /// Open a level itself, without selecting anything in it.
    pub fn go_to_level(&mut self, level: usize) {
        self.observe_place();
        if self.open_level(level).is_some() {
            self.record_jump();
        }
    }

    /// Draw the outline into the left panel; a click goes there. The tree is
    /// rebuilt only when the project's names or levels changed.
    pub fn show_outline(&mut self, ui: &mut Ui, query: &mut String) {
        ui.horizontal(|ui| {
            ui.label(egui_phosphor::regular::MAGNIFYING_GLASS);
            ui.add(egui::TextEdit::singleline(query)
                .id(egui::Id::new("outline_filter"))
                .hint_text("Filter levels, frames, nodes...")
                .desired_width(ui.available_width()));
        });
        ui.separator();

        let signature = self.outline_signature();
        if self.outline_cache.as_ref().is_none_or(|(sig, _)| *sig != signature) {
            self.outline_cache = Some((signature, self.build_outline()));
        }
        let Some((_, tree)) = &self.outline_cache else { return };
        let query = query.trim();
        let filtered;
        let tree = if query.is_empty() {
            tree
        } else {
            match tree.filtered(query) {
                Some(t) => {
                    filtered = t;
                    &filtered
                }
                None => {
                    ui.colored_label(theme::TEXT_DIM, "nothing found");
                    return;
                }
            }
        };

        let mut go: Option<(usize, Option<FindTarget>)> = None;
        let active = self.active_level;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            draw_level(ui, tree, active, !query.is_empty(), &mut go);
        });
        match go {
            Some((level, Some(target))) => self.go_to(level, &target),
            Some((level, None)) => self.go_to_level(level),
            None => {}
        }
    }
}

fn draw_level(ui: &mut Ui, lvl: &OutlineLevel, active: usize, filtering: bool, go: &mut Option<(usize, Option<FindTarget>)>) {
    let id = ui.make_persistent_id(("outline_level", lvl.level));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, lvl.level == 0 || lvl.contains_level(active));
    if filtering {
        state.set_open(true);
    }
    state
        .show_header(ui, |ui| {
            let text = egui::RichText::new(&lvl.title).strong();
            if ui.selectable_label(lvl.level == active, text).clicked() {
                *go = Some((lvl.level, None));
            }
        })
        .body(|ui| {
            for frame in &lvl.frames {
                item_row(ui, frame, lvl.level, go);
            }
            for child in &lvl.children {
                draw_level(ui, child, active, filtering, go);
            }
            if !lvl.nodes.is_empty() {
                egui::CollapsingHeader::new(format!("Nodes ({})", lvl.nodes.len()))
                    .id_salt(("outline_nodes", lvl.level))
                    .default_open(false)
                    .open(filtering.then_some(true))
                    .show(ui, |ui| {
                        for node in &lvl.nodes {
                            item_row(ui, node, lvl.level, go);
                        }
                    });
            }
            if lvl.unnamed > 0 {
                ui.colored_label(theme::TEXT_DIM, format!("{} more without a name", lvl.unnamed));
            }
        });
}

fn item_row(ui: &mut Ui, item: &OutlineItem, level: usize, go: &mut Option<(usize, Option<FindTarget>)>) {
    ui.horizontal(|ui| {
        if ui.selectable_label(false, &item.title).clicked() {
            *go = Some((level, Some(item.target.clone())));
        }
        if item.title != item.kind {
            ui.colored_label(theme::TEXT_DIM, &item.kind);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::types::new_shared_state;
    use crate::widgets::nodes::ui::fader::FaderWidget;

    fn subgraph(id: u64, name: &str) -> Box<dyn NodeWidget> {
        let mut s = SubgraphWidget::new(NodeId(id), new_shared_state(0, 0));
        s.restore_from_save(Some(&serde_json::json!({ "name": name })), &[]);
        Box::new(s)
    }

    fn fader(id: u64, name: &str) -> Box<dyn NodeWidget> {
        let mut f = FaderWidget::new(NodeId(id), new_shared_state(0, 1));
        f.set_name(name);
        Box::new(f)
    }

    /// Root: LaunchPad (1) > Sequence (2) > "Master" fader (3) and an unnamed
    /// fader (5); "Master Dimmer" fader (4) and a frame "Stage" at the root.
    fn project() -> NodeGraph {
        let mut g = NodeGraph::new();
        g.add_node(subgraph(1, "LaunchPad"), Pos2::ZERO);
        g.add_node(fader(4, "Master Dimmer"), Pos2::new(400.0, 300.0));
        g.levels[0].frames.push(GraphFrame {
            id: 7, title: "Stage".into(), color: Color32::WHITE,
            notes: String::new(), pos: Pos2::new(1000.0, 1000.0), size: Vec2::new(200.0, 100.0),
        });
        g.navigate_into_by_index(0);
        g.add_node(subgraph(2, "Sequence"), Pos2::ZERO);
        g.navigate_into_by_index(2);
        g.add_node(fader(3, "Master"), Pos2::new(600.0, 200.0));
        g.add_node(fader(5, ""), Pos2::new(700.0, 200.0));
        g.navigate_to_level(0);
        g
    }

    #[test]
    fn the_tree_follows_the_subgraphs_and_counts_what_it_leaves_out() {
        let tree = project().build_outline();
        assert_eq!(tree.title, "Root");
        assert_eq!(tree.frames.len(), 1);
        assert_eq!(tree.nodes.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Master Dimmer"]);
        assert_eq!(tree.children.len(), 1, "a Subgraph is a level, not a node");
        let launchpad = &tree.children[0];
        assert_eq!(launchpad.title, "LaunchPad");
        let sequence = &launchpad.children[0];
        assert_eq!(sequence.level, 2);
        assert_eq!(sequence.nodes.len(), 1);
        assert_eq!(sequence.unnamed, 1);
        assert!(tree.contains_level(2) && !sequence.contains_level(0));
    }

    #[test]
    fn a_filter_keeps_matches_and_the_levels_on_the_way() {
        let tree = project().build_outline();
        let f = tree.filtered("master").unwrap();
        assert_eq!(f.nodes.len(), 1, "Master Dimmer at the root");
        assert!(f.frames.is_empty());
        let seq = &f.children[0].children[0];
        assert_eq!(seq.nodes[0].title, "Master");
        let f = tree.filtered("stage").unwrap();
        assert!(f.children.is_empty());
        assert_eq!(f.frames.len(), 1);
        let f = tree.filtered("sequence").unwrap();
        assert_eq!(f.children[0].children[0].title, "Sequence", "a level matches by its title");
        assert!(tree.filtered("zzz").is_none());
    }

    #[test]
    fn the_signature_moves_with_names_and_levels_only() {
        let mut g = project();
        let before = g.outline_signature();
        g.active_mut().pan = Vec2::new(5.0, 5.0);
        assert_eq!(g.outline_signature(), before, "panning is not a change");
        g.levels[0].frames[0].title = "Backstage".into();
        assert_ne!(g.outline_signature(), before);
    }

    #[test]
    fn going_to_a_level_records_it() {
        let mut g = project();
        g.observe_place();
        g.go_to_level(2);
        assert_eq!(g.active_level_index(), 2);
        g.go_back();
        assert_eq!(g.active_level_index(), 0);
    }
}
