use egui::{self, Color32, Ui};

use crate::engine::nodes::meta::portal::{
    PortalConfig, PortalPortDef, PortalReceiveDisplay, PortalSendDisplay, SharedPortalRegistry,
    available_portal_names,
};
use crate::engine::nodes::meta::subgraph::PORT_TYPE_NAMES;
use crate::engine::types::*;
use crate::widgets::setup_ui;
use crate::theme;
use crate::widgets::nodes::node::{BusEnd, LinkJump, LinkedNode, NodeWidget, node_identity};
use crate::widgets::nodes::types::{UiPortDef, fit_lanes};

/// Index into `PORT_TYPE_NAMES` of the plain number type, which a new port starts as.
const DEFAULT_PORT_TYPE: usize = 2;

// ---------------------------------------------------------------------------
// Portal Send: has inputs, publishes them under its name.
// ---------------------------------------------------------------------------

pub struct PortalSendWidget {
    id: NodeId,
    shared: SharedState,
    name: String,
    pub port_defs: Vec<PortalPortDef>,
    /// How wide each port is: the wire into it, derived by the graph and never saved.
    lanes: Vec<usize>,
    conflict: bool,
    /// Set when a port is removed from the middle of the list, for the graph to
    /// move the wires after it.
    removed: Option<usize>,
    links: LinkJump,
}

impl PortalSendWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        // A Send starts with one port so there is something to wire at once.
        let w = Self {
            id,
            shared,
            name: String::new(),
            port_defs: vec![PortalPortDef { name: "in 1".into(), port_type_idx: DEFAULT_PORT_TYPE }],
            lanes: Vec::new(),
            conflict: false,
            removed: None,
            links: LinkJump::default(),
        };
        w.push_config();
        w
    }

    fn push_config(&self) {
        let mut shared = self.shared.lock();
        let cfg = PortalConfig::send_defs(&self.name, self.port_defs.clone())
            .with_lanes(fit_lanes(&self.lanes, self.port_defs.len()));
        shared.pending_config = Some(cfg.to_value());
    }

    pub fn remove_port(&mut self, i: usize) {
        self.port_defs.remove(i);
        self.removed = Some(i);
    }

    pub fn name(&self) -> &str { &self.name }
}

impl NodeWidget for PortalSendWidget {
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        let cfg = PortalConfig::from_value(data);
        if let Some(n) = cfg.name {
            self.name = n;
        }
        if let Some(ports) = cfg.ports {
            self.port_defs = ports;
        }
    }

    node_identity!("Portal Send");
    fn title(&self) -> &str { &self.name }
    fn description(&self) -> &'static str {
        "Sends signals to any number of Portal Receive nodes with the same name, \
         wherever they are in the graph. Wire into the inputs; add, rename or \
         retype inputs in the inspector. The name is unique to this Send."
    }
    fn accent_icon(&self) -> Option<&'static str> { Some(egui_phosphor::regular::BROADCAST) }
    fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
        self.push_config();
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        self.port_defs.iter().enumerate().map(|(i, p)| UiPortDef::wide(&p.to_port_def(), &self.lanes, i)).collect()
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> { vec![] }
    fn bus_end(&self) -> BusEnd { BusEnd::PortalSend }
    fn set_bus_lanes(&mut self, inputs: &[usize], _outputs: &[usize]) {
        let inputs = fit_lanes(inputs, self.port_defs.len());
        if inputs != fit_lanes(&self.lanes, inputs.len()) {
            self.lanes = inputs;
            self.push_config();
        }
    }
    fn take_removed_port(&mut self) -> Option<(PortDir, usize)> {
        self.removed.take().map(|i| (PortDir::Input, i))
    }
    fn set_link_peers(&mut self, peers: Vec<LinkedNode>) { self.links.set_peers(peers); }
    fn take_jump(&mut self) -> Option<NodeId> { self.links.take() }

    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 18.0 }
    fn accent_color(&self) -> Option<Color32> { Some(theme::SEM_WARNING) }
    fn link_key(&self) -> Option<String> {
        if self.name.is_empty() { None } else { Some(format!("portal:{}", self.name)) }
    }

    fn show_content(&mut self, ui: &mut Ui, _zoom: f32) {
        let snap = {
            let shared = self.shared.lock();
            shared.display.as_ref()
                .and_then(|d| d.downcast_ref::<PortalSendDisplay>())
                .map(|d| (d.name.clone(), d.conflict))
        };
        if let Some((n, conflict)) = snap {
            self.name = n;
            self.conflict = conflict;
        }
        if self.name.is_empty() {
            ui.colored_label(theme::SEM_WARNING, "(needs a name)");
        } else if self.conflict {
            ui.colored_label(theme::SEM_DANGER, "(name already used)");
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("Name");
            if crate::widgets::nodes::node::name_edit(ui, self.id, &mut self.name).changed() { changed = true; }
        });
        if self.name.is_empty() {
            ui.colored_label(theme::SEM_WARNING, "Give it a name: nothing is sent without one.");
        } else if self.conflict {
            ui.colored_label(theme::SEM_DANGER, "Another Portal Send already uses this name.");
        }
        ui.separator();
        setup_ui::section(ui, "Ports");
        let mut remove: Option<usize> = None;
        for (i, port) in self.port_defs.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                if ui.text_edit_singleline(&mut port.name).changed() { changed = true; }
                egui::ComboBox::from_id_salt(("portal_send_type", self.id.0, i))
                    .width(90.0)
                    .selected_text(*PORT_TYPE_NAMES.get(port.port_type_idx).unwrap_or(&"?"))
                    .show_ui(ui, |ui| {
                        for (idx, name) in PORT_TYPE_NAMES.iter().enumerate() {
                            if ui.selectable_value(&mut port.port_type_idx, idx, *name).changed() {
                                changed = true;
                            }
                        }
                    });
                if setup_ui::delete_button(ui, "Delete this port") { remove = Some(i); }
            });
        }
        if let Some(i) = remove {
            self.remove_port(i);
            changed = true;
        }
        if setup_ui::add_button(ui, "Add port") {
            self.port_defs.push(PortalPortDef {
                name: format!("in {}", self.port_defs.len() + 1),
                port_type_idx: DEFAULT_PORT_TYPE,
            });
            changed = true;
        }
        if changed { self.push_config(); }
        self.links.show(ui, "Receives");
    }

    fn show_port_labels(&self) -> bool { true }
}

// ---------------------------------------------------------------------------
// Portal Receive: shows the ports of a Send as outputs. Any number per name.
// ---------------------------------------------------------------------------

pub struct PortalReceiveWidget {
    id: NodeId,
    shared: SharedState,
    registry: SharedPortalRegistry,
    bound_name: String,
    port_defs: Vec<PortalPortDef>,
    /// As wide as the Send's ports of the same number, derived by the graph.
    /// The engine half takes the same widths from the Send it follows.
    lanes: Vec<usize>,
    connected: bool,
    links: LinkJump,
}

impl PortalReceiveWidget {
    pub fn new(id: NodeId, shared: SharedState, registry: SharedPortalRegistry) -> Self {
        Self { id, shared, registry, bound_name: String::new(), port_defs: Vec::new(), lanes: Vec::new(), connected: false, links: LinkJump::default() }
    }

    pub fn bound_name(&self) -> &str { &self.bound_name }

    /// The Send this is bound to lost port `i`. The list normally follows from
    /// the engine a moment later; doing it now lets the graph move the wires
    /// and check their types against the new list straight away.
    pub fn drop_port(&mut self, i: usize) {
        if i < self.port_defs.len() {
            self.port_defs.remove(i);
        }
    }

    fn push_config(&self) {
        let mut shared = self.shared.lock();
        shared.pending_config = Some(PortalConfig::receive_defs(&self.bound_name, self.port_defs.clone()).to_value());
    }
}

impl NodeWidget for PortalReceiveWidget {
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        let cfg = PortalConfig::from_value(data);
        if let Some(n) = cfg.bound_name {
            self.bound_name = n;
        }
        if let Some(ports) = cfg.ports {
            self.port_defs = ports;
        }
    }

    node_identity!("Portal Receive");
    fn title(&self) -> &str { &self.bound_name }
    fn description(&self) -> &'static str {
        "Receives what a Portal Send with the same name is sent, as outputs. \
         Place as many as you like. Pick the Send in the inspector."
    }
    fn accent_icon(&self) -> Option<&'static str> { Some(egui_phosphor::regular::WIFI_HIGH) }
    fn set_name(&mut self, name: &str) {
        self.bound_name = name.to_string();
        self.push_config();
    }

    fn set_link_peers(&mut self, peers: Vec<LinkedNode>) { self.links.set_peers(peers); }
    fn take_jump(&mut self) -> Option<NodeId> { self.links.take() }

    fn ui_inputs(&self) -> Vec<UiPortDef> { vec![] }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        self.port_defs.iter().enumerate().map(|(i, p)| UiPortDef::wide(&p.to_port_def(), &self.lanes, i)).collect()
    }
    fn bus_end(&self) -> BusEnd { BusEnd::PortalReceive }
    fn set_bus_lanes(&mut self, _inputs: &[usize], outputs: &[usize]) {
        self.lanes = fit_lanes(outputs, self.port_defs.len());
    }

    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 18.0 }
    fn accent_color(&self) -> Option<Color32> { Some(theme::SEM_WARNING) }
    fn link_key(&self) -> Option<String> {
        if self.bound_name.is_empty() { None } else { Some(format!("portal:{}", self.bound_name)) }
    }

    fn show_content(&mut self, ui: &mut Ui, _zoom: f32) {
        let snap = {
            let shared = self.shared.lock();
            shared.display.as_ref()
                .and_then(|d| d.downcast_ref::<PortalReceiveDisplay>())
                .map(|d| (d.bound_name.clone(), d.port_defs.clone(), d.connected))
        };
        if let Some((bound, ports, connected)) = snap {
            self.bound_name = bound;
            self.port_defs = ports.iter().map(PortalPortDef::from_port_def).collect();
            self.connected = connected;
        }
        if self.bound_name.is_empty() {
            ui.colored_label(theme::SEM_WARNING, "(pick a Portal Send)");
        } else if !self.connected {
            ui.colored_label(theme::SEM_WARNING, "(no Portal Send with this name)");
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        let names = available_portal_names(&self.registry);
        ui.horizontal(|ui| {
            ui.label("Portal Send");
            let current = if self.bound_name.is_empty() { "(none)".to_string() } else { self.bound_name.clone() };
            egui::ComboBox::from_id_salt(("portal_receive_bind", self.id.0))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for name in &names {
                        if ui.selectable_label(self.bound_name == *name, name).clicked() {
                            self.bound_name = name.clone();
                            self.push_config();
                        }
                    }
                });
        });
        if self.bound_name.is_empty() {
            ui.colored_label(theme::SEM_WARNING, "Pick the Portal Send this receives from.");
        } else if !self.connected {
            ui.colored_label(theme::SEM_WARNING, "No Portal Send publishes this name.");
        }
        self.links.show(ui, "Portal Send");
    }

    fn show_port_labels(&self) -> bool { true }
}
