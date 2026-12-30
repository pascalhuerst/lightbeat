use egui::{self, Ui};

use crate::engine::nodes::io::status::status_port;
use crate::engine::nodes::io::input_controller::{base_outputs, feedback_type_for, port_type_for, InputControllerDisplay};
use crate::engine::types::*;
use crate::input_controller::SharedControllers;
use crate::theme;
use crate::widgets::setup_ui;
use crate::widgets::nodes::node::{NodeWidget, node_identity};
use crate::widgets::nodes::types::UiPortDef;

pub struct InputControllerWidget {
    id: NodeId,
    shared: SharedState,
    /// Currently selected controller id (0 = none).
    controller_id: u32,
    /// Mirror of engine display: per-output (name, type, value).
    outputs: Vec<(String, PortType, f32)>,
    /// Mirror of engine feedback inputs. Empty when the bound controller
    /// doesn't support graph → device feedback.
    feedback_inputs: Vec<(String, PortType)>,
    /// Pointer to the live controller registry so the inspector dropdown
    /// can list available controllers.
    controllers: SharedControllers,
}

impl InputControllerWidget {
    pub fn new(id: NodeId, shared: SharedState, controllers: SharedControllers) -> Self {
        Self {
            id,
            shared,
            controller_id: 0,
            outputs: base_outputs().into_iter().map(|p| (p.name, p.port_type, 0.0)).collect(),
            feedback_inputs: Vec::new(),
            controllers,
        }
    }

    fn push_config(&self) {
        let mut shared = self.shared.lock();
        shared.pending_config = Some(serde_json::json!({
            "controller_id": self.controller_id,
        }));
    }
}

impl NodeWidget for InputControllerWidget {
    /// Pre-populate `controller_id` and the output-port list from save_data
    /// and the live controllers registry, so connections survive the first
    /// frame's `cleanup_stale_connections` after a project load.
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        if let Some(id) = data.get("controller_id").and_then(|v| v.as_u64()) {
            self.controller_id = id as u32;
        }
        if self.controller_id == 0 { return; }
        let state = self.controllers.lock();
        if let Some(c) = state.iter().find(|c| c.id == self.controller_id) {
            // Match what `InputControllerProcessNode::process` builds: the
            // base ports, then one port per learned input, typed by source.
            self.outputs = base_outputs().into_iter().map(|p| (p.name, p.port_type, 0.0)).chain(c.inputs.iter().map(|i| {
                (i.name.clone(), port_type_for(i), 0.0)
            })).collect();
            self.feedback_inputs = if c.kind.has_feedback() {
                c.inputs.iter().map(|i| {
                    (i.name.clone(), feedback_type_for(i))
                }).collect()
            } else {
                Vec::new()
            };
        }
    }

    node_identity!("Input Controller");
    fn description(&self) -> &'static str {
        "Outputs the current value of each learned input on the selected controller."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        self.feedback_inputs.iter().map(|(name, ty)| {
            UiPortDef::from_def(&PortDef::new(name.clone(), *ty))
        }).collect()
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        // The first is the status port, which the list keeps by name only.
        self.outputs.iter().enumerate().map(|(i, (name, ty, _))| {
            if i == 0 { UiPortDef::from_def(&status_port()) } else { UiPortDef::from_def(&PortDef::new(name.clone(), *ty)) }
        }).collect()
    }

    fn show_port_labels(&self) -> bool { true }
    fn layout(&self) -> crate::widgets::nodes::node::NodeLayout {
        crate::widgets::nodes::node::NodeLayout::STANDARD.with_gutters(
            crate::widgets::nodes::node::label_gutter(self.feedback_inputs.iter().map(|(n, _)| n.as_str())),
            crate::widgets::nodes::node::label_gutter(self.outputs.iter().map(|(n, _, _)| n.as_str())),
        )
    }
    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 24.0 }

    fn show_content(&mut self, ui: &mut Ui, _zoom: f32) {
        let snapshot: Option<(u32, String, Vec<(String, PortType, f32)>, Vec<(String, PortType)>)> = {
            let shared = self.shared.lock();
            shared.display.as_ref()
                .and_then(|d| d.downcast_ref::<InputControllerDisplay>())
                .map(|d| (
                    d.controller_id,
                    d.controller_name.clone(),
                    d.outputs.clone(),
                    d.feedback_inputs.clone(),
                ))
        };
        if let Some((cid, _name, outs, ins)) = snapshot {
            self.controller_id = cid;
            self.outputs = outs;
            self.feedback_inputs = ins;
        }

        if self.controller_id == 0 {
            ui.colored_label(theme::TEXT_DIM, "No controller selected");
        } else if self.outputs.is_empty() {
            ui.colored_label(theme::TEXT_DIM, "Controller has no inputs");
        } else {
            ui.colored_label(
                theme::TEXT_DIM,
                format!("{} input(s)", self.outputs.len().saturating_sub(2)),
            );
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        // Push 1 is too complex (120+ controls, LEDs, relative encoders) to
        // expose usefully through the generic per-input port layout. It has
        // its own dedicated node; hide it from this picker so users don't
        // bind it here by mistake.
        let controllers: Vec<(u32, String)> = {
            use crate::input_controller::InputControllerKind;
            let state = self.controllers.lock();
            state.iter()
                .filter(|c| !matches!(c.kind, InputControllerKind::Push1 { .. }))
                .map(|c| (c.id, c.name.clone()))
                .collect()
        };

        ui.horizontal(|ui| {
            ui.label("Controller");
            let current_label = controllers.iter()
                .find(|(id, _)| *id == self.controller_id)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| "(none)".to_string());
            egui::ComboBox::from_id_salt(("ic_pick", self.id))
                .selected_text(current_label)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.controller_id == 0, "(none)").clicked() {
                        self.controller_id = 0;
                        self.push_config();
                    }
                    for (id, name) in &controllers {
                        if ui.selectable_label(self.controller_id == *id, name).clicked() {
                            self.controller_id = *id;
                            self.push_config();
                        }
                    }
                });
        });

        if !self.outputs.is_empty() {
            ui.separator();
            setup_ui::section(ui, "Live Values");
            for (name, _ty, value) in &self.outputs {
                ui.horizontal(|ui| {
                    ui.label(name);
                    ui.colored_label(theme::TEXT_MUTED, format!("{:.2}", value));
                });
            }
        }
    }
}
