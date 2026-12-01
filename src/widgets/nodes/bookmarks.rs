//! Nine numbered places of the project (a level and a view on it), saved at
//! the root of the project file (`ProjectFile::bookmarks`).

use serde::{Deserialize, Serialize};

pub const SLOTS: usize = 9;

/// A level is named by the ids of the Subgraph nodes from the root down, so a
/// rename or a move does not lose it; one whose subgraph was deleted is
/// unavailable and stays in its slot until the user clears it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    /// 1 to 9, as on the keys.
    pub slot: u8,
    pub path: Vec<u64>,
    pub pan: [f32; 2],
    pub zoom: f32,
    /// Without one, the level's own name stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bookmarks {
    slots: [Option<Bookmark>; SLOTS],
}

impl Bookmarks {
    pub fn get(&self, index: usize) -> Option<&Bookmark> {
        self.slots.get(index)?.as_ref()
    }

    pub fn set(&mut self, index: usize, mut bookmark: Bookmark) {
        if let Some(slot) = self.slots.get_mut(index) {
            bookmark.slot = index as u8 + 1;
            *slot = Some(bookmark);
        }
    }

    pub fn clear(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = None;
        }
    }

    /// An empty name goes back to the level's own.
    pub fn rename(&mut self, index: usize, name: &str) {
        if let Some(Some(b)) = self.slots.get_mut(index) {
            let name = name.trim();
            b.name = (!name.is_empty()).then(|| name.to_string());
        }
    }

    pub fn to_saved(&self) -> Vec<Bookmark> {
        self.slots.iter().flatten().cloned().collect()
    }

    /// A slot outside 1 to 9 is dropped, and the first of two for one slot wins.
    pub fn from_saved(saved: &[Bookmark]) -> Self {
        let mut out = Self::default();
        for b in saved {
            let Some(index) = usize::from(b.slot).checked_sub(1).filter(|&i| i < SLOTS) else { continue };
            if out.slots[index].is_none() {
                out.slots[index] = Some(b.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bm(slot: u8, path: &[u64]) -> Bookmark {
        Bookmark { slot, path: path.to_vec(), pan: [10.0, -4.5], zoom: 1.25, name: None }
    }

    #[test]
    fn saves_and_loads_through_json() {
        let mut b = Bookmarks::default();
        b.set(0, bm(0, &[]));
        b.set(4, bm(0, &[3, 8]));
        b.rename(4, "  Sequencer ");
        let json = serde_json::to_string(&b.to_saved()).unwrap();
        let back = Bookmarks::from_saved(&serde_json::from_str::<Vec<Bookmark>>(&json).unwrap());
        assert_eq!(back, b);
        assert_eq!(back.get(4).unwrap().slot, 5);
        assert_eq!(back.get(4).unwrap().name.as_deref(), Some("Sequencer"));
        assert!(back.get(1).is_none());
    }

    #[test]
    fn an_empty_name_goes_back_to_the_levels_own() {
        let mut b = Bookmarks::default();
        b.set(2, bm(0, &[1]));
        b.rename(2, "x");
        b.rename(2, " ");
        assert_eq!(b.get(2).unwrap().name, None);
    }

    #[test]
    fn nonsense_slots_are_dropped_when_loading() {
        let loaded = Bookmarks::from_saved(&[bm(0, &[1]), bm(10, &[2]), bm(3, &[3]), bm(3, &[4])]);
        assert_eq!(loaded.to_saved(), vec![bm(3, &[3])]);
    }

    #[test]
    fn clearing_empties_the_slot() {
        let mut b = Bookmarks::default();
        b.set(8, bm(0, &[]));
        assert_eq!(b.to_saved().len(), 1);
        b.clear(8);
        assert!(b.to_saved().is_empty());
    }
}
