use egui::{self, Ui};

use super::nodes::node::NodeWidget;
use super::nodes::types::PortTypeUi;
use crate::engine::types::{ParamDef, ParamValue, PortDef, PortType, PromotedKind, PromotedParam};
use crate::engine::nodes::meta::subgraph::{BRIDGE_IN_NODE_ID, BRIDGE_OUT_NODE_ID};
use crate::theme;
use super::setup_ui;
use super::mapping_ui;
use crate::engine::mappings::labels::targets_of;
use crate::engine::mappings::{Mapping, Target};

/// Read params from a node's shared state.
fn read_params(node: &dyn NodeWidget) -> Vec<ParamDef> {
    node.shared_state().lock().current_params.clone()
}

/// What a double-click on `param` sets it to: the value it had when the node
/// was made. None when the node does not know (its parameters are made up
/// later) or the setting already is the default.
fn reset_value(node: &dyn NodeWidget, param: &ParamDef) -> Option<ParamValue> {
    let shared = node.shared_state().lock();
    let default = shared
        .default_params
        .iter()
        .find(|d| d.name() == param.name() && std::mem::discriminant(*d) == std::mem::discriminant(param))?;
    let differs = format!("{:?}", default.as_value()) != format!("{:?}", param.as_value());
    differs.then(|| default.as_value())
}

/// Put the setting `name` of every node back to its default.
fn reset_all(nodes: &[&dyn NodeWidget], name: &str) {
    for node in nodes {
        let params = read_params(*node);
        if let Some((i, param)) = params.iter().enumerate().find(|(_, p)| p.name() == name)
            && let Some(d) = reset_value(*node, param)
        {
            push_param(*node, i, d);
        }
    }
}

/// True when a double-click would change the setting on at least one node.
fn can_reset(nodes: &[&dyn NodeWidget], name: &str) -> bool {
    nodes.iter().any(|node| {
        read_params(*node)
            .iter()
            .find(|p| p.name() == name)
            .is_some_and(|param| reset_value(*node, param).is_some())
    })
}

/// Set the setting `name` on every node, whatever index each keeps it at.
fn set_all(nodes: &[&dyn NodeWidget], name: &str, value: ParamValue) {
    for node in nodes {
        if let Some(i) = read_params(*node).iter().position(|p| p.name() == name) {
            push_param(*node, i, value.clone());
        }
    }
}

/// A setting's name that resets the setting when double-clicked. Takes the
/// place of `ui.label`. Returns true on the double-click, and the label for
/// the context menu to hang on.
fn param_label(ui: &mut Ui, text: &str, can_reset: bool) -> (bool, egui::Response) {
    let response = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
    if can_reset {
        response.clone().on_hover_text("Double-click to reset");
    }
    (can_reset && response.double_clicked(), response)
}

/// Push a param change into a node's shared state for the engine to pick up.
fn push_param(node: &dyn NodeWidget, index: usize, value: ParamValue) {
    node.shared_state()
        .lock()
        .pending_params
        .push((index, value));
}

/// Render a port value with type-specific preview.
fn show_port_value(ui: &mut Ui, def: &PortDef, values: &[f32], base: usize) {
    ui.horizontal(|ui| {
        // Port type dot.
        let (r, painter) = ui.allocate_painter(
            egui::Vec2::new(10.0, 10.0),
            egui::Sense::hover(),
        );
        painter.circle_filled(r.rect.center(), 4.0, def.port_type.color());

        ui.label(&def.name);

        // Type-specific value display.
        match def.port_type {
            PortType::Color => {
                let rv = values.get(base).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let gv = values.get(base + 1).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let bv = values.get(base + 2).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let color = egui::Color32::from_rgb(
                    (rv * 255.0) as u8,
                    (gv * 255.0) as u8,
                    (bv * 255.0) as u8,
                );
                let (cr, cp) = ui.allocate_painter(
                    egui::Vec2::new(32.0, 12.0),
                    egui::Sense::hover(),
                );
                cp.rect_filled(cr.rect, 2.0, color);
                ui.colored_label(
                    theme::TEXT_DIM,
                    format!("#{:02X}{:02X}{:02X}", (rv * 255.0) as u8, (gv * 255.0) as u8, (bv * 255.0) as u8),
                );
            }
            PortType::Position => {
                let pan = values.get(base).copied().unwrap_or(0.0);
                let tilt = values.get(base + 1).copied().unwrap_or(0.0);
                ui.colored_label(
                    theme::TEXT_DIM,
                    format!("P:{:.2} T:{:.2}", pan, tilt),
                );
            }
            PortType::Palette => {
                for slot in 0..4 {
                    let sb = base + slot * 3;
                    let rv = values.get(sb).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                    let gv = values.get(sb + 1).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                    let bv = values.get(sb + 2).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                    let color = egui::Color32::from_rgb(
                        (rv * 255.0) as u8, (gv * 255.0) as u8, (bv * 255.0) as u8,
                    );
                    let (cr, cp) = ui.allocate_painter(
                        egui::Vec2::new(14.0, 12.0), egui::Sense::hover(),
                    );
                    cp.rect_filled(cr.rect, 1.0, color);
                }
            }
            _ => {
                let val = values.get(base).copied().unwrap_or(0.0);
                ui.colored_label(theme::TEXT_DIM, format!("{:.2}", val));
            }
        }
    });
}

/// What the inspector needs to know to offer "expose as input" per param.
struct PromoteCtx {
    promoted: Vec<PromotedParam>,
    non_promotable: &'static [&'static str],
    connected: Vec<bool>,
    native_inputs: usize,
    /// What drives settings of the node, and which settings can be mapped.
    mappings: Vec<Mapping>,
    mappable: Vec<String>,
}

impl PromoteCtx {
    fn read(node: &dyn NodeWidget) -> Self {
        // `ui_inputs` may lock the node's shared state itself, so it must not
        // be called while the lock below is held.
        let native_inputs = node.ui_inputs().len();
        let shared = node.shared_state().lock();
        Self {
            promoted: shared.promoted.clone(),
            non_promotable: shared.non_promotable,
            connected: shared.inputs_connected.clone(),
            native_inputs,
            mappings: shared.mappings.clone(),
            mappable: targets_of(&shared)
                .into_iter()
                .filter_map(|t| match t.target {
                    Target::Setting { name } => Some(name),
                    Target::Hand { .. } => None,
                })
                .collect(),
        }
    }

    fn slot(&self, name: &str) -> Option<usize> {
        self.promoted.iter().position(|p| p.name == name)
    }

    /// True while a wire is feeding this param's input.
    fn driven(&self, name: &str) -> bool {
        self.slot(name)
            .is_some_and(|s| self.connected.get(self.native_inputs + s).copied().unwrap_or(false))
    }
}

/// A dropdown that picks what the node is. It reshapes the node, so a wire may
/// not drive it and changing it drops the inputs the user had added.
fn is_mode(param: &ParamDef) -> bool {
    matches!(param, ParamDef::Choice { name, .. } if name == "Mode" || name == "Type")
}

/// Changing a mode leaves the exposed settings meaningless (a name can mean
/// another thing in the next mode), so they go, with their wires. The snapshot
/// inputs are not settings and stay.
fn drop_exposed_inputs(node: &dyn NodeWidget) {
    let mut shared = node.shared_state().lock();
    let keep = |p: &PromotedParam| {
        matches!(p.kind, PromotedKind::SnapshotSelect | PromotedKind::SnapshotFade)
    };
    if shared.promoted.iter().any(|p| !keep(p)) {
        shared.promoted.retain(keep);
        shared.pending_promoted = Some(shared.promoted.clone());
    }
}

/// Checkbox that turns a param into an input port and back.
fn promote_checkbox(ui: &mut Ui, node: &dyn NodeWidget, promo: &PromoteCtx, param: &ParamDef) {
    let name = param.name();
    let mut on = promo.slot(name).is_some();
    // A project saved before the setting became non-promotable may still have
    // it exposed; the box stays so it can be switched off.
    if (promo.non_promotable.contains(&name) && !on) || is_mode(param) {
        return;
    }
    let hint = "Expose this setting as an input port. While a wire is connected it controls the value.";
    if ui.checkbox(&mut on, "in").on_hover_text(hint).changed() {
        let mut shared = node.shared_state().lock();
        if on {
            shared.promoted.push(PromotedParam {
                name: name.to_string(),
                kind: PromotedKind::of(param),
            });
        } else {
            shared.promoted.retain(|p| p.name != name);
        }
        shared.pending_promoted = Some(shared.promoted.clone());
    }
}

/// A change of this setting reshapes the node (a mode, a type, a slot count),
/// so the settings exposed as inputs no longer mean what they did.
fn reshapes(node: &dyn NodeWidget, param: &ParamDef) -> bool {
    // Switching a node into its sibling (Add to Sub) leaves its other
    // settings what they were.
    if param.name() == OPERATION_PARAM {
        return false;
    }
    is_mode(param) || node.shared_state().lock().non_promotable.contains(&param.name())
}

/// Button and Fader: the checkbox that gives the node an input port.
const INPUT_SWITCH_PARAM: &str = "Input enabled";

/// The setting that turns a node into another of its family (Add, Sub, Mul,
/// Div; the compares; the gates; the constants).
const OPERATION_PARAM: &str = "Operation";

/// The setting `name` of `node` as a row, for a subgraph's front panel: the
/// same control the inspector draws, with nothing but the setting's own name.
pub fn param_control(ui: &mut Ui, node: &dyn NodeWidget, name: &str) {
    let params = read_params(node);
    let Some(param) = params.iter().find(|p| p.name() == name) else { return };
    let (_, label) = node.param_display(name);
    let locked = PromoteCtx::read(node).driven(name);
    param_row(ui, &[node], param, &label, None, None, locked);
}

/// Where the settings of a node are pinned: on its subgraph's front panel
/// (only inside a subgraph) and on the Desk.
struct PinCtx {
    panel: Option<Vec<String>>,
    desk: Vec<String>,
}

impl PinCtx {
    fn read(node: &dyn NodeWidget, in_subgraph: bool) -> Self {
        let shared = node.shared_state().lock();
        PinCtx {
            panel: in_subgraph.then(|| shared.panel.as_ref().map(|p| p.params.clone()).unwrap_or_default()),
            desk: shared.desk.as_ref().map(|d| d.params.iter().map(|(n, _)| n.clone()).collect()).unwrap_or_default(),
        }
    }
}

/// The pins that put a setting on the front panel and on the Desk, and take
/// it off again.
fn pin_toggles(ui: &mut Ui, node: &dyn NodeWidget, pins: &PinCtx, name: &str) {
    if let Some(panel) = &pins.panel {
        let on = panel.iter().any(|p| p == name);
        if ui
            .selectable_label(on, egui_phosphor::regular::PUSH_PIN)
            .on_hover_text("Show this setting on the subgraph's front panel")
            .clicked()
        {
            crate::engine::types::PanelItem::set_param(&mut node.shared_state().lock().panel, name, !on);
        }
    }
    let on = pins.desk.iter().any(|p| p == name);
    if ui
        .selectable_label(on, egui_phosphor::regular::SQUARES_FOUR)
        .on_hover_text("Show this setting on the Desk")
        .clicked()
    {
        crate::engine::types::DeskItem::set_param(&mut node.shared_state().lock().desk, name, !on);
    }
}

/// Whether a setting's slider is logarithmic: times and frequencies whose
/// range spans two decades or more, where the low end is what the hand needs
/// room for (an LFO below 1 Hz, an attack of a few ms). Decided from the
/// range and unit, so a node says nothing about it.
pub fn slider_is_log(min: f32, max: f32, step: f32, unit: &str) -> bool {
    const SPAN: f32 = 100.0;
    let low = if min > 0.0 { min } else { step };
    matches!(unit, "Hz" | "s" | "ms") && min >= 0.0 && low > 0.0 && max / low >= SPAN
}

/// One setting as a row. Every selected node gets the change, so the single
/// and the multi-selection inspector draw their settings the same way; only
/// the single one passes `promo` and offers to expose the setting as an input.
fn param_row(
    ui: &mut Ui,
    nodes: &[&dyn NodeWidget],
    param: &ParamDef,
    label: &str,
    promo: Option<&PromoteCtx>,
    pins: Option<&PinCtx>,
    locked: bool,
) {
    let name = param.name();
    let can_reset = can_reset(nodes, name);
    let mut menu_on: Option<egui::Response> = None;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!locked, |ui| match param {
            ParamDef::Float { value, min, max, step, unit, .. } => {
                let mut v = *value;
                let (mut reset, label_response) = param_label(ui, label, can_reset);
                menu_on = Some(label_response);
                let mut slider = egui::Slider::new(&mut v, *min..=*max).step_by(*step as f64).suffix(*unit);
                if slider_is_log(*min, *max, *step, unit) {
                    // With a range from 0, the first step is where the
                    // logarithmic part begins.
                    slider = slider.logarithmic(true).smallest_positive(*step as f64);
                }
                let response = ui.add(slider);
                if response.changed() {
                    set_all(nodes, name, ParamValue::Float(v));
                }
                reset |= can_reset && response.double_clicked();
                if reset {
                    reset_all(nodes, name);
                }
            }
            ParamDef::Int { value, min, max, .. } => {
                let mut v = *value;
                let (mut reset, label_response) = param_label(ui, label, can_reset);
                menu_on = Some(label_response);
                let response = ui.add(egui::Slider::new(&mut v, *min..=*max));
                if response.changed() {
                    set_all(nodes, name, ParamValue::Int(v));
                }
                reset |= can_reset && response.double_clicked();
                if reset {
                    reset_all(nodes, name);
                }
            }
            ParamDef::Bool { value, .. } => {
                let mut v = *value;
                let response = ui.checkbox(&mut v, label);
                menu_on = Some(response.clone());
                if response.changed() {
                    set_all(nodes, name, ParamValue::Bool(v));
                    // The checkbox that adds or removes the node's own input
                    // moves the ports of the exposed settings behind it.
                    if name == INPUT_SWITCH_PARAM {
                        for node in nodes {
                            drop_exposed_inputs(*node);
                        }
                    }
                }
                if can_reset {
                    response.clone().on_hover_text("Double-click to reset");
                    if response.double_clicked() {
                        reset_all(nodes, name);
                    }
                }
            }
            ParamDef::Choice { value, options, .. } => {
                let mut v = *value;
                let (reset, label_response) = param_label(ui, label, can_reset);
                menu_on = Some(label_response);
                if reset {
                    reset_all(nodes, name);
                }
                egui::ComboBox::from_id_salt(("param", name))
                    .selected_text(options.get(v).map(|s| s.as_ref()).unwrap_or("?"))
                    .show_ui(ui, |ui| {
                        for (oi, opt) in options.iter().enumerate() {
                            if ui.selectable_value(&mut v, oi, opt.as_ref()).changed() {
                                set_all(nodes, name, ParamValue::Choice(v));
                                for node in nodes {
                                    if reshapes(*node, param) {
                                        drop_exposed_inputs(*node);
                                    }
                                }
                            }
                        }
                    });
            }
        });
        if let Some(promo) = promo {
            promote_checkbox(ui, nodes[0], promo, param);
        }
        if let Some(pins) = pins {
            pin_toggles(ui, nodes[0], pins, name);
        }
        // Mapping is for one node's setting: the multi-selection has no `promo`.
        if let Some(promo) = promo {
            let mine: Vec<&Mapping> = promo.mappings.iter().filter(|m| matches!(&m.target, Target::Setting { name: n } if n == name)).collect();
            mapping_ui::setting_marker(ui, &mine);
        }
    });
    if let (Some(promo), Some(response)) = (promo, menu_on)
        && promo.mappable.iter().any(|n| n == name)
    {
        response.context_menu(|ui| {
            let title = nodes[0].display_title().to_string();
            if mapping_ui::learn_entries(ui, nodes[0].shared_state(), &title, mapping_ui::Scope::Setting(name)) {
                ui.close_menu();
            }
        });
    }
}

/// Draw the inspector panel for a single selected node.
/// For a node that runs once per lane of a bus, or has a bus port: which lane
/// its body, its port values and the hover scope show.
fn lane_stepper(ui: &mut Ui, node: &mut dyn NodeWidget) {
    let widest_port = node.ui_inputs().iter().chain(node.ui_outputs().iter()).map(|p| p.def.lanes).max().unwrap_or(1);
    let (lanes, mut view) = {
        let shared = node.shared_state().lock();
        (widest_port.max(shared.lanes), shared.view_lane)
    };
    if lanes <= 1 {
        return;
    }
    view = view.min(lanes - 1);
    let before = view;
    ui.horizontal(|ui| {
        ui.colored_label(theme::LANE_BADGE, crate::widgets::nodes::node::count_badge(lanes));
        ui.label("Lane")
            .on_hover_text("This node works on every lane of its bus at once; the lane shown on the node and in the port values is this one.");
        if ui.add_enabled(view > 0, egui::Button::new(egui_phosphor::regular::CARET_LEFT)).clicked() {
            view -= 1;
        }
        ui.label(format!("{} / {}", view + 1, lanes));
        if ui.add_enabled(view + 1 < lanes, egui::Button::new(egui_phosphor::regular::CARET_RIGHT)).clicked() {
            view += 1;
        }
    });
    if view != before {
        node.shared_state().lock().view_lane = view;
    }
    ui.separator();
}

pub fn show_inspector(ui: &mut Ui, node: &mut dyn NodeWidget, in_subgraph: bool) {
    let title = node.title();
    let type_name = node.type_name();
    // User-set custom title takes the big heading slot; an empty title means
    // "no custom name" so we skip the heading entirely.
    // The help button sits at the top right, beside the heading when there is one.
    ui.horizontal(|ui| {
        if !title.is_empty() {
            ui.heading(title);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button(egui_phosphor::regular::QUESTION).on_hover_text("Help for this node (F1)").clicked() {
                crate::help::request(ui.ctx());
            }
        });
    });
    // The node type sits in its own muted slot, "what kind of thing is this",
    // unless the heading already says it (operators are titled by their symbol).
    if title != type_name {
        ui.colored_label(
            theme::TEXT_DIM,
            egui::RichText::new(type_name).small().italics(),
        );
    }
    let desc = node.description();
    if !desc.is_empty() {
        ui.colored_label(theme::TEXT_DIM, desc);
    }
    ui.separator();

    lane_stepper(ui, node);

    let is_bridge = [BRIDGE_IN_NODE_ID, BRIDGE_OUT_NODE_ID].contains(&node.node_id());
    // Only a control or a display is a thing to put on the Desk or a panel as
    // a whole; its single settings can be pinned in any case.
    let surface = !is_bridge && node.shows_on_surfaces();
    if surface {
        let mut shared = node.shared_state().lock();
        let mut on = shared.desk.as_ref().is_some_and(|d| d.node.is_some());
        if ui.checkbox(&mut on, "Show on Desk")
            .on_hover_text("Put this node on the Desk, the view for playing")
            .changed()
        {
            crate::engine::types::DeskItem::edit(&mut shared.desk, |d| {
                d.node = on.then_some(crate::engine::types::DeskRect::UNPLACED);
            });
        }
    }
    if in_subgraph && surface {
        let mut shared = node.shared_state().lock();
        let mut on = shared.panel.as_ref().is_some_and(|p| p.whole);
        if ui.checkbox(&mut on, "Show on parent")
            .on_hover_text("Draw this node on the subgraph's front panel")
            .changed()
        {
            crate::engine::types::PanelItem::set_whole(&mut shared.panel, on);
        }
        drop(shared);
    }
    if surface {
        ui.separator();
    }

    let hide_default_ports = node.inspector_hides_default_ports();

    // Ports info
    if !hide_default_ports {
        let inputs = node.ui_inputs();
        if !inputs.is_empty() {
            setup_ui::section(ui, "Inputs");
            let shared = node.shared_state().lock();
            let values = shared.inputs.clone();
            drop(shared);
            let mut ch_base = 0;
            for port in &inputs {
                let cpe = port.def.channels();
                show_port_value(ui, &port.def, &values, ch_base);
                ch_base += cpe;
            }
            ui.add_space(4.0);
        }

        let outputs = node.ui_outputs();
        if !outputs.is_empty() {
            setup_ui::section(ui, "Outputs");
            let shared = node.shared_state().lock();
            let values = shared.outputs.clone();
            drop(shared);
            let mut ch_base = 0;
            for port in &outputs {
                let cpe = port.def.channels();
                show_port_value(ui, &port.def, &values, ch_base);
                ch_base += cpe;
            }
            ui.add_space(4.0);
        }
    }

    // Parameters
    let params = read_params(node);
    let hidden = node.hidden_param_indices();
    let visible_count = params.iter().enumerate()
        .filter(|(i, _)| !hidden.contains(i)).count();
    if !params.is_empty() && visible_count > 0 {
        ui.separator();
        setup_ui::section(ui, "Parameters");
        ui.add_space(4.0);

        let promo = PromoteCtx::read(node);
        let pins = (!is_bridge).then(|| PinCtx::read(node, in_subgraph));
        let mut last_group: Option<String> = None;
        for (i, param) in params.iter().enumerate() {
            if hidden.contains(&i) { continue; }
            let (group, label) = node.param_display(param.name());
            if group != last_group {
                if let Some(g) = &group {
                    ui.add_space(6.0);
                    setup_ui::section(ui, g);
                }
                last_group = group;
            }
            // A wired promoted param is driven by its signal; editing it by
            // hand would only be overwritten on the next tick.
            let locked = promo.driven(param.name());
            param_row(ui, &[&*node], param, &label, Some(&promo), pins.as_ref(), locked);
        }
    }

    ui.add_space(8.0);

    // Custom inspector content (e.g. scope waveform)
    node.show_inspector(ui);
}

/// Find params that are common across all selected nodes: the same name and
/// type, and for a dropdown the same options, since an index means nothing
/// otherwise.
fn find_common_params(nodes: &[&dyn NodeWidget]) -> Vec<ParamDef> {
    if nodes.is_empty() {
        return vec![];
    }
    let skipped: Vec<Vec<String>> = nodes
        .iter()
        .map(|n| {
            let params = read_params(*n);
            n.hidden_param_indices().into_iter().filter_map(|i| params.get(i).map(|p| p.name().to_string())).collect()
        })
        .collect();
    let same = |a: &ParamDef, b: &ParamDef| match (a, b) {
        (ParamDef::Choice { options: x, .. }, ParamDef::Choice { options: y, .. }) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    };
    read_params(nodes[0])
        .into_iter()
        .filter(|param| {
            let name = param.name();
            skipped.iter().all(|h| !h.iter().any(|n| n == name))
                && nodes[1..].iter().all(|n| read_params(*n).iter().any(|p| p.name() == name && same(p, param)))
        })
        .collect()
}

/// Inspector for multiple selected nodes: shows and edits the settings they
/// share, with the same rows as the single-node inspector. Exposing a setting
/// as an input stays with the single-node inspector, since each node's input
/// list is its own.
pub fn show_multi_inspector(ui: &mut Ui, nodes: Vec<&mut Box<dyn NodeWidget>>) {
    let refs: Vec<&dyn NodeWidget> = nodes.iter().map(|n| &***n).collect();
    let common = find_common_params(&refs);

    if common.is_empty() {
        ui.label("No common parameters.");
        return;
    }

    setup_ui::section(ui, "Common Parameters");
    ui.add_space(4.0);

    for param in &common {
        let (_, label) = refs[0].param_display(param.name());
        param_row(ui, &refs, param, &label, None, None, false);
    }
}

#[cfg(test)]
mod slider_tests {
    use super::slider_is_log;

    #[test]
    fn wide_times_and_frequencies_get_a_logarithmic_slider() {
        assert!(slider_is_log(0.01, 20.0, 0.01, "Hz"), "the LFO's rate");
        assert!(slider_is_log(0.01, 60.0, 0.01, "s"), "Time to Phase");
        assert!(slider_is_log(0.001, 1.0, 0.005, "s"), "an envelope stage");
        assert!(slider_is_log(0.0, 5000.0, 1.0, "ms"), "a range from 0 counts from its first step");
        assert!(!slider_is_log(0.1, 4.0, 0.05, "s"), "a narrow range stays linear");
        assert!(!slider_is_log(-250.0, 250.0, 1.0, "ms"), "a range across 0 stays linear");
        assert!(!slider_is_log(0.0, 1.0, 0.001, ""), "a plain number stays linear");
        assert!(!slider_is_log(0.0, 10.0, 0.0, "s"), "no step, no lower end to count from");
    }
}

#[cfg(test)]
mod reset_tests {
    use super::*;
    use crate::engine::types::{NodeId, new_shared_state};
    use crate::widgets::nodes::math::gain::GainWidget;

    fn float(value: f32) -> ParamDef {
        ParamDef::Float { name: "Gain".into(), value, min: 0.0, max: 1.0, step: 0.01, unit: "" }
    }

    fn widget(default: Option<f32>, current: f32) -> GainWidget {
        let shared = new_shared_state(1, 1);
        {
            let mut s = shared.lock();
            s.default_params = default.map(|d| vec![float(d)]).unwrap_or_default();
            s.current_params = vec![float(current)];
        }
        GainWidget::new(NodeId(1), shared)
    }

    #[test]
    fn a_changed_setting_resets_to_the_value_the_node_was_made_with() {
        let w = widget(Some(1.0), 0.3);
        let param = float(0.3);
        match reset_value(&w, &param) {
            Some(ParamValue::Float(v)) => assert_eq!(v, 1.0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn nothing_is_offered_when_it_already_is_the_default_or_the_default_is_not_known() {
        assert!(reset_value(&widget(Some(1.0), 1.0), &float(1.0)).is_none());
        assert!(reset_value(&widget(None, 0.3), &float(0.3)).is_none());
    }

    #[test]
    fn a_setting_is_set_and_reset_on_every_selected_node() {
        let (a, b) = (widget(Some(1.0), 0.3), widget(Some(1.0), 0.6));
        let nodes: [&dyn NodeWidget; 2] = [&a, &b];
        assert_eq!(find_common_params(&nodes).len(), 1);
        assert!(can_reset(&nodes, "Gain"));
        set_all(&nodes, "Gain", ParamValue::Float(0.9));
        reset_all(&nodes, "Gain");
        for w in [&a, &b] {
            let pending = w.shared_state().lock().pending_params.clone();
            assert_eq!(pending.len(), 2);
            assert!(matches!(pending[1].1, ParamValue::Float(v) if v == 1.0));
        }
    }
}
