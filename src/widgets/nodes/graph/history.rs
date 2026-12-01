//! Back / forward through the places the user has been to, like a browser.
//! A place is a level (the subgraph ids from the root) and the view on it.
//! Not saved with the project.

use super::*;

/// How many places are remembered.
pub(super) const HISTORY_CAP: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Subgraph node ids from the root down; empty is the root level.
    pub path: Vec<NodeId>,
    pub pan: Vec2,
    pub zoom: f32,
}

impl Place {
    /// Same level and (nearly) the same view: going there would change nothing.
    fn is_here(&self, other: &Place) -> bool {
        self.path == other.path
            && (self.pan - other.pan).length() < 1.0
            && (self.zoom - other.zoom).abs() < 0.01
    }
}

#[derive(Debug, Default, Clone)]
pub(super) struct History {
    entries: Vec<Place>,
    /// Index of the place the user is at.
    cur: usize,
}

impl History {
    /// Called every frame with where the user is. Panning and zooming only
    /// update the entry being stood on, so that Back returns to exactly this
    /// view; arriving on another level (a double-click, a breadcrumb) is a new
    /// entry.
    pub(super) fn observe(&mut self, now: Place) {
        match self.entries.get_mut(self.cur) {
            Some(here) if here.path == now.path => {
                here.pan = now.pan;
                here.zoom = now.zoom;
            }
            _ => self.push(now),
        }
    }

    /// A jump: a new entry after the current one; whatever lay ahead is gone.
    pub(super) fn push(&mut self, place: Place) {
        if self.entries.get(self.cur).is_some_and(|here| here.is_here(&place)) {
            return;
        }
        self.entries.truncate(self.cur + 1);
        self.entries.push(place);
        if self.entries.len() > HISTORY_CAP {
            self.entries.remove(0);
        }
        self.cur = self.entries.len() - 1;
    }

    /// The nearest place before this one that is still `alive`, which becomes
    /// the current one.
    pub(super) fn back(&mut self, alive: impl Fn(&Place) -> bool) -> Option<Place> {
        let found = (0..self.cur).rev().find(|&i| alive(&self.entries[i]))?;
        self.cur = found;
        Some(self.entries[found].clone())
    }

    pub(super) fn forward(&mut self, alive: impl Fn(&Place) -> bool) -> Option<Place> {
        let found = (self.cur + 1..self.entries.len()).find(|&i| alive(&self.entries[i]))?;
        self.cur = found;
        Some(self.entries[found].clone())
    }

    pub(super) fn can_back(&self, alive: impl Fn(&Place) -> bool) -> bool {
        (0..self.cur).any(|i| alive(&self.entries[i]))
    }

    pub(super) fn can_forward(&self, alive: impl Fn(&Place) -> bool) -> bool {
        (self.cur + 1..self.entries.len()).any(|i| alive(&self.entries[i]))
    }
}

impl NodeGraph {
    /// The level holding exactly this chain of subgraphs, if it exists and
    /// can be reached.
    pub(super) fn level_for_path(&self, path: &[NodeId]) -> Option<usize> {
        let Some(last) = path.last() else { return Some(0) };
        let idx = self.levels.iter().position(|l| l.subgraph_id == Some(*last))?;
        (self.level_chain(idx)? == path).then_some(idx)
    }

    pub(super) fn current_place(&self) -> Place {
        let level = self.active();
        Place { path: self.current_subgraph_path(), pan: level.pan, zoom: level.zoom }
    }

    /// Another project is on screen: the places of the old one mean nothing.
    pub fn forget_places(&mut self) {
        self.history = History::default();
    }

    /// Per-frame upkeep (`maintain`).
    pub(super) fn observe_place(&mut self) {
        let here = self.current_place();
        self.history.observe(here);
    }

    /// Write down that the user has just jumped to where they are now.
    pub(super) fn record_jump(&mut self) {
        let here = self.current_place();
        self.history.push(here);
    }

    /// Put the view where `place` was. `false` when its level is gone or
    /// cannot be opened.
    pub(super) fn restore_place(&mut self, place: &Place) -> bool {
        let Some(level) = self.level_for_path(&place.path) else { return false };
        if self.open_level(level) != Some(None) { return false }
        let lvl = self.active_mut();
        lvl.pan = place.pan;
        lvl.zoom = place.zoom;
        true
    }

    /// Open a place the user did not come to by walking: the history keeps
    /// the one it left and gets this one.
    pub(super) fn jump_to_place(&mut self, place: &Place) -> bool {
        self.observe_place();
        let ok = self.restore_place(place);
        if ok {
            self.record_jump();
        }
        ok
    }

    pub fn can_go_back(&self) -> bool {
        self.history.can_back(|p| self.level_for_path(&p.path).is_some())
    }

    pub fn can_go_forward(&self) -> bool {
        self.history.can_forward(|p| self.level_for_path(&p.path).is_some())
    }

    pub fn go_back(&mut self) {
        self.observe_place();
        let mut history = std::mem::take(&mut self.history);
        let place = history.back(|p| self.level_for_path(&p.path).is_some());
        self.history = history;
        if let Some(place) = place {
            self.restore_place(&place);
        }
    }

    pub fn go_forward(&mut self) {
        self.observe_place();
        let mut history = std::mem::take(&mut self.history);
        let place = history.forward(|p| self.level_for_path(&p.path).is_some());
        self.history = history;
        if let Some(place) = place {
            self.restore_place(&place);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ids: &[u64], x: f32) -> Place {
        Place { path: ids.iter().map(|&i| NodeId(i)).collect(), pan: Vec2::new(x, 0.0), zoom: 1.0 }
    }

    fn all(_: &Place) -> bool { true }

    #[test]
    fn panning_updates_the_entry_and_does_not_add_one() {
        let mut h = History::default();
        h.observe(at(&[], 0.0));
        h.observe(at(&[], 50.0));
        h.push(at(&[1], 0.0));
        assert_eq!(h.back(all), Some(at(&[], 50.0)), "back returns to where the user left it");
    }

    #[test]
    fn changing_level_pushes_and_back_and_forward_walk() {
        let mut h = History::default();
        h.observe(at(&[], 0.0));
        h.observe(at(&[1], 5.0));
        h.observe(at(&[1, 2], 7.0));
        assert_eq!(h.back(all), Some(at(&[1], 5.0)));
        assert_eq!(h.back(all), Some(at(&[], 0.0)));
        assert_eq!(h.back(all), None);
        assert_eq!(h.forward(all), Some(at(&[1], 5.0)));
        assert_eq!(h.forward(all), Some(at(&[1, 2], 7.0)));
        assert_eq!(h.forward(all), None);
    }

    #[test]
    fn going_elsewhere_after_back_drops_the_forward_part() {
        let mut h = History::default();
        h.observe(at(&[], 0.0));
        h.observe(at(&[1], 0.0));
        h.observe(at(&[2], 0.0));
        h.back(all);
        h.push(at(&[3], 0.0));
        assert!(!h.can_forward(all));
        assert_eq!(h.back(all), Some(at(&[1], 0.0)));
    }

    #[test]
    fn the_history_is_capped() {
        let mut h = History::default();
        for i in 0..(HISTORY_CAP as u64 + 20) {
            h.push(at(&[i + 1], 0.0));
        }
        assert_eq!(h.entries.len(), HISTORY_CAP);
        assert_eq!(h.entries[0], at(&[21], 0.0), "the oldest ones went");
        assert_eq!(h.cur, HISTORY_CAP - 1);
    }

    #[test]
    fn dead_levels_are_skipped_both_ways() {
        let mut h = History::default();
        h.observe(at(&[], 0.0));
        h.observe(at(&[1], 0.0));
        h.observe(at(&[2], 0.0));
        h.observe(at(&[3], 0.0));
        let alive = |p: &Place| p.path != vec![NodeId(1)] && p.path != vec![NodeId(2)];
        assert_eq!(h.back(alive), Some(at(&[], 0.0)));
        assert_eq!(h.forward(alive), Some(at(&[3], 0.0)));
        assert!(!h.can_back(|p: &Place| p.path == vec![NodeId(3)]));
    }

    #[test]
    fn jumping_to_where_you_are_adds_nothing() {
        let mut h = History::default();
        h.push(at(&[1], 0.0));
        h.push(at(&[1], 0.2));
        assert_eq!(h.entries.len(), 1);
    }
}
