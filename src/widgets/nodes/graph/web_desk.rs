//! The Desk as the web page sees it. Walks the same items the Desk view draws
//! (`collect_desk`: nodes of every level, per instance) and describes each by
//! what its node publishes, through `net::web::controls`. Nothing is drawn and
//! no widget is touched, so it costs a lock per item.

use super::desk::{DeskKind, collect_desk};
use super::*;
use crate::net::web::controls::{Derived, Facts, Part, derive};
use crate::net::web::hub::{ItemSpec, Published, assemble};
use crate::net::web::protocol::Page;

/// What `node` offers for `kind`: the controls the page gets.
fn describe(node: &dyn NodeWidget, kind: &DeskKind) -> Derived {
    let shown = node
        .ui_outputs()
        .first()
        .map(|p| (p.def.port_type, false))
        .or_else(|| node.ui_inputs().first().map(|p| (p.def.port_type, true)));
    let label = match kind {
        DeskKind::Param(name) => node.param_display(name).1,
        _ => String::new(),
    };
    let part = match kind {
        DeskKind::Node => Part::Node,
        DeskKind::Snapshots => Part::Snapshots,
        DeskKind::Param(name) => Part::Setting(name),
    };
    let shared = node.shared_state().lock();
    derive(&Facts { type_name: node.type_name(), part, setting_label: &label, shared: &shared, shown })
}

fn title_of(node: &dyn NodeWidget, kind: &DeskKind) -> String {
    let title = node.display_title();
    match kind {
        DeskKind::Node => title.to_string(),
        DeskKind::Snapshots => format!("{title} snapshots"),
        DeskKind::Param(name) => format!("{title}: {}", node.param_display(name).1),
    }
}

impl NodeGraph {
    /// Every item on the Desk, with the controls each offers. A remote can
    /// only play them: what this returns has no way to move, resize, add or
    /// remove an item.
    pub fn web_desk(&self, instance_name: &str) -> Published {
        let entries = collect_desk(&self.levels, &self.reachable_levels(), &self.desk);
        let items = entries
            .iter()
            .map(|e| {
                let node = self.levels[e.level].nodes[e.index].as_ref();
                ItemSpec {
                    page: e.page,
                    rect: [e.rect.min.x, e.rect.min.y, e.rect.width(), e.rect.height()],
                    title: title_of(node, &e.kind),
                    node: node.shared_state().clone(),
                    derived: describe(node, &e.kind),
                }
            })
            .collect();
        let pages = self.desk.pages.iter().map(|p| Page { id: p.id, name: p.name.clone() }).collect();
        assemble(instance_name, pages, items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::types::{DeskItem, DeskRect};
    use crate::net::web::protocol::Kind;

    fn placed(node: &dyn NodeWidget, page: u64, pos: [f32; 2]) {
        DeskItem::edit(&mut node.shared_state().lock().desk, |d| {
            d.node = Some(DeskRect { page, pos, size: [200.0, 120.0] });
        });
    }

    #[test]
    fn the_desk_becomes_items_with_their_rects_and_controls() {
        let ctx = crate::app::registry::test_context();
        let table = crate::app::registry::node_table();
        let mut graph = NodeGraph::new();
        let fader = table.iter().find(|d| d.name == "Fader").unwrap();
        let widget = (fader.widget)(NodeId(5), new_shared_state(fader.channels.0, fader.channels.1), &ctx);
        // What the engine would have mirrored.
        widget.shared_state().lock().hand_controls = vec![crate::engine::mappings::HandControl::level("value")];
        placed(widget.as_ref(), 1, [40.0, 60.0]);
        graph.levels[0].nodes.push(widget);
        graph.set_desk(crate::widgets::nodes::desk::DeskDoc { pages: vec![crate::widgets::nodes::desk::DeskPage { id: 1, name: "Main".into() }], ..Default::default() });

        let published = graph.web_desk("Studio");
        assert_eq!(published.layout.name, "Studio");
        assert_eq!(published.layout.pages.len(), 1);
        let item = &published.layout.items[0];
        assert_eq!((item.page, item.x, item.y, item.w, item.h), (1, 40.0, 60.0, 200.0, 120.0));
        assert_eq!(item.title, "Fader");
        assert_eq!(item.controls[0].kind, Kind::Fader);
        assert_eq!(published.bound.len(), 1);
    }

    #[test]
    fn every_node_that_shows_on_a_surface_can_be_described() {
        let ctx = crate::app::registry::test_context();
        let mut described = 0;
        for desc in crate::app::registry::node_table() {
            let widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), &ctx);
            if !widget.shows_on_surfaces() {
                continue;
            }
            // As the engine mirrors it: the controls it has and its settings.
            let engine = (desc.engine)(NodeId(1), &ctx);
            {
                let mut shared = widget.shared_state().lock();
                shared.hand_controls = engine.hand_controls();
                shared.hand_values = vec![0.0; shared.hand_controls.len()];
                shared.current_params = engine.params();
                shared.default_params = engine.params();
            }
            let mut kinds = vec![DeskKind::Node, DeskKind::Snapshots];
            kinds.extend(engine.params().iter().map(|p| DeskKind::Param(p.name().to_string())));
            for kind in kinds {
                let derived = describe(widget.as_ref(), &kind);
                assert!(!derived.controls.is_empty(), "{} {kind:?} has nothing to show", desc.name);
            }
            described += 1;
        }
        assert!(described > 10, "only {described} nodes show on surfaces");
    }
}
