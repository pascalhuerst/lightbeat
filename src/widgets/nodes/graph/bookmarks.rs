//! The graph's side of the bookmarks: store the view, go to one, name it.

use super::history::Place;
use super::*;
use crate::widgets::nodes::bookmarks::{Bookmark, Bookmarks, SLOTS};

impl NodeGraph {
    pub fn bookmarks(&self) -> &Bookmarks {
        &self.bookmarks
    }

    pub fn set_bookmarks(&mut self, bookmarks: Bookmarks) {
        self.bookmarks = bookmarks;
    }

    pub fn store_bookmark(&mut self, index: usize) {
        if index >= SLOTS { return }
        let here = self.current_place();
        self.bookmarks.set(index, Bookmark {
            slot: 0,
            path: here.path.iter().map(|id| id.0).collect(),
            pan: [here.pan.x, here.pan.y],
            zoom: here.zoom,
            name: None,
        });
    }

    fn bookmark_place(&self, index: usize) -> Option<Place> {
        let b = self.bookmarks.get(index)?;
        Some(Place {
            path: b.path.iter().map(|&id| NodeId(id)).collect(),
            pan: Vec2::new(b.pan[0], b.pan[1]),
            zoom: b.zoom,
        })
    }

    /// Whether the bookmark's level still exists.
    pub fn bookmark_available(&self, index: usize) -> bool {
        self.bookmark_place(index).is_some_and(|p| self.level_for_path(&p.path).is_some())
    }

    /// Go to a bookmark the way any other jump goes, so Back returns from it.
    /// One whose level is gone is not followed.
    pub fn go_bookmark(&mut self, index: usize) -> bool {
        match self.bookmark_place(index) {
            Some(place) if self.bookmark_available(index) => self.jump_to_place(&place),
            _ => false,
        }
    }

    /// What the menu shows for a filled slot: its own name, else the name of
    /// its level.
    pub fn bookmark_label(&self, index: usize) -> Option<String> {
        let b = self.bookmarks.get(index)?;
        if let Some(name) = &b.name {
            return Some(name.clone());
        }
        let place = self.bookmark_place(index)?;
        let Some(level) = self.level_for_path(&place.path) else { return Some("(level gone)".into()) };
        Some(self.level_titles(level).and_then(|t| t.last().cloned()).unwrap_or_else(|| "Root".into()))
    }

    /// The bookmark's own name, empty when it has none.
    pub fn bookmark_name(&self, index: usize) -> String {
        self.bookmarks.get(index).and_then(|b| b.name.clone()).unwrap_or_default()
    }

    pub fn rename_bookmark(&mut self, index: usize, name: &str) {
        self.bookmarks.rename(index, name);
    }

    pub fn clear_bookmark(&mut self, index: usize) {
        self.bookmarks.clear(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::types::new_shared_state;

    fn subgraph(id: u64, name: &str) -> Box<dyn NodeWidget> {
        let mut s = SubgraphWidget::new(NodeId(id), new_shared_state(0, 0));
        s.restore_from_save(Some(&serde_json::json!({ "name": name })), &[]);
        Box::new(s)
    }

    fn project() -> NodeGraph {
        let mut g = NodeGraph::new();
        g.add_node(subgraph(1, "LaunchPad"), Pos2::ZERO);
        g.navigate_into_by_index(0);
        g.add_node(subgraph(2, "Sequence"), Pos2::ZERO);
        g.navigate_into_by_index(2);
        g.navigate_to_level(0);
        g
    }

    #[test]
    fn store_go_and_the_history_returns() {
        let mut g = project();
        g.observe_place();
        g.navigate_to_level(2);
        g.active_mut().pan = Vec2::new(12.0, 7.0);
        g.active_mut().zoom = 0.8;
        g.store_bookmark(2);
        g.navigate_to_level(0);
        g.observe_place();
        assert!(g.go_bookmark(2));
        assert_eq!(g.active_level_index(), 2);
        assert_eq!(g.active().pan, Vec2::new(12.0, 7.0));
        assert_eq!(g.active().zoom, 0.8);
        g.go_back();
        assert_eq!(g.active_level_index(), 0, "a bookmark jump is an entry in the history");
        assert!(!g.go_bookmark(5), "an empty slot goes nowhere");
    }

    #[test]
    fn a_bookmark_survives_save_and_load_by_ids_not_indices() {
        let mut g = project();
        g.navigate_to_level(2);
        g.store_bookmark(0);
        g.rename_bookmark(0, "Steps");
        g.navigate_to_level(0);
        let saved = g.bookmarks().to_saved();
        let mut other = project();
        other.set_bookmarks(Bookmarks::from_saved(&saved));
        assert!(other.bookmark_available(0));
        assert_eq!(other.bookmark_label(0).as_deref(), Some("Steps"));
        other.rename_bookmark(0, "");
        assert_eq!(other.bookmark_label(0).as_deref(), Some("Sequence"));
    }

    #[test]
    fn the_project_file_carries_the_bookmarks_and_older_files_have_none() {
        let mut g = project();
        g.navigate_to_level(2);
        g.store_bookmark(6);
        let file = crate::project::save_graph(&g);
        let json = serde_json::to_string(&file).unwrap();
        let back: crate::project::ProjectFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.bookmarks, file.bookmarks);
        assert_eq!(back.bookmarks[0].slot, 7);
        assert_eq!(back.bookmarks[0].path, vec![1, 2]);

        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value.as_object_mut().unwrap().remove("bookmarks");
        let old: crate::project::ProjectFile = serde_json::from_value(value).unwrap();
        assert!(old.bookmarks.is_empty());
        let empty = crate::project::save_graph(&project());
        assert!(!serde_json::to_string(&empty).unwrap().contains("bookmarks"), "nothing is written without any");
    }

    #[test]
    fn a_bookmark_whose_level_is_gone_is_not_followed() {
        let mut g = project();
        g.navigate_to_level(2);
        g.store_bookmark(1);
        g.navigate_to_level(0);
        g.levels[1].nodes.retain(|n| n.node_id() != NodeId(2));
        g.levels[1].states.retain(|s| s.id != NodeId(2));
        assert!(!g.bookmark_available(1));
        assert!(!g.go_bookmark(1));
        assert_eq!(g.active_level_index(), 0);
        assert_eq!(g.bookmark_label(1).as_deref(), Some("(level gone)"));
    }

    #[test]
    fn the_root_is_called_root() {
        let mut g = project();
        g.store_bookmark(3);
        assert_eq!(g.bookmark_label(3).as_deref(), Some("Root"));
    }
}
