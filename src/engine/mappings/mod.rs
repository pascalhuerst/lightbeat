//! Mappings: a key, a controller input, a DMX channel or an MQTT topic driving a setting or a
//! control of a node, learned from the user pressing or moving it.
//!
//! - `model`: the data the project saves (`Mapping`, `Source`, `Target`).
//! - `sources`: the keyboard state the UI publishes and the engine's snapshot
//!   of the sources, once per tick.
//! - `runtime`: a node's mappings as the engine runs them, from
//!   `InnerGraph::tick_with`.
//! - `learn`: the state machine behind "Learn mapping".
//! - `labels`: words for lists, and what a node offers as targets.
//!
//! A node's mappings are UI-owned (`NodeSharedState::mappings`), saved with the
//! node, and reach the engine through `pending_mappings`, like promoted params.

pub mod labels;
pub mod learn;
pub mod model;
pub mod runtime;
pub mod sources;

pub use model::{BinaryMode, HandControl, Mapping, MappingLive, Source, Takeover, Target};
pub use runtime::NodeMappings;

use crate::engine::types::NodeSharedState;
use std::sync::atomic::{AtomicU64, Ordering};

/// Counts every change to any node's mapping list, so a view that lists them
/// all (the Mappings window, the keys the app keeps from its shortcuts) can
/// tell that its copy is stale without locking every node.
static REVISION: AtomicU64 = AtomicU64::new(0);

pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// Something set a node's `mappings` list; for code that does so without
/// `push_mappings` (loading a project).
pub fn note_changed() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}

impl NodeSharedState {
    /// Map `target` of this node to `source`, with the options that suit the
    /// target. The id of the new mapping; `None` when the node does not offer
    /// the target (see `labels::targets_of`).
    pub fn add_mapping(&mut self, source: Source, target: Target) -> Option<u32> {
        let kind = labels::targets_of(self).into_iter().find(|t| t.target == target)?.kind;
        let id = Mapping::next_id(&self.mappings);
        self.mappings.push(Mapping::new(id, source, target, kind));
        self.push_mappings();
        Some(id)
    }

    pub fn remove_mapping(&mut self, id: u32) {
        self.mappings.retain(|m| m.id != id);
        self.push_mappings();
    }

    /// Change one mapping. The range stays inside 0..1 whatever `edit` does.
    pub fn edit_mapping(&mut self, id: u32, edit: impl FnOnce(&mut Mapping)) {
        if let Some(m) = self.mappings.iter_mut().find(|m| m.id == id) {
            edit(m);
            m.min = m.min.clamp(0.0, 1.0);
            m.max = m.max.clamp(0.0, 1.0);
            self.push_mappings();
        }
    }

    /// Hand the list to the engine.
    pub fn push_mappings(&mut self) {
        note_changed();
        self.pending_mappings = Some(self.mappings.clone());
    }
}
