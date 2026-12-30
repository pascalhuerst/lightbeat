use crate::engine::types::*;
use crate::engine::nodes::io::status::{bind_controller, level};
use crate::input_controller::{InputBindingMode, SharedControllers};

/// Display state mirrored to the widget.
pub struct InputControllerDisplay {
    pub controller_id: u32,
    pub controller_name: String,
    /// Per-output (name, port_type, current value) — UI uses this to label
    /// outputs and show meters. Order matches ProcessNode outputs.
    pub outputs: Vec<(String, PortType, f32)>,
    /// Per-input (name, port_type) — for kinds that support graph → device
    /// feedback (BCF2000). Empty for input-only kinds. Order matches
    /// ProcessNode inputs.
    pub feedback_inputs: Vec<(String, PortType)>,
}

/// Per-input cached state for trigger detection.
#[derive(Default, Clone, Copy)]
struct InputCache {
    prev_value: f32,
}

pub struct InputControllerProcessNode {
    id: NodeId,
    /// Bound controller id (0 = none selected).
    controller_id: u32,
    /// Output port layout: "connected" at 0, the "any change" trigger at 1,
    /// then one port per learned input.
    outputs: Vec<PortDef>,
    /// Input port layout — only populated for feedback-capable controllers
    /// (BCF2000). Order matches the learned inputs; writes are forwarded to
    /// `ControllerRuntime.out_values` which the MIDI feedback worker sends
    /// back to the device.
    inputs: Vec<PortDef>,
    /// Pending graph → device values, mirrored from `write_input` into
    /// shared `out_values` every tick.
    input_values: Vec<f32>,
    /// For each feedback input port, the index into `c.inputs` (i.e. into
    /// the controller's mapping list) it corresponds to. Mappings with
    /// `disable_feedback = true` are omitted, so this is shorter than
    /// `c.inputs` whenever the user has hidden some.
    feedback_input_mapping_idx: Vec<usize>,
    /// Output values for the learned inputs (parallel to inputs[]).
    output_values: Vec<f32>,
    /// Output values from the previous tick — used to detect changes.
    prev_output_values: Vec<f32>,
    /// True for one tick whenever any output value changed.
    any_changed: bool,
    /// True while the bound controller has a live hardware session.
    connected: bool,
    /// Cached previous values for trigger-edge detection.
    cache: Vec<InputCache>,
    /// Snapshot of current display info (for `update_display`).
    /// Includes the "any change" entry as the first element.
    display_name: String,
    /// Shared input controller state.
    controllers: SharedControllers,
    /// Whether the bound controller supports graph → device feedback.
    /// Updated each tick. Drives the presence of input ports.
    has_feedback: bool,
}

impl InputControllerProcessNode {
    pub fn new(id: NodeId, controllers: SharedControllers) -> Self {
        Self {
            id,
            controller_id: 0,
            outputs: base_outputs(),
            inputs: Vec::new(),
            input_values: Vec::new(),
            feedback_input_mapping_idx: Vec::new(),
            output_values: Vec::new(),
            prev_output_values: Vec::new(),
            any_changed: false,
            connected: false,
            cache: Vec::new(),
            display_name: String::new(),
            controllers,
            has_feedback: false,
        }
    }
}

impl ProcessNode for InputControllerProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Input Controller" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn write_input(&mut self, port_index: usize, value: f32) {
        if let Some(slot) = self.input_values.get_mut(port_index) {
            *slot = value;
        }
    }

    fn process(&mut self) {
        let mut state = self.controllers.lock();
        let Some(c) = bind_controller(
            &mut state, self.controller_id, |_| true,
            &mut self.display_name, &mut self.connected,
        ) else {
            self.output_values.fill(0.0);
            self.any_changed = false;
            self.prev_output_values.clear();
            self.display_name.clear();
            if self.outputs.len() != 2 || self.outputs[1].name != "any change" {
                self.outputs = base_outputs();
            }
            self.inputs.clear();
            self.input_values.clear();
            self.feedback_input_mapping_idx.clear();
            self.has_feedback = false;
            return;
        };

        self.has_feedback = c.kind.has_feedback();

        // Rebuild output port layout if the input set changed.
        let n = c.inputs.len();
        let expected_out_len = n + 2;
        let out_layout_changed = self.outputs.len() != expected_out_len
            || self.outputs.iter().skip(2).zip(c.inputs.iter())
                .any(|(p, i)| p.name != i.name || p.port_type != port_type_for(i));
        if out_layout_changed {
            self.outputs = output_ports(c.inputs.iter().map(|i| (i.name.as_str(), port_type_for(i))));
            self.output_values = vec![0.0; n];
            self.prev_output_values = vec![0.0; n];
            self.cache = vec![InputCache::default(); n];
        }

        // Feedback inputs: only expose a port per mapping where feedback is
        // NOT disabled; skip mappings the user has silenced.
        let desired_mapping: Vec<usize> = if self.has_feedback {
            c.inputs.iter().enumerate()
                .filter(|(_, i)| !i.disable_feedback)
                .map(|(idx, _)| idx)
                .collect()
        } else {
            Vec::new()
        };
        let in_layout_changed = desired_mapping != self.feedback_input_mapping_idx
            || self.inputs.len() != desired_mapping.len()
            || self.inputs.iter().zip(desired_mapping.iter())
                .any(|(p, &idx)| {
                    let i = &c.inputs[idx];
                    p.name != i.name || p.port_type != feedback_type_for(i)
                });
        if in_layout_changed {
            self.inputs = grouped_ports(desired_mapping.iter().map(|&idx| {
                let i = &c.inputs[idx];
                (i.name.as_str(), feedback_type_for(i))
            }));
            self.input_values = vec![0.0; desired_mapping.len()];
            self.feedback_input_mapping_idx = desired_mapping;
        }

        // Forward pending graph → device values into shared out_values so
        // the MIDI feedback worker thread picks them up. Only for mappings
        // that have a feedback port wired, and only when the debug panel
        // hasn't taken manual control. Mappings with `disable_feedback` are
        // skipped entirely — the worker won't re-emit for them either.
        if self.has_feedback && !c.debug_feedback_override {
            for (port_idx, &mapping_idx) in self.feedback_input_mapping_idx.iter().enumerate() {
                if let (Some(v), Some(slot)) = (
                    self.input_values.get(port_idx),
                    c.out_values.get_mut(mapping_idx),
                ) {
                    *slot = *v;
                }
            }
        }

        // Compute outputs by mode.
        for (idx, input) in c.inputs.iter().enumerate() {
            let raw = c.values.get(idx).copied().unwrap_or(0.0);
            let prev = self.cache[idx].prev_value;
            let out = match input.mode {
                InputBindingMode::Value => raw,
                InputBindingMode::Button => level(raw > 0.5),
                InputBindingMode::TriggerOnPress => {
                    if raw > 0.5 && prev <= 0.5 { 1.0 } else { 0.0 }
                }
                InputBindingMode::TriggerOnRelease => {
                    if raw <= 0.5 && prev > 0.5 { 1.0 } else { 0.0 }
                }
            };
            self.output_values[idx] = out;
            self.cache[idx].prev_value = raw;
        }

        self.any_changed = self.output_values.iter()
            .zip(self.prev_output_values.iter())
            .any(|(cur, prev)| cur != prev);
        self.prev_output_values.copy_from_slice(&self.output_values);
    }

    fn read_output(&self, pi: usize) -> f32 {
        match pi {
            0 => level(self.connected),
            1 => level(self.any_changed),
            _ => self.output_values.get(pi - 2).copied().unwrap_or(0.0),
        }
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({
            "controller_id": self.controller_id,
        }))
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Some(id) = data.get("controller_id").and_then(|v| v.as_u64()) {
            self.controller_id = id as u32;
            self.outputs.clear();
            self.inputs.clear();
            self.input_values.clear();
            self.output_values.clear();
            self.cache.clear();
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        // Built here, not in `process`: the strings are only read once per
        // UI sync and cloning them every tick dominated this node's cost.
        let outputs = self
            .outputs
            .iter()
            .enumerate()
            .map(|(i, p)| (p.name.clone(), p.port_type, self.read_output(i)))
            .collect();
        let feedback_inputs = self
            .inputs
            .iter()
            .map(|p| (p.name.clone(), p.port_type))
            .collect();
        shared.display = Some(Box::new(InputControllerDisplay {
            controller_id: self.controller_id,
            controller_name: self.display_name.clone(),
            outputs,
            feedback_inputs,
        }));
    }
}

/// The ports every layout starts with, ahead of the learned inputs.
/// `connected` and `any change` are the node's own pair and stand together,
/// so `connected` is not set apart here as it is on the other hardware nodes.
pub fn base_outputs() -> Vec<PortDef> {
    vec![PortDef::new("connected", PortType::Logic), PortDef::new("any change", PortType::Logic)]
}

/// The ports of a list of learned inputs, in groups by their names.
pub fn grouped_ports<'a>(learned: impl Iterator<Item = (&'a str, PortType)>) -> Vec<PortDef> {
    let learned: Vec<_> = learned.collect();
    let leads = group_leads(&learned.iter().map(|(name, _)| *name).collect::<Vec<_>>());
    learned.iter().zip(leads).map(|((name, port_type), leads)| PortDef::new(*name, *port_type).leads(leads)).collect()
}

/// The outputs of a controller: the node's own two, then the learned inputs.
pub fn output_ports<'a>(learned: impl Iterator<Item = (&'a str, PortType)>) -> Vec<PortDef> {
    base_outputs().into_iter().chain(grouped_ports(learned)).collect()
}

/// What a name has in common with its neighbours: the name without its last
/// number ("Pad r1c3" and "Pad r1c8" share "pad r1c", "Enc 2 Push" and "Enc 5
/// Push" share "enc  push"), or its first word when it has no number ("Top
/// Up", "Top Mixer").
fn stem(name: &str) -> String {
    let lower = name.to_lowercase();
    let Some(end) = lower.rfind(|c: char| c.is_ascii_digit()) else {
        return lower.split_whitespace().next().unwrap_or("").to_string();
    };
    let start = lower[..end].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + lower[i..].chars().next().map_or(1, char::len_utf8));
    format!("{}{}", &lower[..start], &lower[end + 1..])
}

/// Which names start a group: the first, and every one whose stem differs
/// from the name before it. Names that share theirs with no neighbour are
/// kept together instead of standing one by one.
pub fn group_leads(names: &[&str]) -> Vec<bool> {
    let stems: Vec<String> = names.iter().map(|n| stem(n)).collect();
    let starts = |i: usize| i == 0 || stems[i] != stems[i - 1];
    let alone = |i: usize| starts(i) && (i + 1 == stems.len() || stems[i + 1] != stems[i]);
    (0..stems.len()).map(|i| starts(i) && !(i > 0 && alone(i) && alone(i - 1))).collect()
}

/// The type of a learned input's port, for both halves of the node.
pub fn port_type_for(input: &crate::input_controller::LearnedInput) -> PortType {
    if input.is_button() {
        PortType::Logic
    } else if input.source.wraps() {
        PortType::Phase
    } else {
        PortType::Untyped
    }
}

/// The type of the port that lights an input's LED. A button's LED takes a
/// state as well as a level (the Launchpad's have four), so it is not typed.
pub fn feedback_type_for(input: &crate::input_controller::LearnedInput) -> PortType {
    if input.is_button() { PortType::Any } else { port_type_for(input) }
}

#[cfg(test)]
mod port_type_tests {
    use super::*;
    use crate::input_controller::{InputSource, LearnedInput};
    use crate::input_controller::midi::MidiSource;
    use crate::input_controller::x1::{X1ButtonId, X1EncoderId, X1PotId, X1Source};

    #[test]
    fn an_endless_x1_encoder_is_a_phase_and_everything_that_stops_is_a_number() {
        let input = |source, mode| LearnedInput { id: 1, name: String::new(), source, mode, disable_feedback: false };
        let x1 = |s| port_type_for(&input(InputSource::X1(s), InputBindingMode::Value));
        assert_eq!(x1(X1Source::Encoder(X1EncoderId::Deck1Browse)), PortType::Phase);
        assert_eq!(x1(X1Source::Pot(X1PotId::Deck1DryWet)), PortType::Untyped);
        assert_eq!(x1(X1Source::Button(X1ButtonId::Deck1On)), PortType::Logic);
        // A MIDI relative encoder is added up between 0 and 1 and stops there.
        let midi = |s| port_type_for(&input(InputSource::Midi(s), InputBindingMode::Value));
        assert_eq!(midi(MidiSource::CcRelative { channel: 1, controller: 14 }), PortType::Untyped);
        assert_eq!(midi(MidiSource::Cc { channel: 1, controller: 14 }), PortType::Untyped);
    }

    #[test]
    fn ports_fall_into_groups_by_what_their_names_share() {
        let pads: Vec<String> = (1..=2).flat_map(|r| (1..=8).map(move |c| format!("Pad r{r}c{c}"))).collect();
        let mut names: Vec<&str> = pads.iter().map(String::as_str).collect();
        names.extend(["Side 1", "Side 2", "Top Up", "Top Down", "Play", "Stop", "Shift", "Enc 1 Push", "Enc 12 Push"]);
        let leads: Vec<&str> = names.iter().zip(group_leads(&names)).filter(|(_, l)| *l).map(|(n, _)| *n).collect();
        assert_eq!(leads, ["Pad r1c1", "Pad r2c1", "Side 1", "Top Up", "Play", "Enc 1 Push"]);
        assert!(group_leads(&[]).is_empty());
        // The node's own pair comes first and the first learned input starts anew.
        let out = output_ports([("Fader 1", PortType::Untyped), ("Fader 2", PortType::Untyped)].into_iter());
        assert_eq!(out.iter().map(|p| (p.name.as_str(), p.apart, p.leads)).collect::<Vec<_>>(), [
            ("connected", false, false), ("any change", false, false), ("Fader 1", false, true), ("Fader 2", false, false),
        ]);
    }

    #[test]
    fn a_control_read_as_a_button_or_a_trigger_is_logic_and_its_led_takes_anything() {
        let pad = |mode| LearnedInput {
            id: 1,
            name: String::new(),
            source: InputSource::Midi(MidiSource::NoteVelocity { channel: 1, note: 0 }),
            mode,
            disable_feedback: false,
        };
        assert_eq!(port_type_for(&pad(InputBindingMode::Value)), PortType::Untyped);
        assert_eq!(feedback_type_for(&pad(InputBindingMode::Value)), PortType::Untyped);
        for mode in [InputBindingMode::Button, InputBindingMode::TriggerOnPress, InputBindingMode::TriggerOnRelease] {
            assert_eq!(port_type_for(&pad(mode)), PortType::Logic);
            assert_eq!(feedback_type_for(&pad(mode)), PortType::Any);
        }
    }
}
