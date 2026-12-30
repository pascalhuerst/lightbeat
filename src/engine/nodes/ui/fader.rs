use crate::engine::nodes::ui::common::MouseOverrideMode;
use crate::engine::param_spec::IntParam;
use crate::engine::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaderOrientation {
    Vertical,
    Horizontal,
    /// Round, turned by dragging up and down.
    Knob,
}

/// The order of the "Orientation" dropdown; saved settings go by position.
pub const ORIENTATIONS: [(FaderOrientation, &str); 3] = [
    (FaderOrientation::Vertical, "Vertical"),
    (FaderOrientation::Horizontal, "Horizontal"),
    (FaderOrientation::Knob, "Knob"),
];

/// 0 leaves the fader continuous; from 2 on it has that many positions.
const STEPS: IntParam = IntParam::new("Steps", 0, 64).at_least(0);

/// The nearest of `steps` evenly spread positions to `value` (0..1), and its
/// number counted from 0. None while the fader is continuous.
pub fn step_of(value: f32, steps: usize) -> Option<(f32, usize)> {
    if steps < 2 {
        return None;
    }
    let last = (steps - 1) as f32;
    let index = (value.clamp(0.0, 1.0) * last).round();
    Some((index / last, index as usize))
}

impl FaderOrientation {
    pub fn from_str(s: &str) -> Self {
        match s {
            "horizontal" => FaderOrientation::Horizontal,
            _ => FaderOrientation::Vertical,
        }
    }
}

/// The order of the "Mouse override" dropdown; saved settings go by position.
pub const MOUSE_OVERRIDE_ORDER: [MouseOverrideMode; 4] = [
    MouseOverrideMode::No,
    MouseOverrideMode::ClearOnReset,
    MouseOverrideMode::PickupDecrease,
    MouseOverrideMode::PickupIncrease,
];

pub struct FaderDisplay {
    pub name: String,
    pub orientation: FaderOrientation,
    /// Currently-emitted value.
    pub output: f32,
    /// Input signal value (only meaningful when inputs_enabled).
    pub input: f32,
    pub inputs_enabled: bool,
    pub mouse_override: MouseOverrideMode,
    pub override_active: bool,
    pub override_value: f32,
    pub bipolar: bool,
    /// Where the fader stands, 0..1, on a step when it has steps. The output
    /// is then the step's number, so the two differ.
    pub position: f32,
    pub steps: usize,
}

pub struct FaderProcessNode {
    id: NodeId,
    name: String,
    orientation: FaderOrientation,
    /// Local mouse-driven value when inputs are disabled.
    mouse_value: f32,
    /// Incoming input signal value.
    input_value: f32,
    prev_input_value: f32,
    /// When Some, user has overridden the input-driven value.
    override_value: Option<f32>,
    /// Computed output each tick.
    output: f32,

    inputs_enabled: bool,
    mouse_override: MouseOverrideMode,
    bipolar: bool,
    steps: usize,
    /// Where the fader stands, 0..1; `output` is this or the step's number.
    position: f32,

    inputs: Vec<PortDef>,
    outputs: Vec<PortDef>,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree.
pub fn ports_for(inputs_enabled: bool) -> (Vec<PortDef>, Vec<PortDef>) {
    let inputs = if inputs_enabled { vec![PortDef::new("in", PortType::Untyped)] } else { Vec::new() };
    (inputs, vec![PortDef::new("out", PortType::Untyped)])
}

impl FaderProcessNode {
    pub fn new(id: NodeId) -> Self {
        Self {
            id,
            name: String::new(),
            orientation: FaderOrientation::Vertical,
            mouse_value: 0.0,
            input_value: 0.0,
            prev_input_value: 0.0,
            override_value: None,
            output: 0.0,
            inputs_enabled: false,
            mouse_override: MouseOverrideMode::No,
            bipolar: false,
            steps: 0,
            position: 0.0,
            inputs: Vec::new(),
            outputs: ports_for(false).1,
        }
    }

    /// The one place the input port appears or goes away, for both a changed
    /// param and a file saved before the setting was a param.
    fn set_inputs_enabled(&mut self, enabled: bool) {
        if enabled == self.inputs_enabled { return; }
        self.inputs_enabled = enabled;
        self.rebuild_ports();
        if !enabled {
            self.override_value = None;
            self.input_value = 0.0;
            self.prev_input_value = 0.0;
        }
    }

    fn rebuild_ports(&mut self) {
        self.inputs = ports_for(self.inputs_enabled).0;
    }
}

impl ProcessNode for FaderProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Fader" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn write_input(&mut self, port_index: usize, value: f32) {
        if port_index == 0 { self.input_value = value; }
    }

    fn read_input(&self, port_index: usize) -> f32 {
        if port_index == 0 { self.input_value } else { 0.0 }
    }

    fn process(&mut self) {
        // Pickup-style reset: if override active and input crosses it, clear.
        if self.inputs_enabled && self.mouse_override.allows_override()
            && let Some(ov) = self.override_value
                && self.mouse_override.should_clear(self.prev_input_value, self.input_value, ov) {
                    self.override_value = None;
                }
        self.prev_input_value = self.input_value;

        let raw = if !self.inputs_enabled {
            self.mouse_value
        } else if let Some(ov) = self.override_value {
            ov
        } else {
            self.input_value
        };
        // With steps the output is the step's number, ready to address a
        // scene or a row; an input signal is taken as 0..1 over the steps.
        (self.position, self.output) = match step_of(raw, self.steps) {
            Some((position, index)) => (position, index as f32),
            None => (raw, raw),
        };
    }

    fn read_output(&self, pi: usize) -> f32 {
        if pi == 0 { self.output } else { 0.0 }
    }

    fn non_promotable_params(&self) -> &'static [&'static str] {
        &["Input enabled"]
    }

    fn hand_controls(&self) -> Vec<HandControl> {
        vec![HandControl::level("value")]
    }

    /// What the fader shows under the mouse: the override when an input is
    /// driving it and the mouse may override, the stored value otherwise.
    fn hand_value(&self, _index: usize) -> f32 {
        let raw = if self.inputs_enabled && self.mouse_override.allows_override() {
            self.override_value.unwrap_or(self.input_value)
        } else {
            self.mouse_value
        };
        step_of(raw, self.steps).map_or(raw, |(position, _)| position)
    }

    /// The drag of the widget: the stored value without an input, an override
    /// with one that allows it, and nothing where the mouse is not sensed.
    fn set_hand_control(&mut self, _index: usize, value: f32) {
        let value = value.clamp(0.0, 1.0);
        let value = step_of(value, self.steps).map_or(value, |(position, _)| position);
        if !self.inputs_enabled {
            self.mouse_value = value;
        } else if self.mouse_override.allows_override() {
            self.override_value = Some(value);
        }
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Choice {
                name: "Orientation".into(),
                value: ORIENTATIONS.iter().position(|(o, _)| *o == self.orientation).unwrap_or(0),
                options: ORIENTATIONS.iter().map(|(_, label)| (*label).into()).collect(),
            },
            ParamDef::Bool { name: "Input enabled".into(), value: self.inputs_enabled },
            ParamDef::Choice {
                name: "Mouse override".into(),
                value: MOUSE_OVERRIDE_ORDER.iter().position(|m| *m == self.mouse_override).unwrap_or(0),
                options: MOUSE_OVERRIDE_ORDER.iter().map(|m| m.label().into()).collect(),
            },
            ParamDef::Bool { name: "Bipolar".into(), value: self.bipolar },
            STEPS.def(self.steps as i64),
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => {
                self.orientation = ORIENTATIONS.get(value.as_usize()).map_or(FaderOrientation::Vertical, |(o, _)| *o);
            }
            1 => self.set_inputs_enabled(value.as_usize() != 0),
            2 => {
                self.mouse_override = MOUSE_OVERRIDE_ORDER
                    .get(value.as_usize())
                    .copied()
                    .unwrap_or(MouseOverrideMode::No);
            }
            3 => self.bipolar = value.as_usize() != 0,
            4 => self.steps = STEPS.apply(&value).min(STEPS.max) as usize,
            _ => {}
        }
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({
            "name": self.name,
            "mouse_value": self.mouse_value,
            "override_value": self.override_value,
        }))
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Some(n) = data.get("name").and_then(|v| v.as_str()) {
            self.name = n.to_string();
        }
        // Settings that were once kept here and are params now; only files
        // saved before that carry them.
        if let Some(s) = data.get("orientation").and_then(|v| v.as_str()) {
            self.orientation = FaderOrientation::from_str(s);
        }
        if let Some(v) = data.get("mouse_value").and_then(|v| v.as_f64()) {
            self.mouse_value = (v as f32).clamp(0.0, 1.0);
        }
        if let Some(b) = data.get("inputs_enabled").and_then(|v| v.as_bool()) {
            self.set_inputs_enabled(b);
        }
        if let Some(s) = data.get("mouse_override").and_then(|v| v.as_str()) {
            self.mouse_override = MouseOverrideMode::from_str(s);
        }
        if let Some(b) = data.get("bipolar").and_then(|v| v.as_bool()) {
            self.bipolar = b;
        }
        // Override value: null/missing -> None; number -> Some(v).
        if let Some(ov) = data.get("override_value") {
            self.override_value = ov.as_f64().map(|f| (f as f32).clamp(0.0, 1.0));
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(FaderDisplay {
            name: self.name.clone(),
            orientation: self.orientation,
            output: self.output,
            input: self.input_value,
            inputs_enabled: self.inputs_enabled,
            mouse_override: self.mouse_override,
            override_active: self.override_value.is_some(),
            override_value: self.override_value.unwrap_or(0.0),
            bipolar: self.bipolar,
            position: self.position,
            steps: self.steps,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hand_control_does_what_a_drag_does() {
        let mut f = FaderProcessNode::new(NodeId(1));
        assert_eq!(f.hand_controls(), vec![HandControl::level("value")]);
        f.set_hand_control(0, 0.4);
        f.process();
        assert_eq!(f.read_output(0), 0.4);
        // With an input and no override allowed the mouse is not sensed.
        f.set_param(1, ParamValue::Bool(true));
        f.set_hand_control(0, 0.9);
        f.write_input(0, 0.2);
        f.process();
        assert_eq!(f.read_output(0), 0.2);
        // With the override allowed it takes over, and reads back as the override.
        f.set_param(2, ParamValue::Choice(1));
        f.set_hand_control(0, 0.9);
        f.process();
        assert_eq!((f.read_output(0), f.hand_value(0)), (0.9, 0.9));
    }

    #[test]
    fn with_steps_the_fader_stands_on_a_step_and_outputs_its_number() {
        assert_eq!(step_of(0.6, 0), None);
        assert_eq!(step_of(0.6, 1), None);
        assert_eq!(step_of(0.6, 5), Some((0.5, 2)));
        assert_eq!(step_of(0.9, 5), Some((1.0, 4)));
        let mut f = FaderProcessNode::new(NodeId(1));
        f.set_param(4, ParamValue::Int(4));
        f.set_hand_control(0, 0.4);
        f.process();
        assert_eq!(f.read_output(0), 1.0);
        assert!((f.hand_value(0) - 1.0 / 3.0).abs() < 1e-6, "a mapping reads the step's place back");
        f.set_hand_control(0, 1.0);
        f.process();
        assert_eq!(f.read_output(0), 3.0);
        // A wired input is spread over the steps too.
        f.set_param(1, ParamValue::Bool(true));
        f.write_input(0, 0.7);
        f.process();
        assert_eq!(f.read_output(0), 2.0);
        // Back to continuous.
        f.set_param(4, ParamValue::Int(0));
        f.process();
        assert_eq!(f.read_output(0), 0.7);
        // The knob is the third look of the same control.
        f.set_param(0, ParamValue::Choice(2));
        assert!(matches!(&f.params()[0], ParamDef::Choice { value: 2, options, .. } if options.len() == 3));
    }

    #[test]
    fn save_load_round_trip() {
        let mut a = FaderProcessNode::new(NodeId(1));
        a.load_data(&serde_json::json!({ "name": "Master", "mouse_value": 0.25, "override_value": 0.75 }));
        a.set_param(0, ParamValue::Choice(1));
        a.set_param(1, ParamValue::Bool(true));
        a.set_param(2, ParamValue::Choice(3));
        a.set_param(3, ParamValue::Bool(true));
        let saved = a.save_data().unwrap();
        assert_eq!(saved, serde_json::json!({ "name": "Master", "mouse_value": 0.25, "override_value": 0.75 }));
        // The settings travel as params, in the order the node lists them.
        let params = a.params();
        let mut b = FaderProcessNode::new(NodeId(2));
        b.load_data(&saved);
        for (i, p) in params.iter().enumerate() { b.set_param(i, p.as_value()); }
        assert_eq!(b.save_data().unwrap(), saved);
        assert_eq!(b.params().iter().map(|p| format!("{:?}", p.as_value())).collect::<Vec<_>>(),
                   params.iter().map(|p| format!("{:?}", p.as_value())).collect::<Vec<_>>());
        assert_eq!(b.inputs().len(), 1);
    }

    #[test]
    fn a_fader_saved_with_its_settings_in_the_config_comes_back_with_them() {
        let mut f = FaderProcessNode::new(NodeId(1));
        f.load_data(&serde_json::json!({
            "name": "Master",
            "orientation": "horizontal",
            "mouse_value": 0.25,
            "inputs_enabled": true,
            "mouse_override": "pickup_increase",
            "bipolar": true,
            "override_value": 0.75,
        }));
        let p = f.params();
        assert!(matches!(&p[0], ParamDef::Choice { value: 1, .. }));
        assert!(matches!(&p[1], ParamDef::Bool { value: true, .. }));
        assert!(matches!(&p[2], ParamDef::Choice { value: 3, .. }));
        assert!(matches!(&p[3], ParamDef::Bool { value: true, .. }));
        assert_eq!(f.inputs().len(), 1);
        // Written back out, the old keys are gone.
        let out = f.save_data().unwrap();
        assert!(out.get("orientation").is_none() && out.get("bipolar").is_none());
        assert_eq!(out["override_value"], serde_json::json!(0.75));
    }
}
