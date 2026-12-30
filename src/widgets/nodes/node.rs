use std::any::Any;

use egui::{Pos2, Rect, Ui, Vec2};

use crate::engine::types::{NodeId, ParamDef, ParamValue, PortDef, PortDir, PromotedKind, PromotedParam, SharedState};

use super::types::UiPortDef;

/// The text field for a node's own name in its inspector. Its id is fixed:
/// the inspector shows a heading above while the name is not empty, so the
/// first letter typed (or the last one deleted) would renumber an automatic
/// id and the field would lose the focus.
pub fn name_edit(ui: &mut Ui, node: NodeId, name: &mut String) -> egui::Response {
    ui.add(egui::TextEdit::singleline(name).id(egui::Id::new(("node_name", node.0))))
}

/// The saved value of a param as an index, for widgets whose ports follow a
/// choice or a count.
/// How a count of copies reads on a node: "x16". The Subgraph widget (instances
/// of a linked definition) and the node header (lanes of a bus) both use it.
pub fn count_badge(n: usize) -> String {
    format!("x{n}")
}

pub fn param_usize(params: &[(usize, ParamValue)], index: usize) -> Option<usize> {
    params.iter().find(|(i, _)| *i == index).map(|(_, v)| v.as_usize())
}

/// The mirrored value of the choice at `index`, for widgets that follow a
/// setting (`NodeWidget::follow_params`). None until the engine has mirrored it.
pub fn current_choice(shared: &SharedState, index: usize) -> Option<usize> {
    match shared.lock().current_params.get(index) {
        Some(ParamDef::Choice { value, .. }) => Some(*value),
        _ => None,
    }
}

/// Runs `f` on the engine's display data of type `T`, if the engine has
/// published one yet. The lock is held only while `f` runs.
pub fn with_display<T: 'static, R>(shared: &SharedState, f: impl FnOnce(&T) -> R) -> Option<R> {
    let shared = shared.lock();
    shared.display.as_ref().and_then(|d| d.downcast_ref::<T>()).map(f)
}

/// The four identity methods of a widget that keeps its node id in `id` and its
/// shared state in `shared`: `node_identity!("Gain")`, or, when the type name
/// follows a setting, `node_identity!(by |w| w.op.label())`.
macro_rules! node_identity {
    ($name:literal) => {
        fn node_id(&self) -> $crate::engine::types::NodeId { self.id }
        fn type_name(&self) -> &'static str { $name }
        fn shared_state(&self) -> &$crate::engine::types::SharedState { &self.shared }
        fn as_any_mut(&mut self) -> &mut dyn ::std::any::Any { self }
    };
    (by $name:expr) => {
        fn node_id(&self) -> $crate::engine::types::NodeId { self.id }
        fn type_name(&self) -> &'static str {
            let name: fn(&Self) -> &'static str = $name;
            name(self)
        }
        fn shared_state(&self) -> &$crate::engine::types::SharedState { &self.shared }
        fn as_any_mut(&mut self) -> &mut dyn ::std::any::Any { self }
    };
}
pub(crate) use node_identity;

/// The nodes whose ports are as wide as a bus that arrives somewhere else: a
/// port that takes a bus (`Takes`) is as wide as the wire into it, a port
/// that hands one on (`Gives`) as wide as the port it is the other end of.
/// The graph derives both across levels (`graph/bus.rs`); nothing is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusEnd {
    None,
    /// Inputs take the wire's width, outputs give what the inner level hands out.
    Subgraph,
    /// Gives the widths of the Subgraph's inputs, inside.
    GraphInput,
    /// Takes the widths of the wires inside; the Subgraph's outputs are these.
    GraphOutput,
    /// Inputs take the wire's width.
    PortalSend,
    /// Outputs give the width of the Send's inputs of the same name.
    PortalReceive,
}

/// An effect as its stack lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct StackMember {
    pub node_id: NodeId,
    pub label: String,
    pub kind: &'static str,
    /// The node type ("Ripple Burst", "Effect Stack"), shown next to a name the user gave.
    pub type_name: &'static str,
}

/// A node that another is linked to by name (a Portal Send and its Receives,
/// an effect and where it is sent), with where it is, for a jump.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedNode {
    pub node_id: NodeId,
    /// "LaunchPad / Sequence / Send": the subgraphs it sits in, then its title.
    pub path: String,
}

/// What a widget keeps to offer jumps to the nodes it is linked to: the list
/// the graph hands over every frame and the node the user asked to go to.
#[derive(Default)]
pub struct LinkJump {
    peers: Vec<LinkedNode>,
    jump: Option<NodeId>,
}

impl LinkJump {
    pub fn set_peers(&mut self, peers: Vec<LinkedNode>) {
        self.peers = peers;
    }

    pub fn request(&mut self, node: NodeId) {
        self.jump = Some(node);
    }

    pub fn take(&mut self) -> Option<NodeId> {
        self.jump.take()
    }

    /// One click-to-jump row per linked node, under `heading`.
    pub fn show(&mut self, ui: &mut Ui, heading: &str) {
        if self.peers.is_empty() {
            return;
        }
        ui.add_space(4.0);
        crate::widgets::setup_ui::section(ui, heading);
        for peer in &self.peers {
            let text = format!("{} {}", egui_phosphor::regular::ARROW_SQUARE_OUT, peer.path);
            if ui.add(egui::Button::new(text).truncate()).on_hover_text("Go to this node").clicked() {
                self.jump = Some(peer.node_id);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Zoom: style scaling and level of detail
// ---------------------------------------------------------------------------

/// The ui style a node's content is drawn with: everything that sizes a stock
/// egui widget scaled by `zoom`, so DragValues, buttons, combos and labels
/// shrink and grow with the canvas like the nodes do, and text that does not
/// fit is cut off instead of wrapping into a second line that would spill out
/// of the node. The graph applies it to every node's content ui; panel cells
/// and the Desk draw at zoom 1 through the same function.
pub fn zoomed_style(base: &egui::Style, zoom: f32) -> std::sync::Arc<egui::Style> {
    let mut style = base.clone();
    style.wrap_mode = Some(egui::TextWrapMode::Truncate);
    for font_id in style.text_styles.values_mut() {
        font_id.size *= zoom;
    }
    let sp = &mut style.spacing;
    sp.item_spacing *= zoom;
    sp.button_padding *= zoom;
    sp.interact_size *= zoom;
    sp.icon_width *= zoom;
    sp.icon_width_inner *= zoom;
    sp.icon_spacing *= zoom;
    sp.slider_width *= zoom;
    sp.slider_rail_height *= zoom;
    sp.combo_width *= zoom;
    sp.combo_height *= zoom;
    sp.text_edit_width *= zoom;
    sp.indent *= zoom;
    sp.menu_margin *= zoom;
    std::sync::Arc::new(style)
}

/// How much a widget shows at the canvas zoom it is drawn at. Text under about
/// 6 px on screen is noise and a control under about 8 px cannot be hit, so:
/// below `REDUCED_BELOW` only the picture that tells the state from afar
/// (`Minimal`), below `FULL_FROM` the main control without captions, read-outs
/// and small controls (`Reduced`), from there on everything. Front-panel cells
/// and the Desk draw at zoom 1 and are always `Full`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    Minimal,
    Reduced,
    Full,
}

impl Detail {
    pub const REDUCED_BELOW: f32 = 0.3;
    pub const FULL_FROM: f32 = 0.55;

    pub fn of(zoom: f32) -> Self {
        if zoom < Self::REDUCED_BELOW {
            Detail::Minimal
        } else if zoom < Self::FULL_FROM {
            Detail::Reduced
        } else {
            Detail::Full
        }
    }
}

// ---------------------------------------------------------------------------
// NodeWidget trait (UI-only)
// ---------------------------------------------------------------------------

/// Trait for the UI side of a node. Handles rendering only.
/// Processing logic lives in the engine's ProcessNode.
pub trait NodeWidget: Any {
    fn node_id(&self) -> NodeId;
    fn type_name(&self) -> &'static str;
    /// User-assigned label for this specific instance. Default: empty,
    /// meaning "no custom title set — fall back to the type name wherever
    /// a display label is needed". Nodes with a name/label field should
    /// return that field's current value; empty string signals "unset".
    fn title(&self) -> &str { "" }

    /// What to render in the canvas title bar and breadcrumbs: the user's
    /// title if they've set one, otherwise the node type. Not meant to be
    /// overridden by individual widgets.
    fn display_title(&self) -> &str {
        let t = self.title();
        if t.is_empty() { self.type_name() } else { t }
    }

    /// Put the widget into the state a saved node had, from the node's
    /// `save_data` and its saved params. Called right after the widget is
    /// created from saved state (load, paste, move into a subgraph, macro),
    /// before saved wires are attached and before the first
    /// `cleanup_stale_connections`: a widget whose ports depend on its own
    /// state (columns, entries, slot count, ...) must have them by then, or
    /// the wires on those ports are dropped. Widgets whose ports are fixed
    /// keep the empty default.
    fn restore_from_save(
        &mut self,
        _data: Option<&serde_json::Value>,
        _params: &[(usize, ParamValue)],
    ) {
    }

    /// Called every frame for every node. A widget whose identity is one of
    /// its settings (the operation of Add/Sub/Mul/Div, say) follows the
    /// setting here, so its type name and title are those of the sibling the
    /// user switched it to. Keep it cheap: most widgets do nothing.
    fn follow_params(&mut self) {}

    /// UI port definitions (may include fill colors for display).
    fn ui_inputs(&self) -> Vec<UiPortDef>;
    fn ui_outputs(&self) -> Vec<UiPortDef>;

    /// Draw the custom content area inside the node body.
    /// `zoom` is the current canvas zoom level for scaling text/UI elements.
    fn show_content(&mut self, ui: &mut Ui, zoom: f32);

    fn min_width(&self) -> f32 { 140.0 }
    fn min_content_height(&self) -> f32 { 0.0 }
    fn resizable(&self) -> bool { false }

    /// Optional accent colour. When set, the node's title bar is tinted
    /// with a darkened mix of this colour (white title text stays readable)
    /// and its border uses the colour at full saturation. Useful for
    /// making special node kinds (subgraphs, portals) stand out against
    /// the default gray chrome.
    fn accent_color(&self) -> Option<egui::Color32> { None }

    /// Optional icon glyph rendered in the title bar before the node's
    /// title text. Typically an `egui_phosphor::regular::*` constant. Used
    /// by special node kinds (portals, macros) to add a visual hook that
    /// distinguishes them at a glance from generic nodes.
    fn accent_icon(&self) -> Option<&'static str> { None }

    /// Nodes that belong to a "linked set" (portals with the same name,
    /// effects and the stack they belong to) return the key that identifies
    /// the set. When the user selects a node with a link key, the graph
    /// renderer draws a matching outline around every other node sharing the
    /// same key, so you can see the "wireless" peers at a glance. Default:
    /// not part of any linked set.
    fn link_key(&self) -> Option<String> { None }

    /// An Effect Stack or an Output returns the name others are sent to it by.
    fn stack_name(&self) -> Option<String> { None }

    /// An effect or a stack returns the name of the stack or output it is
    /// sent to, if any.
    fn linked_stack(&self) -> Option<String> { None }

    /// Some for an Output, with the ids of the fixtures it writes (none while
    /// nothing is picked, and for a network output).
    fn output_fixtures(&self) -> Option<Vec<u32>> { None }

    /// Told to a stack or an output whether another one has its name.
    fn set_name_clash(&mut self, _clash: bool) {}

    /// Told to an Output which other outputs write some of its fixtures.
    fn set_also_written_by(&mut self, _others: Vec<String>) {}

    /// Set when the user removes a port from the middle of a node's list: the
    /// side and index of the port that went, once. The graph then moves the
    /// wires on the ports after it, which have shifted down.
    fn take_removed_port(&mut self) -> Option<(PortDir, usize)> { None }

    /// Called on a stack whose "send to" would make a loop; it lets go of its parent.
    fn break_stack_link(&mut self) {}

    /// Called when the node is created from a port's right-click menu, with
    /// that port's name, so a control can be labelled after what it drives.
    fn set_name(&mut self, _name: &str) {}

    /// What a constant feeding this node's input `port` should start at, so
    /// it changes nothing until the user edits it: 1 for a multiplier, 0
    /// for most others.
    fn neutral_input_value(&self, _port: usize) -> f32 { 0.0 }

    /// Called on a constant created from a port's right-click menu.
    fn set_initial_value(&mut self, _value: f32) {}

    /// "Loop" or "Burst" for an effect, shown in its stack's list.
    fn effect_kind(&self) -> &'static str { "" }

    /// A stack that was renamed since the last call returns (old, new), so
    /// the graph can move its effects over to the new name.
    fn take_stack_rename(&mut self) -> Option<(String, String)> { None }

    /// What is sent to `from` follows it to its new name.
    fn rename_linked_stack(&mut self, _from: &str, _to: &str) {}

    /// Called every frame on a stack or output with what is currently sent to it.
    fn set_stack_members(&mut self, _members: Vec<StackMember>) {}

    /// Told every frame, for the one selected node, which nodes it is linked to
    /// by name (see `LinkJump`), wherever they are in the graph.
    fn set_link_peers(&mut self, _peers: Vec<LinkedNode>) {}

    /// The node the user asked to jump to from the inspector or the node, once.
    fn take_jump(&mut self) -> Option<NodeId> { None }

    /// The node's save data as the widget holds it, for a widget that owns
    /// its configuration. The engine's copy (`save_data`) trails by a few
    /// ticks, which would show a link made a moment ago as missing.
    fn live_data(&self) -> Option<serde_json::Value> { None }

    /// Told every frame how many subgraphs share this one's definition
    /// (1 for a plain subgraph).
    fn set_instance_count(&mut self, _count: usize) {}

    /// How the node uses its rectangle. Most nodes keep the standard layout
    /// (title bar with an enable switch, ports below, a padded body); a
    /// control that is the whole point of its node, like a button or a fader,
    /// uses `NodeLayout::compact()` instead.
    fn layout(&self) -> NodeLayout { NodeLayout::STANDARD }

    /// True when the body is a control the user sets by hand or a display
    /// made to be looked at: only such a node is offered as a whole on the
    /// Desk or on a subgraph's front panel (an empty box there is no use).
    /// A body that only echoes a value as a convenience says false. The
    /// single settings of any node can still be pinned.
    fn shows_on_surfaces(&self) -> bool { false }

    /// Told by a front-panel cell or a Desk item, around `show_content`, that
    /// the widget is drawn there and not on the canvas. For the few that want
    /// another picture on a surface than on the canvas.
    fn set_surface(&mut self, _on: bool) {}

    /// The size of the node's content with no ports and no canvas chrome
    /// around it: what a front-panel cell or a Desk item gets when it is first
    /// made, in unzoomed pixels. By default the room the widget asks for
    /// (`min_width`, `min_content_height`) under the layout's title strip; a
    /// widget whose content is not what those say overrides it.
    fn surface_size(&self) -> Vec2 {
        let l = self.layout();
        Vec2::new(
            self.min_width() + l.gutter_left + l.gutter_right,
            l.title_h + self.min_content_height() + l.bottom_pad,
        )
    }

    /// Short human-readable description of what this node does.
    /// Shown in the inspector and as a tooltip in the context menu.
    fn description(&self) -> &'static str { "" }

    /// Show extra info/visuals in the inspector (e.g. scope waveform).
    fn show_inspector(&mut self, _ui: &mut Ui) {}

    /// Called by the UI when an INPUT connection is made/broken
    /// (for updating port colors and auto-detecting node mode).
    fn on_ui_connect(&mut self, _input_port: usize, _source_type: crate::engine::types::PortType) {}
    fn on_ui_disconnect(&mut self, _input_port: usize) {}

    /// Called by the UI when an OUTPUT connection is made/broken.
    /// Enables auto-detection on the output side as well.
    fn on_ui_output_connect(&mut self, _output_port: usize, _dest_type: crate::engine::types::PortType) {}
    fn on_ui_output_disconnect(&mut self, _output_port: usize) {}

    /// Access the shared state for reading port values and pushing param changes.
    fn shared_state(&self) -> &SharedState;

    /// Transient highlight intensity (0..=1) for output port `port_idx`.
    /// Used to visually flash the corresponding port when a UI element
    /// (button in a group, fader cell) is interacted with. Default: no highlight.
    fn output_highlight(&self, _port_idx: usize, _now: f64) -> f32 { 0.0 }

    /// Same as `output_highlight` but for input ports.
    fn input_highlight(&self, _port_idx: usize, _now: f64) -> f32 { 0.0 }

    /// When true, the inspector skips the default Inputs/Outputs section.
    /// Use when the widget renders its own per-port summary in `show_inspector`.
    fn inspector_hides_default_ports(&self) -> bool { false }

    /// When true, the canvas renderer draws each port's name next to its
    /// port dot (labels auto-truncate with ellipsis if they don't fit, and
    /// are skipped entirely if nothing can fit). Meant for nodes that
    /// render nothing in their content area (Portal, Graph Input/Output)
    /// — otherwise the label would overlap the widget's own UI. Default: off.
    fn show_port_labels(&self) -> bool { false }

    /// Param indices that do not apply right now (another mode, a switch that
    /// is off) and are left out of the auto-inspector. A param a wire drives
    /// is not hidden: it is promoted, and the inspector shows it locked.
    /// Default: nothing is hidden.
    fn hidden_param_indices(&self) -> Vec<usize> { Vec::new() }

    /// Params a node of this type is created with already exposed as inputs,
    /// in port order, with the kind each carries (it must be the kind of the
    /// param). Applied when the user adds the node, not when one is loaded or
    /// pasted, where the saved list rules. The user can switch them off in the
    /// inspector like any other promoted param.
    fn default_promoted(&self) -> &'static [(&'static str, PromotedKind)] { &[] }

    /// True for a node whose own bus input takes whatever width its wire has
    /// (Bus Split, Bus Pick). The graph tells it the width with `follow_bus`.
    fn follows_bus(&self) -> bool { false }
    fn follow_bus(&mut self, _width: usize) {}

    /// Where a node's port widths come from when they are a wire's on another
    /// level or at another node (see `BusEnd`).
    fn bus_end(&self) -> BusEnd { BusEnd::None }
    /// The graph hands such a node the widths it derived, one per input and
    /// per output port; the node uses the side it is driven on and tells its
    /// engine half when they changed.
    fn set_bus_lanes(&mut self, _inputs: &[usize], _outputs: &[usize]) {}

    /// How the inspector and a promoted port show a param: an optional group
    /// heading it is listed under, and its label. Params are keyed by name,
    /// so a node whose names are internal can present them differently here.
    fn param_display(&self, name: &str) -> (Option<String>, String) {
        (None, name.to_string())
    }

    fn as_any_mut(&mut self) -> &mut dyn Any;
}

// Convenience methods that delegate to shared state.
impl dyn NodeWidget {
    /// Which of the ports on this side are hidden, by port index.
    pub fn hidden_ports(&self, dir: PortDir) -> Vec<bool> {
        let shared = self.shared_state().lock();
        match dir {
            PortDir::Input => shared.hidden_inputs.clone(),
            PortDir::Output => shared.hidden_outputs.clone(),
        }
    }

    pub fn is_port_hidden(&self, dir: PortDir, index: usize) -> bool {
        let shared = self.shared_state().lock();
        let list = match dir {
            PortDir::Input => &shared.hidden_inputs,
            PortDir::Output => &shared.hidden_outputs,
        };
        list.get(index).copied().unwrap_or(false)
    }

    /// Where port `index` is when the node is drawn in `rect`.
    pub fn port_pos(&self, rect: Rect, dir: PortDir, index: usize, zoom: f32) -> Pos2 {
        let ports = match dir {
            PortDir::Input => self.ui_inputs_full(),
            PortDir::Output => self.ui_outputs(),
        };
        port_pos_in(rect, &self.layout(), dir, &PortSlot::of(&ports), &self.hidden_ports(dir), index, zoom)
    }

    /// Starts the promoted list with `default_promoted`. Only for a node the
    /// user has just made: the list is UI-owned and a loaded or pasted node
    /// brings its own, and the engine hears of it with the new node.
    pub fn apply_default_promoted(&self) {
        let defaults = self.default_promoted();
        if defaults.is_empty() {
            return;
        }
        let list: Vec<PromotedParam> = defaults
            .iter()
            .map(|(name, kind)| PromotedParam { name: name.to_string(), kind: *kind })
            .collect();
        let mut shared = self.shared_state().lock();
        shared.promoted_applied = list.clone();
        shared.promoted = list;
    }

    /// The widget's own inputs followed by one port per promoted param. The
    /// graph must use this, not `ui_inputs`, wherever it deals with ports.
    pub fn ui_inputs_full(&self) -> Vec<UiPortDef> {
        let mut ports = self.ui_inputs();
        let shared = self.shared_state().lock();
        ports.extend(shared.promoted.iter().map(|p| {
            let (group, label) = self.param_display(&p.name);
            let name = match group {
                Some(g) => format!("{g}: {label}"),
                None => p.name.clone(),
            };
            UiPortDef::from_def(&PortDef::new(name, p.kind.port_type()))
        }));
        ports
    }
}

// ---------------------------------------------------------------------------
// NodeState (UI-only: position, size)
// ---------------------------------------------------------------------------

pub struct NodeState {
    pub id: NodeId,
    pub pos: Pos2,
    pub size_override: Option<egui::Vec2>,
}

impl NodeState {
    pub fn new(id: NodeId, pos: Pos2) -> Self {
        Self {
            id,
            pos,
            size_override: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Layout constants and helpers
// ---------------------------------------------------------------------------

pub const NODE_TITLE_HEIGHT: f32 = 24.0;
pub const PORT_RADIUS: f32 = 6.0;
pub const PORT_SPACING: f32 = 22.0;
pub const PORT_START_Y: f32 = NODE_TITLE_HEIGHT + 14.0;
pub const NODE_PADDING: f32 = 8.0;
const COMPACT_TITLE_HEIGHT: f32 = 14.0;

/// How a node uses its rectangle, in unzoomed pixels. The canvas asks the
/// node for this wherever it needs a size, a port position or a hit area, so a
/// node can change its shape without the canvas special-casing it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeLayout {
    /// Height of the title bar, which is also the handle for moving the node.
    pub title_h: f32,
    /// Distance from the top of the node to the top of the widget's area.
    pub content_top: f32,
    /// Distance from the top of the node to the first port.
    pub port_start_y: f32,
    /// Space left under the content.
    pub bottom_pad: f32,
    /// Space left to either side of the content.
    pub side_inset: f32,
    /// Show the switch that disables the node.
    pub toggle: bool,
    /// No body fill, shadow or border of its own: the widget is the node.
    /// Selection and links still outline it.
    pub bare: bool,
    /// A lone port on a side sits at the middle of the content, on its edge.
    pub centre_single_port: bool,
    /// Room kept clear of content on the left and the right for the port
    /// names written inside the node, in unzoomed pixels.
    pub gutter_left: f32,
    pub gutter_right: f32,
    /// Write the node's title in the title bar.
    pub show_title: bool,
}

impl NodeLayout {
    pub const STANDARD: Self = Self {
        title_h: NODE_TITLE_HEIGHT,
        content_top: PORT_START_Y,
        port_start_y: PORT_START_Y,
        bottom_pad: NODE_PADDING,
        side_inset: PORT_RADIUS + 8.0,
        toggle: true,
        bare: false,
        centre_single_port: false,
        gutter_left: 0.0,
        gutter_right: 0.0,
        show_title: true,
    };

    /// For a control that fills its node: a slim header to grab, no frame, no
    /// switch, and the ports on the control's own edge.
    pub const fn compact() -> Self {
        Self {
            title_h: COMPACT_TITLE_HEIGHT,
            content_top: COMPACT_TITLE_HEIGHT,
            port_start_y: COMPACT_TITLE_HEIGHT + 12.0,
            bottom_pad: 0.0,
            side_inset: 0.0,
            toggle: false,
            bare: true,
            centre_single_port: true,
            gutter_left: 0.0,
            gutter_right: 0.0,
            show_title: true,
        }
    }

    /// Keep the content clear of the ports, for controls with text or scales
    /// near their edges.
    pub const fn with_side_inset(mut self, inset: f32) -> Self {
        self.side_inset = inset;
        self
    }

    /// Keep the content clear of port names written inside the node.
    pub const fn with_gutters(mut self, left: f32, right: f32) -> Self {
        self.gutter_left = left;
        self.gutter_right = right;
        self
    }

    /// Drop the header altogether. The node is still moved by its body, like
    /// every node: a press that no control takes drags it.
    pub const fn headerless(mut self) -> Self {
        self.title_h = 0.0;
        self.content_top = 0.0;
        self.port_start_y = 12.0;
        self.show_title = false;
        self
    }
}

/// What the layout of a node's ports needs to know of one port.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortSlot {
    pub port_type: crate::engine::types::PortType,
    /// See `PortDef::apart`.
    pub apart: bool,
    /// See `PortDef::leads`.
    pub leads: bool,
}

impl PortSlot {
    pub fn of(ports: &[UiPortDef]) -> Vec<Self> {
        ports.iter().map(|p| Self { port_type: p.def.port_type, apart: p.def.apart, leads: p.def.leads }).collect()
    }
}

/// Port position for a node drawn in `rect` (screen space) with `layout`.
/// Hidden ports take no room: the others close up around them.
pub fn port_pos_in(
    rect: Rect,
    layout: &NodeLayout,
    dir: PortDir,
    port_types: &[PortSlot],
    hidden: &[bool],
    index: usize,
    zoom: f32,
) -> Pos2 {
    let (types, slot) = visible_ports(port_types, hidden, index);
    let x = match dir {
        PortDir::Input => rect.min.x,
        PortDir::Output => rect.max.x,
    };
    if layout.centre_single_port && types.len() == 1 {
        let top = rect.min.y + layout.content_top * zoom;
        return Pos2::new(x, top + (rect.max.y - top) * 0.5);
    }
    let offsets = compute_port_offsets(&types);
    let offset = offsets.get(slot).copied().unwrap_or(slot as f32 * PORT_SPACING);
    Pos2::new(x, rect.min.y + (layout.port_start_y + offset) * zoom)
}

/// The types of the ports that are not hidden, and where `index` sits among them.
fn visible_ports(port_types: &[PortSlot], hidden: &[bool], index: usize) -> (Vec<PortSlot>, usize) {
    if hidden.iter().all(|h| !h) {
        return (port_types.to_vec(), index);
    }
    let shown: Vec<usize> = (0..port_types.len()).filter(|&i| !hidden.get(i).copied().unwrap_or(false)).collect();
    let slot = shown.iter().position(|&i| i == index).unwrap_or(0);
    (shown.iter().map(|&i| port_types[i]).collect(), slot)
}

/// Smallest height that shows every port of a node with this layout.
fn ports_min_height(
    layout: &NodeLayout,
    input_types: &[PortSlot],
    output_types: &[PortSlot],
) -> f32 {
    if layout.centre_single_port && input_types.len() <= 1 && output_types.len() <= 1 {
        return layout.content_top + PORT_SPACING;
    }
    let in_h = compute_port_offsets(input_types).last().copied().unwrap_or(PORT_SPACING);
    let out_h = compute_port_offsets(output_types).last().copied().unwrap_or(PORT_SPACING);
    layout.port_start_y + in_h.max(out_h).max(PORT_SPACING) + layout.bottom_pad
}

/// The node's size in unzoomed pixels: what its widget asks for, unless the
/// user has resized it, and never less than its ports need.
pub fn node_size(node: &dyn NodeWidget, size_override: Option<Vec2>) -> Vec2 {
    let layout = node.layout();
    let in_types = PortSlot::of(&node.ui_inputs_full());
    let out_types = PortSlot::of(&node.ui_outputs());
    let (in_types, _) = visible_ports(&in_types, &node.hidden_ports(PortDir::Input), 0);
    let (out_types, _) = visible_ports(&out_types, &node.hidden_ports(PortDir::Output), 0);
    let min_w = node.min_width() + layout.gutter_left + layout.gutter_right;
    let content_h = layout.content_top + node.min_content_height() + layout.bottom_pad;
    let min_h = ports_min_height(&layout, &in_types, &out_types).max(content_h);
    size_override
        .map(|s| Vec2::new(s.x.max(min_w), s.y.max(min_h)))
        .unwrap_or(Vec2::new(min_w, min_h))
}

/// Where the widget draws, in screen space.
pub fn content_rect(rect: Rect, layout: &NodeLayout, zoom: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(rect.min.x + (layout.side_inset + layout.gutter_left) * zoom, rect.min.y + layout.content_top * zoom),
        Pos2::new(rect.max.x - (layout.side_inset + layout.gutter_right) * zoom, rect.max.y - layout.bottom_pad * zoom),
    )
}

/// Room for the longest of `names` written beside a port, in unzoomed pixels
/// (an estimate: the port, a gap and about six pixels a letter).
pub fn label_gutter<'a>(names: impl Iterator<Item = &'a str>) -> f32 {
    let longest = names.map(|n| n.chars().count()).max().unwrap_or(0);
    if longest == 0 {
        return 0.0;
    }
    (PORT_RADIUS + 10.0 + longest as f32 * 6.0).clamp(60.0, 190.0)
}

/// The standard layout with room kept on each side for the names of `inputs`
/// and `outputs`, for nodes that return `show_port_labels() == true`.
pub fn labelled_layout(inputs: &[UiPortDef], outputs: &[UiPortDef]) -> NodeLayout {
    NodeLayout::STANDARD.with_gutters(
        label_gutter(inputs.iter().map(|p| p.def.name.as_str())),
        label_gutter(outputs.iter().map(|p| p.def.name.as_str())),
    )
}

/// The title bar, which also moves the node.
pub fn title_bar_rect(rect: Rect, layout: &NodeLayout, zoom: f32) -> Rect {
    Rect::from_min_size(rect.min, Vec2::new(rect.width(), layout.title_h * zoom))
}
/// Within a run of same-typed ports, insert an extra blank slot every
/// `PORT_GROUP_SIZE` ports so long lists are easier to scan. A change of
/// port type adds no gap: the colours show it.
pub const PORT_GROUP_SIZE: usize = 8;

/// Compute a per-port Y-offset (unscaled pixels, relative to
/// `PORT_START_Y`) for a list of ports. A gap is inserted every
/// `PORT_GROUP_SIZE` ports within a run of one `PortType`; a change of type
/// adds none. A port that stands apart is no part of a run: it gets a gap
/// to a neighbour of its own type and the count starts over after it; a port
/// that leads a group gets the gap above it only. The
/// returned vec has `ports.len() + 1` entries; the extra trailing value is
/// the cumulative height (used by `ports_min_height`).
fn compute_port_offsets(ports: &[PortSlot]) -> Vec<f32> {
    let mut out = Vec::with_capacity(ports.len() + 1);
    let mut y = 0.0f32;
    let mut prev: Option<PortSlot> = None;
    let mut run_idx = 0usize;
    for &port in ports {
        if let Some(before) = prev {
            if before.port_type != port.port_type {
                // The port colours already tell the types apart, so a new
                // type only starts a new run of groups, with no gap.
                run_idx = 0;
            } else if before.apart || port.apart || port.leads {
                y += PORT_SPACING;
                run_idx = 0;
            } else if run_idx != 0 && run_idx.is_multiple_of(PORT_GROUP_SIZE) {
                // Group break within a homogeneous run.
                y += PORT_SPACING;
            }
        }
        out.push(y);
        y += PORT_SPACING;
        run_idx += 1;
        prev = Some(port);
    }
    out.push(y); // cumulative height
    out
}

pub fn make_port_id(
    node_id: NodeId,
    dir: PortDir,
    index: usize,
) -> crate::engine::types::PortId {
    crate::engine::types::PortId {
        node: node_id,
        index,
        dir,
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::engine::types::PortType;

    fn slots(types: &[PortType]) -> Vec<PortSlot> {
        types.iter().map(|t| PortSlot { port_type: *t, apart: false, leads: false }).collect()
    }

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(120.0, 80.0))
    }

    #[test]
    fn the_standard_layout_is_the_one_nodes_have_always_had() {
        let l = NodeLayout::STANDARD;
        assert_eq!((l.title_h, l.content_top, l.port_start_y, l.bottom_pad), (24.0, 38.0, 38.0, 8.0));
        assert!(l.toggle && !l.bare && l.show_title);
        // First of two input ports: 38 px below the top; the second 22 px lower.
        let types = [PortType::Untyped, PortType::Untyped];
        let p0 = port_pos_in(rect(), &l, PortDir::Input, &slots(&types), &[], 0, 1.0);
        let p1 = port_pos_in(rect(), &l, PortDir::Input, &slots(&types), &[], 1, 1.0);
        assert_eq!((p0.x, p0.y, p1.y), (100.0, 88.0, 110.0));
        // Outputs sit on the right edge, and everything scales with zoom.
        let out = port_pos_in(rect(), &l, PortDir::Output, &slots(&types), &[], 0, 2.0);
        assert_eq!((out.x, out.y), (220.0, 50.0 + 38.0 * 2.0));
    }

    #[test]
    fn a_compact_node_centres_a_lone_port_on_its_content() {
        let l = NodeLayout::compact();
        let one = [PortType::Logic];
        let p = port_pos_in(rect(), &l, PortDir::Output, &slots(&one), &[], 0, 1.0);
        // Content runs from 14 px below the top to the bottom edge.
        assert_eq!((p.x, p.y), (220.0, 50.0 + 14.0 + (80.0 - 14.0) / 2.0));
        // Input and output of a button line up on the same height.
        let q = port_pos_in(rect(), &l, PortDir::Input, &slots(&one), &[], 0, 1.0);
        assert_eq!(p.y, q.y);
    }

    #[test]
    fn ports_of_different_types_sit_next_to_each_other_and_long_runs_still_break_into_groups() {
        use crate::engine::types::PortType::{Logic, Untyped};
        let tight = compute_port_offsets(&slots(&[Logic, Untyped, Untyped]));
        assert_eq!(tight, vec![0.0, PORT_SPACING, 2.0 * PORT_SPACING, 3.0 * PORT_SPACING]);
        let long = compute_port_offsets(&slots(&[Untyped; 9]));
        assert_eq!(long[8], 9.0 * PORT_SPACING, "a blank slot after the eighth");
    }

    #[test]
    fn a_port_that_leads_starts_its_group_with_a_gap_above_only() {
        use crate::engine::types::PortType::Logic;
        // Two ports of the node's own, then two rows of eight.
        let mut ports = slots(&[Logic; 18]);
        ports[2].leads = true;
        ports[10].leads = true;
        let y = compute_port_offsets(&ports);
        assert_eq!((y[1], y[2], y[3]), (PORT_SPACING, 3.0 * PORT_SPACING, 4.0 * PORT_SPACING));
        assert_eq!(y[10] - y[9], 2.0 * PORT_SPACING);
        assert_eq!(y[18], 20.0 * PORT_SPACING, "two gaps and no third from the count of eight");
    }

    #[test]
    fn a_port_that_stands_apart_is_not_counted_into_the_group_next_to_it() {
        use crate::engine::types::PortType::{Logic, Untyped};
        // A bus and the eight outputs it gathers: the bus alone, then all eight together.
        let mut bank = slots(&[Logic; 9]);
        bank[0].apart = true;
        let at = compute_port_offsets(&bank);
        assert_eq!(at[1], 2.0 * PORT_SPACING, "a blank slot after the bus");
        assert_eq!(at[8] - at[1], 7.0 * PORT_SPACING, "and none inside the eight");
        // Sixteen after it break after the eighth of them, not the seventh.
        let mut wide = slots(&[Logic; 17]);
        wide[0].apart = true;
        let at = compute_port_offsets(&wide);
        assert_eq!((at[8] - at[1], at[9] - at[8]), (7.0 * PORT_SPACING, 2.0 * PORT_SPACING));
        // Next to another type the colours tell them apart: no gap.
        let mut mixed = slots(&[Logic, Untyped, Untyped]);
        mixed[0].apart = true;
        assert_eq!(compute_port_offsets(&mixed)[1], PORT_SPACING);
    }

    #[test]
    fn a_gutter_keeps_the_content_clear_of_port_names_and_widens_the_node() {
        let plain = NodeLayout::STANDARD;
        let gutter = NodeLayout::STANDARD.with_gutters(30.0, 90.0);
        let r = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(300.0, 200.0));
        let (a, b) = (content_rect(r, &plain, 1.0), content_rect(r, &gutter, 1.0));
        assert_eq!((b.min.x - a.min.x, a.max.x - b.max.x), (30.0, 90.0));
        // It scales with the canvas, like the names do.
        let b2 = content_rect(r, &gutter, 2.0);
        assert_eq!(b2.min.x - content_rect(r, &plain, 2.0).min.x, 60.0);
    }

    #[test]
    fn the_room_for_names_follows_the_longest_name_within_limits() {
        assert_eq!(label_gutter(std::iter::empty()), 0.0);
        assert_eq!(label_gutter(["a", ""].into_iter()), 60.0, "short names still get a minimum");
        let long = label_gutter(["Clock: beat phase"].into_iter());
        assert!(long > 100.0 && long < 190.0, "{long}");
        assert_eq!(label_gutter(["x".repeat(80).as_str()].into_iter()), 190.0, "and a maximum");
    }

    #[test]
    fn several_ports_on_a_compact_node_hang_from_just_under_the_header() {
        let l = NodeLayout::compact();
        let two = [PortType::Untyped, PortType::Untyped];
        let p0 = port_pos_in(rect(), &l, PortDir::Output, &slots(&two), &[], 0, 1.0);
        let p1 = port_pos_in(rect(), &l, PortDir::Output, &slots(&two), &[], 1, 1.0);
        assert_eq!(p0.y, 50.0 + 26.0);
        assert_eq!(p1.y - p0.y, PORT_SPACING);
    }

    #[test]
    fn compact_nodes_have_no_switch_no_frame_and_use_all_their_width() {
        let l = NodeLayout::compact();
        assert!(!l.toggle && l.bare);
        let content = content_rect(rect(), &l, 1.0);
        assert_eq!((content.min.x, content.max.x, content.max.y), (100.0, 220.0, 130.0));
        assert_eq!(content.min.y, 50.0 + 14.0);
    }

    #[test]
    fn the_title_bar_height_follows_the_layout() {
        assert_eq!(title_bar_rect(rect(), &NodeLayout::STANDARD, 1.0).height(), 24.0);
        assert_eq!(title_bar_rect(rect(), &NodeLayout::compact(), 2.0).height(), 28.0);
    }

    #[test]
    fn a_count_of_copies_reads_x_and_the_number() {
        assert_eq!(count_badge(16), "x16");
    }
}
