use crate::LightBeatApp;
use crate::engine;
use crate::macros;
use crate::project;
use eframe::egui;
use crate::macros::Macro;
use crate::linked;
use crate::widgets::nodes::meta::subgraph::LibraryState;
use crate::engine::types::NodeId;
use crate::widgets::nodes::graph::MacroRequest;

/// State for the modal "Save as macro" dialog.
pub(crate) struct SaveMacroDialog {
    /// Subgraph node id whose inner graph we're saving.
    pub(crate) target_node: NodeId,
    /// Subgraph path to the target's *parent* level (i.e., the level the
    /// target node lives in). Empty = root.
    pub(crate) parent_path: Vec<NodeId>,
    pub(crate) name: String,
    pub(crate) group: String,
    pub(crate) description: String,
    /// Comma-separated tag input.
    pub(crate) tags: String,
    pub(crate) error: Option<String>,
    /// When set, "Save" overwrites this existing macro file. Name/group
    /// become read-only since the destination path is already fixed.
    pub(crate) overwrite_path: Option<std::path::PathBuf>,
}

/// Payload carried during a macro-library → canvas drag.
#[derive(Clone)]
pub(crate) struct MacroDragPayload {
    pub(crate) path: std::path::PathBuf,
}

impl LightBeatApp {
    /// Handle a macro request emitted by the right-click menu in the graph.
    pub(crate) fn handle_macro_request(&mut self, req: MacroRequest) {
        match req {
            MacroRequest::SaveAs { node_id, subgraph_path } => {
                // The selected subgraph's parent level is the current
                // subgraph_path; the inner graph we want to save belongs to
                // the target node itself.
                let _ = node_id;
                self.save_macro_dialog = Some(SaveMacroDialog {
                    target_node: node_id,
                    parent_path: subgraph_path,
                    name: String::new(),
                    group: String::new(),
                    description: String::new(),
                    tags: String::new(),
                    error: None,
                    overwrite_path: None,
                });
            }
            MacroRequest::UpdateFromLibrary { node_id } => self.update_from_library(node_id),
        }
    }

    /// Replace the definition of the macro instance `node_id` with the
    /// library file's graph in every instance. What is on a front panel keeps
    /// the instance's values (matched by the identities the nodes have).
    pub(crate) fn update_from_library(&mut self, node_id: NodeId) {
        let Some((_, path, _)) = self.graph.selected_macro().filter(|(id, _, _)| *id == node_id) else { return };
        let m = match Macro::load_from_file(std::path::Path::new(&path)) {
            Ok(m) => m,
            Err(e) => {
                self.report_error(format!("Could not load the macro {path}: {e}"));
                return;
            }
        };
        let Some(own_path) = self.graph.path_to_subgraph(node_id) else { return };
        let project_now = project::save_graph(&self.graph);
        let Some(own) = linked::node_at(&project_now, &own_path) else { return };
        let Some(definition) = linked::definition_of(own) else { return };

        let mut inner = m.graph.clone();
        linked::assign_def_nodes(&mut inner);
        let mut source = own.clone();
        source.data = Some(macro_data(&m, &path, Some(linked::graph_hash(&m.graph)), Some(definition)));
        source.inner_graph = Some(inner);

        self.graph.assign_def_nodes();
        let names = self.graph.known();
        let graph = &mut self.graph;
        let steps = linked::plan_update(&project_now, definition, &source, &names, &mut || graph.alloc_id().0);
        self.apply_link_steps(&steps);
        self.library_hashes.remove(&path);
    }

    /// Whether the library file a macro instance came from still has the
    /// graph it was placed with. The file is read at most every few seconds.
    pub(crate) fn library_state_for(&mut self, path: &str, hash: Option<&str>) -> LibraryState {
        const REFRESH: std::time::Duration = std::time::Duration::from_secs(3);
        let stale = self.library_hashes.get(path).is_none_or(|(at, _)| at.elapsed() > REFRESH);
        if stale {
            let now = Macro::load_from_file(std::path::Path::new(path)).ok().map(|m| linked::graph_hash(&m.graph));
            self.library_hashes.insert(path.to_string(), (std::time::Instant::now(), now));
        }
        match (&self.library_hashes[path].1, hash) {
            (None, _) => LibraryState::Missing,
            // Placed before hashes were kept: nothing to compare with.
            (Some(_), None) => LibraryState::Unknown,
            (Some(h), Some(placed)) if h == placed => LibraryState::Current,
            (Some(_), Some(_)) => LibraryState::Changed,
        }
    }

    /// Tell the selected macro instance whether its library file changed.
    pub(crate) fn refresh_library_state(&mut self) {
        if let Some((id, path, hash)) = self.graph.selected_macro() {
            let state = self.library_state_for(&path, hash.as_deref());
            self.graph.set_library_state(id, state);
        }
    }

    /// Validate dialog input, build the .lbm file, write it. Returns Err on
    /// failure (kept open in the dialog).
    pub(crate) fn save_pending_macro(&mut self) -> Result<(), String> {
        let dlg = self.save_macro_dialog.as_ref()
            .ok_or_else(|| "no dialog state".to_string())?;
        let target_id = dlg.target_node;
        let group = dlg.group.trim().trim_matches('/').to_string();
        let name = dlg.name.trim().to_string();
        if name.is_empty() {
            return Err("Name is required".to_string());
        }
        let tags: Vec<String> = dlg.tags.split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();

        // Find the inner graph for the target subgraph.
        let level = self.graph.find_level_for_subgraph(target_id)
            .ok_or_else(|| "subgraph has no inner level (yet)".to_string())?;
        let mut inner = project::save_level(level, &self.graph);
        // Which nodes are "the same" across instances is worth keeping (an
        // update from the library finds them again); the project's own
        // definition ids mean nothing in a file.
        linked::strip_definitions(&mut inner);
        // Where a node sits on this project's Desk means nothing in a file.
        project::strip_placements(&mut inner);

        // Capture the subgraph's external port defs so the macro can
        // re-instantiate with the same I/O shape.
        let (inputs, outputs) = self.subgraph_port_defs(target_id, &dlg.parent_path);
        let size = self.subgraph_size(target_id);

        let m = Macro {
            format_version: macros::MACRO_FORMAT_VERSION,
            name: name.clone(),
            creator: String::new(),
            date: macros::now_timestamp(),
            description: dlg.description.clone(),
            tags,
            inputs,
            outputs,
            size,
            graph: inner,
        };
        let path = match &dlg.overwrite_path {
            Some(p) => p.clone(),
            None => {
                let p = self.library.path_for(&group, &name);
                if p.exists() {
                    return Err(format!("File already exists: {}", p.display()));
                }
                p
            }
        };
        m.save_to_file(&path)?;
        self.library.rescan();
        Ok(())
    }

    /// Read the subgraph's external port defs out of its widget at the
    /// given parent path. Returns `(inputs, outputs)` — empty if not found.
    fn subgraph_port_defs(
        &self,
        target_id: NodeId,
        _parent_path: &[NodeId],
    ) -> (
        Vec<engine::nodes::meta::subgraph::SubgraphPortDef>,
        Vec<engine::nodes::meta::subgraph::SubgraphPortDef>,
    ) {
        // The macro's port defs come from the `find_level_for_subgraph` we
        // already used for the inner graph: the bridge nodes inside that
        // level mirror the subgraph's external ports.
        // But simpler: walk up to the parent level and read SubgraphWidget
        // directly. We rely on the SubgraphWidget being in the active
        // graph somewhere with the matching node id.
        for level in self.graph.all_levels() {
            for (i, n) in level.nodes.iter().enumerate() {
                if level.states[i].id != target_id { continue; }
                // Can't downcast through &dyn; need &mut. Use a different
                // route: serialize the subgraph's pending shared.save_data
                // which contains the port defs JSON.
                let shared = n.shared_state().lock();
                if let Some(data) = &shared.save_data {
                    use engine::nodes::meta::subgraph::SubgraphPortDef;
                    let inputs = data.get("inputs")
                        .and_then(|v| v.as_array())
                        .map(|arr| arr.iter()
                            .filter_map(|v| serde_json::from_value::<SubgraphPortDef>(v.clone()).ok())
                            .collect())
                        .unwrap_or_default();
                    let outputs = data.get("outputs")
                        .and_then(|v| v.as_array())
                        .map(|arr| arr.iter()
                            .filter_map(|v| serde_json::from_value::<SubgraphPortDef>(v.clone()).ok())
                            .collect())
                        .unwrap_or_default();
                    return (inputs, outputs);
                }
            }
        }
        (Vec::new(), Vec::new())
    }

    /// Walk every level looking for a Subgraph node with the given id and
    /// return its `size_override` (the user-resized size). Returns None when
    /// the user has never resized it.
    fn subgraph_size(&self, target_id: NodeId) -> Option<[f32; 2]> {
        for level in self.graph.all_levels() {
            for (i, _n) in level.nodes.iter().enumerate() {
                if level.states[i].id != target_id { continue; }
                return level.states[i].size_override.map(|s| [s.x, s.y]);
            }
        }
        None
    }

    /// Load a macro file and add it as a locked Subgraph at the given
    /// world-space position. All NodeIds in the inner graph are remapped to
    /// fresh ones to avoid collisions with existing project nodes.
    pub(crate) fn instantiate_macro_from_path(&mut self, path: &std::path::Path, canvas_pos: egui::Pos2) {
        let m = match Macro::load_from_file(path) {
            Ok(m) => m,
            Err(e) => {
                self.report_error(format!("Could not load the macro {}: {e}", path.display()));
                return;
            }
        };
        if m.format_version != macros::MACRO_FORMAT_VERSION {
            self.report_error(format!("Macro '{}' has an unsupported format version {}.", m.name, m.format_version));
        }

        // The same file with the same graph is the same definition: placing it
        // again makes another instance of it instead of a second copy.
        let path_text = path.display().to_string();
        let hash = linked::graph_hash(&m.graph);
        let existing = self.graph.macro_definition(&path_text, &hash);
        let definition = existing.unwrap_or_else(linked::new_definition_id);

        // The nodes' identities in the definition are the macro's own node
        // ids, so they agree between placements.
        let mut inner = m.graph.clone();
        linked::assign_def_nodes(&mut inner);
        let mut inside = std::collections::HashSet::new();
        inside.insert(definition);
        linked::definitions_in(None, Some(&inner), &mut inside);
        if self.graph.paste_would_nest(&inside) {
            self.report_error(format!("'{}' was not placed: it would put a linked subgraph inside itself.", m.name));
            return;
        }

        // Remap all inner-graph NodeIds (recursively into nested subgraphs)
        // to fresh ones from the graph's allocator.
        remap_project_ids(&mut inner, || self.graph.alloc_id());

        let new_id = self.graph.alloc_id();
        let data = macro_data(&m, &path_text, Some(hash), Some(definition));
        let saved = project::SavedNode {
            type_name: "Subgraph".to_string(),
            id: new_id.0,
            pos: [canvas_pos.x, canvas_pos.y],
            size: m.size,
            params: Vec::new(),
            data: Some(data),
            inner_graph: Some(inner),
            disabled: false,
            promoted: Vec::new(),
            hide_unused_ports: false,
            panel: None,
            desk: None,
            mappings: Vec::new(),
            def_node: None,
            snapshots: Default::default(),
        };

        // Load this single node into the active level via the existing
        // project loader machinery (handles inner-graph descent + bridges).
        let pf = project::ProjectFile {
            version: project::PROJECT_VERSION,
            nodes: vec![saved.clone()],
            connections: Vec::new(),
            frames: Vec::new(),
            view: None,
            desk: None,
            bookmarks: Vec::new(),
            bridge_in_pos: None,
            bridge_out_pos: None,
        };
        let _indices = project::load_graph(&mut self.graph, &pf);

        // Spawn engine nodes + send queued commands + load_data, same as
        // load_project_from / undo apply_project does.
        self.wire_new_nodes();
        for cmd in self.graph.drain_engine_commands() {
            self.engine.send(cmd);
        }
        // The macro's nodes need their per-node data restored too (inner
        // subgraphs have data fields, etc.).
        self.send_load_data_recursive(&pf.nodes, &_indices, vec![]);
    }
}

/// The config of the Subgraph a macro is placed as.
fn macro_data(m: &Macro, path: &str, hash: Option<String>, definition: Option<u64>) -> serde_json::Value {
    let mut data = serde_json::json!({
        "name": m.name,
        "inputs": m.inputs,
        "outputs": m.outputs,
        "locked": true,
        "macro_description": m.description,
        "macro_path": path,
    });
    if let Some(h) = hash {
        data["macro_hash"] = h.into();
    }
    if let Some(d) = definition {
        data["definition"] = d.into();
    }
    data
}

/// Walk a `ProjectFile` (recursively into nested subgraphs) and rewrite
/// every node id + connection endpoint to a fresh id allocated via `alloc`.
/// Bridge sentinel ids (`u64::MAX` / `u64::MAX-1`) are left intact — they're
/// position-based, not identity-based.
fn remap_project_ids<F: FnMut() -> NodeId>(pf: &mut project::ProjectFile, mut alloc: F) {
    use std::collections::HashMap;
    use engine::nodes::meta::subgraph::{BRIDGE_IN_NODE_ID, BRIDGE_OUT_NODE_ID};

    fn is_bridge(id: u64) -> bool {
        id == BRIDGE_IN_NODE_ID.0 || id == BRIDGE_OUT_NODE_ID.0
    }

    fn walk<F: FnMut() -> NodeId>(pf: &mut project::ProjectFile, alloc: &mut F) {
        let mut map: HashMap<u64, u64> = HashMap::new();
        for n in &mut pf.nodes {
            if is_bridge(n.id) { continue; }
            let new = alloc().0;
            map.insert(n.id, new);
            n.id = new;
        }
        for c in &mut pf.connections {
            if let Some(&n) = map.get(&c.from_node) { c.from_node = n; }
            if let Some(&n) = map.get(&c.to_node) { c.to_node = n; }
        }
        for n in &mut pf.nodes {
            if let Some(inner) = n.inner_graph.as_mut() {
                walk(inner, alloc);
            }
        }
    }
    walk(pf, &mut alloc);
}
