use serde::{Deserialize, Serialize};
pub use super::mappings::{HandControl, Mapping, MappingLive};
pub use super::promoted::{PromotedKind, PromotedParam};
pub use super::snapshots::SnapshotSet;
use std::borrow::Cow;
use std::any::Any;
use std::sync::Arc;
use parking_lot::Mutex;

// ---------------------------------------------------------------------------
// IDs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PortId {
    pub node: NodeId,
    pub index: usize,
    pub dir: PortDir,
}

// ---------------------------------------------------------------------------
// Ports
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortDir {
    Input,
    Output,
}

/// Signal types, modeled after Bitwig's Grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortType {
    /// Bistate signal (yellow). >=0.5 = high, <0.5 = low.
    Logic,
    /// Unipolar 0..1 signal (purple). Values wrap into range.
    Phase,
    /// Generic untyped signal (red). Any range, any purpose.
    Untyped,
    /// Accepts any signal type (grey). Monitoring ports.
    Any,
    /// RGB color (3 floats: r, g, b in 0..1). Cyan.
    Color,
    /// Pan/Tilt position (2 floats: pan, tilt in 0..1). Green-blue.
    Position,
    /// A palette: a set of 4 colors (12 floats: 4 × RGB). Warm white.
    Palette,
    /// An 8-stop gradient (40 floats: 8 × (r, g, b, a, position)). Stops
    /// with alpha < 0 are treated as unused. Turquoise.
    Gradient,
}

/// Number of stops carried by `PortType::Gradient`. Each stop is 5 floats
/// (r, g, b, a, position), giving `GRADIENT_STOP_COUNT * 5` channels.
pub const GRADIENT_STOP_COUNT: usize = 8;
/// Floats per gradient stop (r, g, b, a, position).
pub const GRADIENT_STOP_FLOATS: usize = 5;

impl PortType {
    pub fn default_range(&self) -> (f32, f32) {
        match self {
            PortType::Logic => (0.0, 1.0),
            PortType::Phase => (0.0, 1.0),
            PortType::Untyped => (-1.0, 1.0),
            PortType::Any => (-1.0, 1.0),
            PortType::Color => (0.0, 1.0),
            PortType::Position => (0.0, 1.0),
            PortType::Palette => (0.0, 1.0),
            PortType::Gradient => (0.0, 1.0),
        }
    }

    /// Number of float components this port type carries.
    pub fn channel_count(&self) -> usize {
        match self {
            PortType::Color => 3,      // R, G, B
            PortType::Position => 2,   // Pan, Tilt
            PortType::Palette => 12,   // 4 × RGB
            PortType::Gradient => GRADIENT_STOP_COUNT * GRADIENT_STOP_FLOATS, // 8 × (r,g,b,a,pos)
            _ => 1,
        }
    }

    pub fn compatible_with(&self, other: &PortType) -> bool {
        if *self == PortType::Any || *other == PortType::Any {
            return true;
        }
        self == other
    }

    /// Whether a wire from a `self` output to a `dst` input is allowed. A
    /// plain color also feeds a gradient, as a gradient of that one color.
    pub fn can_feed(&self, dst: &PortType) -> bool {
        self.compatible_with(dst) || (*self == PortType::Color && *dst == PortType::Gradient)
    }
}

/// The most lanes a bus can have: the width of any wire and of any laned node.
pub const MAX_LANES: usize = 64;

/// Port definition — engine side (no color info).
#[derive(Debug, Clone)]
pub struct PortDef {
    pub name: String,
    pub port_type: PortType,
    /// How many values of `port_type` the port carries side by side. 1 for
    /// nearly every port; more only on a node's own bus ports (Bus Merge's
    /// output, the bus outputs of a controller). A laned node's ports stay at 1:
    /// the graph runs several copies of the node instead (`engine::lanes`).
    pub lanes: usize,
    /// A port of another kind than its neighbours of the same type (the bus
    /// next to the single outputs it gathers, a hardware node's `connected`):
    /// drawn with a gap around it, so it is not counted into their groups.
    pub apart: bool,
    /// The first port of a group the node knows of (a row of pads, the
    /// faders of a controller): a gap before it when the port above has its
    /// type, and the groups of eight are counted from it.
    pub leads: bool,
}

impl PortDef {
    pub fn new(name: impl Into<String>, port_type: PortType) -> Self {
        Self {
            name: name.into(),
            port_type,
            lanes: 1,
            apart: false,
            leads: false,
        }
    }

    pub fn leads(mut self, leads: bool) -> Self {
        self.leads = leads;
        self
    }

    pub fn apart(mut self) -> Self {
        self.apart = true;
        self
    }

    pub fn with_lanes(mut self, lanes: usize) -> Self {
        self.lanes = lanes.clamp(1, MAX_LANES);
        self
    }

    /// Floats the port occupies in a node's flat channel buffer: lane `k`
    /// starts at `k * port_type.channel_count()`.
    pub fn channels(&self) -> usize {
        self.lanes * self.port_type.channel_count()
    }
}

/// Compute the internal channel base index for a given logical port index.
/// Accounts for multi-channel ports (Color=3, Position=2) and bus ports.
pub fn port_base_index(ports: &[PortDef], logical_index: usize) -> usize {
    let mut base = 0;
    for (i, p) in ports.iter().enumerate() {
        if i == logical_index {
            return base;
        }
        base += p.channels();
    }
    base
}

/// Total number of internal float channels for a list of ports.
pub fn total_channels(ports: &[PortDef]) -> usize {
    ports.iter().map(PortDef::channels).sum()
}

// ---------------------------------------------------------------------------
// Connections
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Connection {
    pub from: PortId,
    pub to: PortId,
}

// ---------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------

/// Describes one editable parameter on a node.
#[derive(Debug, Clone)]
pub enum ParamDef {
    Float {
        name: Cow<'static, str>,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        unit: &'static str,
    },
    Int {
        name: Cow<'static, str>,
        value: i64,
        min: i64,
        max: i64,
    },
    Bool {
        name: Cow<'static, str>,
        value: bool,
    },
    Choice {
        name: Cow<'static, str>,
        value: usize,
        options: Vec<Cow<'static, str>>,
    },
}

impl ParamDef {
    /// The value to write to set this parameter to what this definition holds.
    pub fn as_value(&self) -> ParamValue {
        match self {
            ParamDef::Float { value, .. } => ParamValue::Float(*value),
            ParamDef::Int { value, .. } => ParamValue::Int(*value),
            ParamDef::Bool { value, .. } => ParamValue::Bool(*value),
            ParamDef::Choice { value, .. } => ParamValue::Choice(*value),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            ParamDef::Float { name, .. } => name,
            ParamDef::Int { name, .. } => name,
            ParamDef::Bool { name, .. } => name,
            ParamDef::Choice { name, .. } => name,
        }
    }
}

/// A value written back to a node parameter.
#[derive(Debug, Clone)]
pub enum ParamValue {
    Float(f32),
    Int(i64),
    Bool(bool),
    Choice(usize),
}

impl ParamValue {
    /// Coerce to f32 regardless of variant.
    pub fn as_f32(&self) -> f32 {
        match self {
            ParamValue::Float(v) => *v,
            ParamValue::Int(v) => *v as f32,
            ParamValue::Bool(v) => if *v { 1.0 } else { 0.0 },
            ParamValue::Choice(v) => *v as f32,
        }
    }

    /// Coerce to i64 regardless of variant.
    pub fn as_i64(&self) -> i64 {
        match self {
            ParamValue::Float(v) => *v as i64,
            ParamValue::Int(v) => *v,
            ParamValue::Bool(v) => if *v { 1 } else { 0 },
            ParamValue::Choice(v) => *v as i64,
        }
    }

    /// Coerce to usize regardless of variant.
    pub fn as_usize(&self) -> usize {
        match self {
            ParamValue::Float(v) => *v as usize,
            ParamValue::Int(v) => *v as usize,
            ParamValue::Bool(v) => if *v { 1 } else { 0 },
            ParamValue::Choice(v) => *v,
        }
    }
}

// ---------------------------------------------------------------------------
// Shared state between engine and UI per node
// ---------------------------------------------------------------------------

/// State shared between an engine ProcessNode and its UI NodeWidget.
/// The engine writes output/input values and display state.
/// The UI reads them and pushes parameter changes.
pub struct NodeSharedState {
    /// Current output port values (written by engine, read by UI).
    pub outputs: Vec<f32>,
    /// Current input port values (written by engine, read by UI).
    pub inputs: Vec<f32>,
    /// Per-logical-input-port connectedness (written by engine, read by UI).
    /// Indexed by `inputs()` vec index — true iff at least one wire ends at
    /// that port on this node. Used by the auto-inspector to hide params
    /// that a wire is driving, and by widgets that need to render differently
    /// when a port is wired.
    pub inputs_connected: Vec<bool>,
    /// When true, the engine skips this node's `process` each tick. Output
    /// values freeze at whatever they were last computed — downstream
    /// nodes therefore see a held signal rather than a sudden zero drop.
    /// Toggled from the node title bar; persisted with the project.
    pub disabled: bool,
    /// Current parameter definitions with values (written by engine, read by UI).
    pub current_params: Vec<ParamDef>,
    /// The parameters as the node was made, before anything was loaded or
    /// changed: what a double-click on a setting resets it to.
    pub default_params: Vec<ParamDef>,
    /// Custom display state (e.g. scope buffers, step sequencer values).
    pub display: Option<Box<dyn Any + Send>>,
    /// Parameter changes pushed by UI, consumed by engine each tick.
    pub pending_params: Vec<(usize, ParamValue)>,
    /// Serializable custom data for save/load (written by engine, read by UI for saving).
    pub save_data: Option<serde_json::Value>,
    /// Config pushed by widget for the engine to apply via load_data.
    /// Separate from save_data to avoid the engine overwriting its own config.
    pub pending_config: Option<serde_json::Value>,
    /// Params the user exposed as input ports, in port order. The UI owns
    /// this list; the engine receives changes through `pending_promoted`.
    pub promoted: Vec<PromotedParam>,
    /// What `promoted` looked like when the graph last rewired connections,
    /// so a change can be turned into a port remap.
    pub promoted_applied: Vec<PromotedParam>,
    pub pending_promoted: Option<Vec<PromotedParam>>,
    /// The node's snapshots (see `engine::snapshots`). UI-owned and saved with
    /// the node; changes reach the engine through `pending_snapshots`.
    pub snapshots: SnapshotSet,
    pub pending_snapshots: Option<SnapshotSet>,
    /// A click in the list: position of the snapshot to recall.
    pub pending_recall: Option<usize>,
    /// Written by the engine: the snapshot in effect, and whether a fade runs.
    pub snapshot_active: Option<u64>,
    pub snapshot_fading: bool,
    pub snapshot_progress: f32,
    /// Param names the node refuses to have promoted (written by the engine).
    pub non_promotable: &'static [&'static str],
    /// What drives this node's settings and controls: keys, controller inputs,
    /// DMX channels (`engine::mappings`). UI-owned and saved with the node;
    /// changes reach the engine through `pending_mappings`. Not copied by
    /// duplicate, paste or macros, and per instance in a linked subgraph.
    pub mappings: Vec<Mapping>,
    pub pending_mappings: Option<Vec<Mapping>>,
    /// Written by the engine: what each mapping's source and target are doing.
    pub mapping_live: Vec<MappingLive>,
    /// Written by the engine: what the mouse does on this node, by name, for
    /// the targets a mapping can have besides the settings.
    pub hand_controls: Vec<HandControl>,
    /// Written by the engine with `hand_controls`: where each one stands, 0..1
    /// (`ProcessNode::hand_value`), for the web Desk.
    pub hand_values: Vec<f32>,
    /// What a remote hand (the web Desk) did to the controls, by name and in
    /// order, for the engine to apply with `set_hand_control` where it takes
    /// the other pending things. A press and its release are two entries, so
    /// both arrive even when they fall into one tick.
    pub pending_hand: Vec<(String, f32)>,
    /// Show only the ports that have a wire (plus the variadic "+" ports).
    /// UI-owned and saved with the project; the engine never reads it.
    pub hide_unused_ports: bool,
    /// Shown on the front panel of the subgraph this node sits in. UI-owned
    /// and saved with the project; the engine never reads it.
    pub panel: Option<PanelItem>,
    /// Where the node (and its snapshot row) sits on the Desk. UI-owned and
    /// saved with the project; the engine never reads it. Per node, and per
    /// instance inside a linked subgraph (`linked.rs`).
    pub desk: Option<DeskItem>,
    /// The node's identity inside a linked subgraph definition: equal in every
    /// instance for "the same" node (`linked.rs`). UI-owned and saved with
    /// the project; the engine never reads it.
    pub def_node: Option<u64>,
    /// Which ports are hidden right now, by port index; empty when none are.
    /// Kept up to date by the graph each frame.
    pub hidden_inputs: Vec<bool>,
    pub hidden_outputs: Vec<bool>,
    /// Which copy of a laned node the mirror shows: its ports, settings and
    /// display come from that lane. UI-owned; the engine clamps it.
    pub view_lane: usize,
    /// How many lanes the node runs at, as the engine has it (written by the
    /// engine), so the UI can keep `view_lane` inside it.
    pub lanes: usize,
}

impl NodeSharedState {
    pub fn new(num_inputs: usize, num_outputs: usize) -> Self {
        Self {
            outputs: vec![0.0; num_outputs],
            inputs: vec![0.0; num_inputs],
            inputs_connected: Vec::new(),
            disabled: false,
            current_params: Vec::new(),
            default_params: Vec::new(),
            display: None,
            pending_params: Vec::new(),
            save_data: None,
            pending_config: None,
            promoted: Vec::new(),
            promoted_applied: Vec::new(),
            pending_promoted: None,
            snapshots: SnapshotSet::default(),
            pending_snapshots: None,
            pending_recall: None,
            snapshot_active: None,
            snapshot_fading: false,
            snapshot_progress: 1.0,
            non_promotable: &[],
            mappings: Vec::new(),
            pending_mappings: None,
            mapping_live: Vec::new(),
            hand_controls: Vec::new(),
            hand_values: Vec::new(),
            pending_hand: Vec::new(),
            hide_unused_ports: false,
            panel: None,
            desk: None,
            def_node: None,
            hidden_inputs: Vec::new(),
            hidden_outputs: Vec::new(),
            view_lane: 0,
            lanes: 1,
        }
    }
}

/// What a node inside a subgraph puts on the subgraph's front panel (see
/// `widgets/nodes/panel.rs`). Lives on the node, not in the Subgraph, so it
/// survives the id remapping of duplicate and macro instantiation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PanelItem {
    /// Position among the panel's items. `PANEL_LAST` means "just added":
    /// the graph numbers the items 0.. in order each frame.
    pub order: u32,
    /// The whole node is drawn on the panel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// Single settings of the node, by param name, drawn on the panel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
}

pub const PANEL_LAST: u32 = u32::MAX;

/// A rectangle on a page of the Desk (`widgets/nodes/desk.rs`). The page is
/// named by its stable id, so reordering or deleting pages repoints nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeskRect {
    pub page: u64,
    pub pos: [f32; 2],
    pub size: [f32; 2],
}

impl DeskRect {
    /// "Put this on the Desk": the page, place and size are chosen by the
    /// graph on its next frame (the current page, the first free spot, the
    /// node's own size), so the inspector and the menus need no geometry.
    pub const UNPLACED: DeskRect = DeskRect { page: 0, pos: [0.0, 0.0], size: [0.0, 0.0] };

    pub fn is_unplaced(&self) -> bool {
        self.size == [0.0, 0.0]
    }
}

/// What a node puts on the Desk: itself, its snapshot list, single settings
/// of it, or any of these. Lives on the node, so it follows the node between
/// levels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeskItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<DeskRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshots: Option<DeskRect>,
    /// Single settings of the node, by param name, each its own item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<(String, DeskRect)>,
}

impl DeskItem {
    pub fn is_empty(&self) -> bool {
        self.node.is_none() && self.snapshots.is_none() && self.params.is_empty()
    }

    /// Put one setting on the Desk (unplaced, the graph gives it a place), or
    /// take it off.
    pub fn set_param(slot: &mut Option<DeskItem>, name: &str, on: bool) {
        Self::edit(slot, |d| {
            d.params.retain(|(p, _)| p != name);
            if on {
                d.params.push((name.to_string(), DeskRect::UNPLACED));
            }
        });
    }

    /// `slot` with `f` applied, and an item that holds nothing dropped.
    pub fn edit(slot: &mut Option<DeskItem>, f: impl FnOnce(&mut DeskItem)) {
        let mut item = slot.take().unwrap_or_default();
        f(&mut item);
        *slot = (!item.is_empty()).then_some(item);
    }
}

impl PanelItem {
    /// Put the whole node on the panel, or take it off (single settings stay).
    pub fn set_whole(slot: &mut Option<PanelItem>, on: bool) {
        let mut item = slot.take().unwrap_or(PanelItem { order: PANEL_LAST, whole: false, params: Vec::new() });
        item.whole = on;
        *slot = (!item.is_empty()).then_some(item);
    }

    /// Put one setting on the panel, or take it off.
    pub fn set_param(slot: &mut Option<PanelItem>, name: &str, on: bool) {
        let mut item = slot.take().unwrap_or(PanelItem { order: PANEL_LAST, whole: false, params: Vec::new() });
        item.params.retain(|p| p != name);
        if on {
            item.params.push(name.to_string());
        }
        *slot = (!item.is_empty()).then_some(item);
    }

    pub fn is_empty(&self) -> bool {
        !self.whole && self.params.is_empty()
    }
}

pub type SharedState = Arc<Mutex<NodeSharedState>>;

pub fn new_shared_state(num_inputs: usize, num_outputs: usize) -> SharedState {
    Arc::new(Mutex::new(NodeSharedState::new(num_inputs, num_outputs)))
}

// ---------------------------------------------------------------------------
// Engine commands (sent from UI to engine via ring buffer)
// ---------------------------------------------------------------------------

/// Commands sent from the UI thread to the engine thread.
pub enum EngineCommand {
    AddNode {
        node: Box<dyn ProcessNode>,
        shared: SharedState,
    },
    RemoveNode(NodeId),
    AddConnection(Connection),
    RemoveConnectionTo(PortId),
    /// Notify engine of a connection for on_connect/on_disconnect callbacks.
    NotifyConnect {
        node_id: NodeId,
        input_port: usize,
        source_type: PortType,
    },
    NotifyDisconnect {
        node_id: NodeId,
        input_port: usize,
    },
    LoadData {
        node_id: NodeId,
        data: serde_json::Value,
    },
    RemoveAllNodes,
    /// Set DMX output interfaces (id, output).
    SetInterfaces(Vec<(u32, Box<dyn crate::interfaces::DmxOutput>)>),
    /// Command targeting a subgraph's inner graph.
    SubgraphInnerCommand {
        /// Path from root to the target subgraph (supports nested subgraphs).
        subgraph_path: Vec<NodeId>,
        command: Box<SubgraphInnerCmd>,
    },
    /// Run the node as `extra.len() + 1` lanes. `extra` are freshly made nodes
    /// of the same type (the engine does not construct nodes); the engine keeps
    /// the copies it already has and starts new ones as copies of lane 0.
    SetLanes {
        node_id: NodeId,
        extra: Vec<Box<dyn ProcessNode>>,
    },
}

/// Commands for a subgraph's inner graph (routed via SubgraphInnerCommand).
pub enum SubgraphInnerCmd {
    AddNode {
        node: Box<dyn ProcessNode>,
        shared: SharedState,
    },
    RemoveNode(NodeId),
    AddConnection(Connection),
    RemoveConnectionTo(PortId),
    LoadData {
        node_id: NodeId,
        data: serde_json::Value,
    },
    NotifyConnect {
        node_id: NodeId,
        input_port: usize,
        source_type: PortType,
    },
    NotifyDisconnect {
        node_id: NodeId,
        input_port: usize,
    },
    SetLanes {
        node_id: NodeId,
        extra: Vec<Box<dyn ProcessNode>>,
    },
}

// ---------------------------------------------------------------------------
// ProcessNode trait
// ---------------------------------------------------------------------------

/// Trait for the engine-side processing of a node. Runs on the engine thread.
pub trait ProcessNode: Send {
    fn node_id(&self) -> NodeId;
    fn type_name(&self) -> &'static str;
    fn inputs(&self) -> &[PortDef];
    fn outputs(&self) -> &[PortDef];

    /// Called once per engine tick (~1kHz).
    fn process(&mut self);

    fn read_output(&self, _port_index: usize) -> f32 { 0.0 }
    fn read_input(&self, _port_index: usize) -> f32 { 0.0 }
    fn write_input(&mut self, _port_index: usize, _value: f32) {}

    /// Called by the engine at the start of each tick, before `process()`.
    /// `connected` is indexed by `inputs()` logical port index — `true`
    /// when at least one wire ends at that port on this node. Nodes that
    /// use the "input-overrides-param" pattern store this to decide
    /// whether to use the wired value or the param each tick.
    fn set_input_connections(&mut self, _connected: &[bool]) {}

    fn on_connect(&mut self, _input_port: usize, _source_type: PortType) {}
    fn on_disconnect(&mut self, _input_port: usize) {}

    fn params(&self) -> Vec<ParamDef> { vec![] }
    fn set_param(&mut self, _index: usize, _value: ParamValue) {}

    /// Params, by name, that must not be turned into inputs: ones whose value
    /// reshapes the node's ports or buffers, and ones already served by a
    /// native input port.
    fn non_promotable_params(&self) -> &'static [&'static str] { &[] }

    /// How many lanes the graph may run this node at. A node that gets a bus
    /// on a plain input is run as that many copies (`engine::lanes`); one that
    /// makes no sense as copies (hardware, effects, subgraphs, controls, the
    /// bus tools) says 1 and a bus into it is refused. The UI reads the same
    /// answer, through the registry, so the two cannot disagree.
    fn max_lanes(&self) -> usize { MAX_LANES }

    /// True for a node that changes its own ports inside `process()` (a
    /// Portal Receive follows its Send, lanes included). The routing plan
    /// then watches the node's channel totals each tick, which it otherwise
    /// only compares as port counts.
    fn reshapes_itself(&self) -> bool { false }

    /// Top-level keys of `save_data` that hold what the node is doing right
    /// now (a count, a latched state, a held value) rather than how it is set
    /// up. In a linked subgraph these belong to each instance; every other key
    /// follows the definition. A control's value (a fader's position, a
    /// button's latch) is the user's setting, not running state: it follows the
    /// definition unless the control is on the front panel.
    fn running_state_keys(&self) -> &'static [&'static str] { &[] }

    /// Float params, by name, whose input port passes any value through
    /// instead of clamping it to the slider's range: the slider is for the
    /// hand, a wire may carry a BPM or a DMX value. The node must cope with
    /// whatever arrives.
    fn unclamped_input_params(&self) -> &'static [&'static str] { &[] }

    /// What the mouse does on this node besides setting its params: a fader's
    /// value, a button's press. Names are the saved address of a mapping, so a
    /// resized group keeps "fader 3". Empty for nodes that are not controls.
    fn hand_controls(&self) -> Vec<HandControl> { Vec::new() }
    /// Where hand control `index` stands, 0..1 (what a Pickup mapping waits to cross).
    fn hand_value(&self, _index: usize) -> f32 { 0.0 }
    /// Do to hand control `index` exactly what the mouse would: a `Level` goes
    /// to `value` (0..1) as a drag does, a `Press` goes down at 0.5 and up
    /// again below it, and the node's own settings decide what that does. Where
    /// the mouse would not react (an input drives the control and no override
    /// is allowed) nothing happens.
    fn set_hand_control(&mut self, _index: usize, _value: f32) {}

    fn save_data(&self) -> Option<serde_json::Value> { None }
    fn load_data(&mut self, _data: &serde_json::Value) {}

    fn update_display(&self, _shared: &mut NodeSharedState) {}

    /// `None` for nodes that cannot be reached by type, so a path that names
    /// the wrong kind of node is ignored instead of panicking the engine.
    fn as_any_mut(&mut self) -> Option<&mut dyn Any> { None }
    /// Default returns a placeholder that downcasts to nothing — nodes that
    /// want to be introspected (e.g. for in-subgraph display) override this
    /// to return `self`.
    fn as_any(&self) -> &dyn Any {
        static EMPTY: () = ();
        &EMPTY
    }
}
