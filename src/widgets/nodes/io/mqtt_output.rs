use egui::{self, Ui};

use crate::engine::nodes::io::mqtt_output::{MqttOutputConfig, OutEntry, OutFormat, input_ports};
use crate::engine::nodes::io::status::status_port;
use crate::engine::types::*;
use crate::mqtt::MqttHub;
use crate::theme;
use crate::widgets::nodes::io::midi_common::{MAX_ENTRIES, next_id};
use crate::widgets::nodes::io::mqtt_input::connection_picker;
use crate::widgets::nodes::node::{NodeWidget, node_identity};
use crate::widgets::nodes::types::UiPortDef;
use crate::widgets::setup_ui;

pub struct MqttOutputWidget {
    id: NodeId,
    shared: SharedState,
    hub: MqttHub,
    config: MqttOutputConfig,
    /// Set when an entry is removed, for the graph to move the wires after it.
    removed: Option<usize>,
}

impl MqttOutputWidget {
    pub fn new(id: NodeId, shared: SharedState, hub: MqttHub) -> Self {
        Self { id, shared, hub, config: MqttOutputConfig::default(), removed: None }
    }

    #[cfg(test)]
    pub fn config(&self) -> &MqttOutputConfig {
        &self.config
    }

    fn push_config(&self) {
        if let Ok(value) = serde_json::to_value(&self.config) {
            self.shared.lock().pending_config = Some(value);
        }
    }

    /// Take entry `i` out of the list; the graph moves the wires after it.
    pub fn remove_entry(&mut self, i: usize) {
        self.config.entries.remove(i);
        self.removed = Some(i);
        self.push_config();
    }

    fn connected(&self) -> bool {
        self.shared.lock().outputs.first().copied().unwrap_or(0.0) >= 0.5
    }
}

impl NodeWidget for MqttOutputWidget {
    /// Restore the saved list before wires are attached, so wires to its
    /// ports still have ports to land on.
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        if let Ok(config) = serde_json::from_value::<MqttOutputConfig>(data.clone()) {
            self.config = config;
        }
    }

    node_identity!("MQTT Output");
    fn description(&self) -> &'static str {
        "Publishes its inputs to MQTT topics, for the lamp of a switch, a status light or a Home Assistant helper. Add an input in the inspector and give it a topic. Only wired inputs are sent, only when they change, at most 20 times a second."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        input_ports(&self.config.entries).iter().map(UiPortDef::from_def).collect()
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        vec![UiPortDef::from_def(&status_port())]
    }

    fn show_port_labels(&self) -> bool { true }
    fn layout(&self) -> crate::widgets::nodes::node::NodeLayout {
        let ports = self.ui_inputs();
        crate::widgets::nodes::node::NodeLayout::STANDARD
            .with_gutters(crate::widgets::nodes::node::label_gutter(ports.iter().map(|p| p.def.name.as_str())), 60.0)
    }
    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 24.0 }

    fn take_removed_port(&mut self) -> Option<(PortDir, usize)> {
        self.removed.take().map(|i| (PortDir::Input, i))
    }

    fn show_content(&mut self, ui: &mut Ui, _zoom: f32) {
        match self.hub.connection_name(self.config.connection) {
            None => {
                ui.colored_label(theme::TEXT_DIM, "No connection. Pick one in the inspector.");
            }
            Some(name) if self.connected() => {
                ui.colored_label(theme::SEM_SUCCESS, name);
            }
            Some(name) => {
                ui.colored_label(theme::SEM_WARNING, format!("{name} (waiting)"));
            }
        }
        for entry in &self.config.entries {
            if entry.has_topic() {
                ui.colored_label(theme::TEXT_DIM, entry.topic.trim());
            } else {
                ui.colored_label(theme::SEM_WARNING, "no topic");
            }
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        let mut changed = false;
        let mut connection = self.config.connection;
        if connection_picker(ui, ("mqtt_out_connection", self.id.0), &mut connection, &self.hub) {
            self.config.connection = connection;
            changed = true;
        }

        ui.add_space(4.0);
        setup_ui::section(ui, "Inputs");
        let mut remove: Option<usize> = None;
        for (i, entry) in self.config.entries.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                let hint = format!("in {}", i + 1);
                changed |= ui.add(egui::TextEdit::singleline(&mut entry.name).hint_text(hint).desired_width(80.0)).changed();
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut entry.topic).hint_text("topic, for example lamp/kitchen/set").desired_width(170.0))
                    .on_hover_text("The topic to publish to. No wildcards.")
                    .changed();
                egui::ComboBox::from_id_salt(("mqtt_out_format", entry.id)).selected_text(entry.format.label()).show_ui(ui, |ui| {
                    for f in OutFormat::ALL {
                        if ui.selectable_label(entry.format == f, f.label()).clicked() && entry.format != f {
                            entry.format = f;
                            changed = true;
                        }
                    }
                });
                if entry.format == OutFormat::Scaled {
                    changed |= ui.add(egui::DragValue::new(&mut entry.min).prefix("min ")).changed();
                    changed |= ui.add(egui::DragValue::new(&mut entry.max).prefix("max ")).changed();
                }
                changed |= ui
                    .checkbox(&mut entry.retain, "Retain")
                    .on_hover_text("The broker keeps the last message and hands it to whoever subscribes later.")
                    .changed();
                if setup_ui::delete_button(ui, "Delete this input") {
                    remove = Some(i);
                }
            });
            if !entry.topic.trim().is_empty() && !entry.has_topic() {
                ui.colored_label(theme::SEM_WARNING, "A topic to publish to has no + or #.");
            }
        }
        if let Some(i) = remove {
            self.remove_entry(i);
            changed = false;
        }
        if self.config.entries.len() < MAX_ENTRIES && setup_ui::add_button(ui, "Add input") {
            let id = next_id(self.config.entries.iter().map(|e| e.id));
            self.config.entries.push(OutEntry::new(id));
            changed = true;
        }
        if changed {
            self.push_config();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget() -> MqttOutputWidget {
        MqttOutputWidget::new(NodeId(5), new_shared_state(32, 1), MqttHub::idle())
    }

    #[test]
    fn the_list_comes_back_from_the_saved_form_with_its_ports() {
        let mut w = widget();
        w.restore_from_save(
            Some(&serde_json::json!({ "connection": 1, "entries": [
                { "id": 1, "name": "Lamp", "topic": "lamp/set", "format": "on_off", "retain": true },
                { "id": 2, "topic": "dim", "format": "scaled", "min": 0.0, "max": 255.0 }] })),
            &[],
        );
        let names: Vec<String> = w.ui_inputs().into_iter().map(|p| p.def.name).collect();
        assert_eq!(names, ["Lamp", "in 2"]);
        assert_eq!(w.ui_inputs()[0].def.port_type, PortType::Logic);
        assert_eq!(w.ui_outputs().len(), 1);
        assert!(w.config().entries[0].retain);
    }

    #[test]
    fn removing_an_entry_names_the_input_port_that_went() {
        let mut w = widget();
        w.config.entries.push(OutEntry::new(1));
        w.remove_entry(0);
        assert_eq!(w.take_removed_port(), Some((PortDir::Input, 0)));
        assert_eq!(w.take_removed_port(), None);
    }
}
