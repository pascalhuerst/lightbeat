use egui::{self, Ui};

use crate::engine::nodes::io::mqtt_input::{InEntry, InMode, MqttInputConfig, output_ports};
use crate::engine::types::*;
use crate::mqtt::MqttHub;
use crate::theme;
use crate::widgets::nodes::io::midi_common::{MAX_ENTRIES, next_id};
use crate::widgets::nodes::node::{NodeWidget, node_identity};
use crate::widgets::nodes::types::UiPortDef;
use crate::widgets::setup_ui;

/// The connection dropdown shared by both MQTT nodes. True when another was picked.
pub fn connection_picker(ui: &mut Ui, salt: impl std::hash::Hash, picked: &mut u32, hub: &MqttHub) -> bool {
    let choices = hub.connection_choices();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Connection");
        let current = choices.iter().find(|(id, _)| id == picked).map(|(_, n)| n.clone()).unwrap_or_else(|| "(none)".into());
        egui::ComboBox::from_id_salt(salt).selected_text(current).show_ui(ui, |ui| {
            if ui.selectable_label(*picked == 0, "(none)").clicked() && *picked != 0 {
                *picked = 0;
                changed = true;
            }
            for (id, name) in &choices {
                if ui.selectable_label(*picked == *id, name).clicked() && *picked != *id {
                    *picked = *id;
                    changed = true;
                }
            }
        });
    });
    if choices.is_empty() {
        ui.colored_label(theme::SEM_WARNING, "There is no MQTT connection yet. Add one in Setup, MQTT.");
    }
    changed
}

pub struct MqttInputWidget {
    id: NodeId,
    shared: SharedState,
    hub: MqttHub,
    config: MqttInputConfig,
    /// Set when an entry is removed, for the graph to move the wires after it.
    removed: Option<usize>,
}

impl MqttInputWidget {
    pub fn new(id: NodeId, shared: SharedState, hub: MqttHub) -> Self {
        Self { id, shared, hub, config: MqttInputConfig::default(), removed: None }
    }

    #[cfg(test)]
    pub fn config(&self) -> &MqttInputConfig {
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

    fn value_of(&self, index: usize) -> f32 {
        self.shared.lock().outputs.get(index + 1).copied().unwrap_or(0.0)
    }

    fn connected(&self) -> bool {
        self.shared.lock().outputs.first().copied().unwrap_or(0.0) >= 0.5
    }
}

impl NodeWidget for MqttInputWidget {
    /// Restore the saved list before wires are attached, so wires to its
    /// ports still have ports to land on.
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        if let Ok(config) = serde_json::from_value::<MqttInputConfig>(data.clone()) {
            self.config = config;
        }
    }

    node_identity!("MQTT Input");
    fn description(&self) -> &'static str {
        "Switches and sensors from an MQTT broker as outputs. Pick a connection from the Setup, add an output in the inspector and choose the topic: a level gives a value, a switch a gate or a pulse. Topics are added and learned in Setup, MQTT."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> { vec![] }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        output_ports(&self.config.entries).iter().map(UiPortDef::from_def).collect()
    }

    fn show_port_labels(&self) -> bool { true }
    fn layout(&self) -> crate::widgets::nodes::node::NodeLayout {
        let ports = self.ui_outputs();
        crate::widgets::nodes::node::NodeLayout::STANDARD
            .with_gutters(0.0, crate::widgets::nodes::node::label_gutter(ports.iter().map(|p| p.def.name.as_str())))
    }
    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 24.0 }

    fn take_removed_port(&mut self) -> Option<(PortDir, usize)> {
        self.removed.take().map(|i| (PortDir::Output, i + 1))
    }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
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
        let topics = self.hub.topic_choices(self.config.connection);
        for (i, entry) in self.config.entries.iter().enumerate() {
            ui.horizontal(|ui| {
                match topics.iter().find(|t| t.0 == entry.topic) {
                    Some((_, name, _)) => ui.colored_label(theme::TEXT_DIM, name),
                    None => ui.colored_label(theme::SEM_WARNING, "no topic"),
                };
                ui.add(egui::ProgressBar::new(self.value_of(i).clamp(0.0, 1.0)).desired_width(40.0 * zoom).desired_height(6.0 * zoom));
            });
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        let mut changed = false;
        let mut connection = self.config.connection;
        if connection_picker(ui, ("mqtt_in_connection", self.id.0), &mut connection, &self.hub) {
            self.config.connection = connection;
            // The topics of another connection are other topics.
            for e in &mut self.config.entries {
                e.topic = 0;
            }
            changed = true;
        }
        let topics = self.hub.topic_choices(self.config.connection);
        if self.config.connection != 0 && topics.is_empty() {
            ui.colored_label(theme::SEM_WARNING, "This connection has no topics yet. Add or learn them in Setup, MQTT.");
        }

        ui.add_space(4.0);
        setup_ui::section(ui, "Outputs");
        let mut remove: Option<usize> = None;
        for (i, entry) in self.config.entries.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                let hint = format!("out {}", i + 1);
                changed |= ui.add(egui::TextEdit::singleline(&mut entry.name).hint_text(hint).desired_width(90.0)).changed();
                let current = topics.iter().find(|t| t.0 == entry.topic).map_or("(topic)".to_string(), |t| t.1.clone());
                egui::ComboBox::from_id_salt(("mqtt_in_topic", entry.id)).selected_text(current).width(130.0).show_ui(ui, |ui| {
                    for (id, name, binary) in &topics {
                        if ui.selectable_label(entry.topic == *id, name).clicked() && entry.topic != *id {
                            entry.topic = *id;
                            entry.mode = InMode::default_for(*binary);
                            if entry.name.is_empty() {
                                entry.name.clone_from(name);
                            }
                            changed = true;
                        }
                    }
                });
                egui::ComboBox::from_id_salt(("mqtt_in_mode", entry.id)).selected_text(entry.mode.label()).show_ui(ui, |ui| {
                    for m in InMode::ALL {
                        if ui.selectable_label(entry.mode == m, m.label()).clicked() && entry.mode != m {
                            entry.mode = m;
                            changed = true;
                        }
                    }
                });
                if setup_ui::delete_button(ui, "Delete this output") {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.remove_entry(i);
            changed = false;
        }
        if self.config.entries.len() < MAX_ENTRIES && setup_ui::add_button(ui, "Add output") {
            let id = next_id(self.config.entries.iter().map(|e| e.id));
            self.config.entries.push(InEntry { id, name: String::new(), topic: 0, mode: InMode::Value });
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

    fn widget() -> MqttInputWidget {
        MqttInputWidget::new(NodeId(4), new_shared_state(0, 33), MqttHub::idle())
    }

    #[test]
    fn the_list_comes_back_from_the_saved_form_with_its_ports() {
        let mut w = widget();
        w.restore_from_save(
            Some(&serde_json::json!({ "connection": 2, "entries": [
                { "id": 1, "name": "Switch", "topic": 1, "mode": "gate" },
                { "id": 2, "topic": 2, "mode": "trigger_press" }] })),
            &[],
        );
        let names: Vec<String> = w.ui_outputs().into_iter().map(|p| p.def.name).collect();
        assert_eq!(names, ["connected", "Switch", "out 2"]);
        assert_eq!(w.ui_outputs()[2].def.port_type, PortType::Logic);
        assert_eq!(w.config().connection, 2);
    }

    #[test]
    fn removing_an_entry_names_the_output_port_that_went() {
        let mut w = widget();
        w.config.entries.push(InEntry { id: 1, name: String::new(), topic: 0, mode: InMode::Value });
        w.remove_entry(0);
        assert_eq!(w.take_removed_port(), Some((PortDir::Output, 1)));
        assert_eq!(w.take_removed_port(), None);
        assert!(w.shared.lock().pending_config.is_some(), "the engine is told");
    }
}
