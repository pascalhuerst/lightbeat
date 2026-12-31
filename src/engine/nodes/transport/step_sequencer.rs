use serde::{Deserialize, Serialize};

use crate::engine::types::*;

const DEFAULT_STEPS: usize = 8;

/// The colours of the `lights` output: a step that is off, one that is fully
/// on, and the step being played. The defaults read on a pad that only has a
/// red and a green LED: green for the pattern, red for the position, and the
/// two together (yellow) where the position stands on a set step.
pub type Lights = [[f32; 3]; 3];
pub const DEFAULT_LIGHTS: Lights = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
pub const LIGHT_NAMES: [&str; 3] = ["Off", "On", "Playing"];

/// The colour of one step: between off and on by its value, and the playing
/// colour laid over it channel by channel, so a set step still shows under
/// the position.
pub fn light(lights: &Lights, value: f32, playing: bool) -> [f32; 3] {
    let [off, on, play] = lights;
    let v = value.clamp(0.0, 1.0);
    std::array::from_fn(|c| {
        let own = off[c] + (on[c] - off[c]) * v;
        if playing { own.max(play[c]) } else { own }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepMode {
    /// Single Phase input — step index = floor(phase * num_steps).
    Phase,
    /// Single Logic input — current step advances by one on each rising edge.
    Trigger,
    /// Single number input — the step with that number, counted from 0.
    Index,
}

impl StepMode {
    pub const ALL: [Self; 3] = [Self::Phase, Self::Trigger, Self::Index];
    pub fn label(&self) -> &'static str {
        match self {
            StepMode::Phase => "Phase",
            StepMode::Trigger => "Trigger",
            StepMode::Index => "Index",
        }
    }

    /// The word the mode is saved as.
    fn key(&self) -> &'static str {
        match self {
            StepMode::Phase => "phase",
            StepMode::Trigger => "trigger",
            StepMode::Index => "index",
        }
    }
    pub fn to_index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Self::Phase)
    }
}

/// Display state for the UI.
/// The sequence as saved. Each key is optional so a partial update only
/// touches what it names.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StepSequencerConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    values: Option<Vec<f32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lights: Option<Lights>,
}

impl StepSequencerConfig {
    /// Malformed data loads as an empty update, which changes nothing.
    pub fn from_value(v: &serde_json::Value) -> Self {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }

    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// An update that only changes the colours of the lights.
    pub fn lights_only(lights: Lights) -> Self {
        Self { lights: Some(lights), ..Self::default() }
    }

    pub fn steps(&self) -> Option<usize> {
        self.values.as_ref().map(|v| v.len()).filter(|n| *n > 0)
    }

    pub fn step_mode(&self) -> Option<StepMode> {
        self.mode.as_deref().map(|m| StepMode::ALL.into_iter().find(|mode| mode.key() == m).unwrap_or(StepMode::Phase))
    }

    pub fn lights(&self) -> Option<Lights> {
        self.lights
    }
}

pub struct StepSequencerDisplay {
    pub values: Vec<f32>,
    pub current_step: usize,
    pub active: bool,
    pub mode: StepMode,
}

pub struct StepSequencerProcessNode {
    id: NodeId,
    values: Vec<f32>,
    current_step: usize,
    prev_step: Option<usize>,
    active: bool,
    mode: StepMode,
    /// Phase mode: most recent phase 0..1.
    phase_in: f32,
    /// Index mode: the number last asked for.
    index_in: f32,
    /// Trigger mode: most recent input value (rising-edge detected).
    trigger_in: f32,
    prev_trigger_in: f32,
    /// Trigger mode: rising edge resets to step 0 and re-arms so the next
    /// trigger fires step 0 again.
    reset_in: f32,
    prev_reset_in: f32,
    trigger_out: f32,
    /// The lanes of the `toggle` bus and whether each was high last tick. A
    /// lane starts as "was high", so it must be seen low before a rise
    /// counts: whatever a source shows when the project starts (a button
    /// reported as held, a level that happens to be up) is not a press.
    toggle_in: Vec<f32>,
    toggle_was_high: Vec<bool>,
    lights: Lights,
    inputs: Vec<PortDef>,
    outputs: Vec<PortDef>,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree.
///
/// `toggle` and `lights` are buses with one lane per step, so a row of
/// buttons sets the pattern and a row of LEDs shows it with one wire each.
pub fn ports_for(mode: StepMode, steps: usize) -> (Vec<PortDef>, Vec<PortDef>) {
    let mut inputs = match mode {
        StepMode::Phase => vec![PortDef::new("phase", PortType::Phase)],
        StepMode::Trigger => vec![
            PortDef::new("trigger", PortType::Logic),
            PortDef::new("reset", PortType::Logic),
        ],
        StepMode::Index => vec![PortDef::new("index", PortType::Untyped)],
    };
    inputs.push(PortDef::new("toggle", PortType::Any).with_lanes(steps).apart());
    (
        inputs,
        vec![
            PortDef::new("trigger", PortType::Logic),
            PortDef::new("out", PortType::Untyped),
            PortDef::new("step", PortType::Untyped),
            PortDef::new("lights", PortType::Color).with_lanes(steps).apart(),
        ],
    )
}

/// Float channels of the outputs before the `lights` bus.
const OWN_OUTPUTS: usize = 3;

impl StepSequencerProcessNode {
    pub fn new(id: NodeId) -> Self {
        let mut node = Self {
            id,
            values: vec![0.0; DEFAULT_STEPS],
            current_step: 0,
            prev_step: None,
            active: false,
            mode: StepMode::Phase,
            phase_in: 0.0,
            index_in: 0.0,
            trigger_in: 0.0,
            prev_trigger_in: 0.0,
            reset_in: 0.0,
            prev_reset_in: 0.0,
            trigger_out: 0.0,
            toggle_in: vec![0.0; DEFAULT_STEPS],
            toggle_was_high: vec![true; DEFAULT_STEPS],
            lights: DEFAULT_LIGHTS,
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        node.rebuild_ports();
        node
    }

    fn num_steps(&self) -> usize {
        self.values.len()
    }

    fn set_num_steps(&mut self, n: usize) {
        let n = n.max(1);
        self.values.resize(n, 0.0);
        self.rebuild_ports();
        if self.current_step >= n {
            self.current_step = 0;
            self.prev_step = None;
        }
    }

    fn rebuild_ports(&mut self) {
        (self.inputs, self.outputs) = ports_for(self.mode, self.values.len());
        self.toggle_in.resize(self.values.len(), 0.0);
        self.toggle_was_high.resize(self.values.len(), true);
    }

    /// Float channels of the inputs before the `toggle` bus.
    fn own_inputs(&self) -> usize {
        match self.mode {
            StepMode::Phase | StepMode::Index => 1,
            StepMode::Trigger => 2,
        }
    }

    /// A rise on a lane of `toggle` switches that step: a set step goes to 0,
    /// an empty one to full.
    fn take_toggles(&mut self) {
        for ((value, input), was_high) in self.values.iter_mut().zip(&self.toggle_in).zip(&mut self.toggle_was_high) {
            let high = *input >= 0.5;
            if high && !*was_high {
                *value = if *value > 0.0 { 0.0 } else { 1.0 };
            }
            *was_high = high;
        }
    }

    fn set_mode(&mut self, m: StepMode) {
        if m == self.mode { return; }
        self.mode = m;
        self.rebuild_ports();
        self.phase_in = 0.0;
        self.index_in = 0.0;
        self.trigger_in = 0.0;
        self.prev_trigger_in = 0.0;
        self.reset_in = 0.0;
        self.prev_reset_in = 0.0;
        self.current_step = 0;
        self.prev_step = None;
        self.active = false;
        self.trigger_out = 0.0;
    }
}

impl ProcessNode for StepSequencerProcessNode {
    // The node has buses of its own, one lane per step.
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Step Sequencer" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn read_input(&self, port_index: usize) -> f32 {
        match (self.mode, port_index) {
            (StepMode::Phase, 0) => self.phase_in,
            (StepMode::Index, 0) => self.index_in,
            (StepMode::Trigger, 0) => self.trigger_in,
            (StepMode::Trigger, 1) => self.reset_in,
            (_, i) => i.checked_sub(self.own_inputs()).and_then(|k| self.toggle_in.get(k)).copied().unwrap_or(0.0),
        }
    }

    fn write_input(&mut self, port_index: usize, value: f32) {
        match (self.mode, port_index) {
            (StepMode::Phase, 0) => {
                self.phase_in = value.rem_euclid(1.0);
                self.active = true;
            }
            (StepMode::Index, 0) => {
                self.index_in = value;
                self.active = true;
            }
            (StepMode::Trigger, 0) => {
                self.trigger_in = value;
                self.active = true;
            }
            (StepMode::Trigger, 1) => {
                self.reset_in = value;
            }
            (_, i) => {
                if let Some(slot) = i.checked_sub(self.own_inputs()).and_then(|k| self.toggle_in.get_mut(k)) {
                    *slot = value;
                }
            }
        }
    }

    fn process(&mut self) {
        // Before the early return: the pattern is set while nothing plays it.
        self.take_toggles();
        if !self.active {
            self.trigger_out = 0.0;
            return;
        }

        let new_step = match self.mode {
            StepMode::Phase => {
                let s = (self.phase_in * self.num_steps() as f32).floor() as usize;
                Some(s.min(self.num_steps() - 1))
            }
            // Rounded, so a number that is a hair off still names its step;
            // past the ends it goes round, like a phase past 1.
            StepMode::Index => Some((self.index_in.round() as i64).rem_euclid(self.num_steps() as i64) as usize),
            StepMode::Trigger => {
                let reset_edge = self.reset_in >= 0.5 && self.prev_reset_in < 0.5;
                self.prev_reset_in = self.reset_in;
                if reset_edge {
                    // Re-arm: clear prev_step so the next trigger fires step 0.
                    // Suppress trigger_out this tick — only the next trigger edge
                    // should produce a pulse.
                    self.current_step = 0;
                    self.prev_step = None;
                    self.prev_trigger_in = self.trigger_in;
                    self.trigger_out = 0.0;
                    return;
                }
                let prev = self.prev_trigger_in;
                self.prev_trigger_in = self.trigger_in;
                if self.trigger_in >= 0.5 && prev < 0.5 {
                    // First rising edge after activation lands on step 0;
                    // subsequent edges advance.
                    let next = if self.prev_step.is_none() {
                        0
                    } else {
                        (self.current_step + 1) % self.num_steps()
                    };
                    Some(next)
                } else {
                    None
                }
            }
        };

        if let Some(step) = new_step {
            if self.prev_step != Some(step) {
                self.current_step = step;
                self.trigger_out = 1.0;
                self.prev_step = Some(step);
            } else {
                self.trigger_out = 0.0;
            }
        } else {
            self.trigger_out = 0.0;
        }
    }

    fn read_output(&self, port_index: usize) -> f32 {
        match port_index {
            0 => self.trigger_out,
            1 => self.values[self.current_step],
            2 => self.current_step as f32,
            ch => {
                let (step, channel) = ((ch - OWN_OUTPUTS) / 3, (ch - OWN_OUTPUTS) % 3);
                self.values.get(step).map_or(0.0, |v| light(&self.lights, *v, self.active && step == self.current_step)[channel])
            }
        }
    }

    fn non_promotable_params(&self) -> &'static [&'static str] {
        &["Steps", "Mode"]
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Int {
                name: "Steps".into(),
                value: self.num_steps() as i64,
                min: 1,
                max: 64,
            },
            ParamDef::Choice {
                name: "Mode".into(),
                value: self.mode.to_index(),
                options: StepMode::ALL.iter().map(|m| m.label().into()).collect(),
            },
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => self.set_num_steps(value.as_i64() as usize),
            1 => self.set_mode(StepMode::from_index(value.as_i64() as usize)),
            i if i >= 100 => {
                let step = i - 100;
                if step < self.values.len() {
                    self.values[step] = value.as_f32();
                }
            }
            _ => {}
        }
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(StepSequencerConfig {
            values: Some(self.values.clone()),
            mode: Some(self.mode.key().to_string()),
            lights: Some(self.lights),
        }.to_value())
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        let cfg = StepSequencerConfig::from_value(data);
        if cfg.values.is_some() {
            // A loaded pattern is not to be changed by what the buttons show
            // at that moment.
            self.toggle_was_high.fill(true);
        }
        if let Some(lights) = cfg.lights {
            self.lights = lights;
        }
        if let Some(m) = cfg.step_mode() {
            self.set_mode(m);
        }
        if let Some(vals) = cfg.values {
            self.values = vals;
            if self.values.is_empty() {
                self.values = vec![0.0; DEFAULT_STEPS];
            }
            self.rebuild_ports();
            if self.current_step >= self.values.len() {
                self.current_step = 0;
                self.prev_step = None;
            }
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(StepSequencerDisplay {
            values: self.values.clone(),
            current_step: self.current_step,
            active: self.active,
            mode: self.mode,
        }));
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn the_hand_written_save_shape_loads_and_saves_unchanged() {
        let saved = serde_json::json!({ "values": [0.0, 0.5, 1.0, 0.25], "mode": "trigger", "lights": DEFAULT_LIGHTS });
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        n.load_data(&saved);
        assert_eq!(n.values, vec![0.0, 0.5, 1.0, 0.25]);
        assert_eq!(n.mode, StepMode::Trigger);
        assert_eq!(n.save_data(), Some(saved));
    }

    #[test]
    fn a_rise_on_a_lane_of_toggle_switches_that_step_also_while_nothing_plays() {
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        let toggle = port_base_index(n.inputs(), 1);
        assert_eq!((n.inputs()[1].name.as_str(), n.inputs()[1].lanes), ("toggle", 8));
        n.process();
        n.write_input(toggle + 2, 1.0);
        n.process();
        n.process();
        assert_eq!(n.values[2], 1.0, "held down it switches once");
        n.write_input(toggle + 2, 0.0);
        n.process();
        n.write_input(toggle + 2, 1.0);
        n.process();
        assert_eq!(n.values, vec![0.0; 8]);
        n.set_param(100 + 5, ParamValue::Float(0.3));
        n.write_input(toggle + 5, 1.0);
        n.process();
        assert_eq!(n.values[5], 0.0, "a step drawn part way counts as set");
    }

    #[test]
    fn lanes_that_are_high_when_the_project_starts_set_nothing() {
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        let toggle = port_base_index(n.inputs(), 1);
        n.load_data(&serde_json::json!({ "values": [0.0, 1.0, 0.0, 0.0] }));
        for lane in 0..4 {
            n.write_input(toggle + lane, 1.0);
        }
        n.process();
        n.process();
        assert_eq!(n.values, vec![0.0, 1.0, 0.0, 0.0], "high from the start is not a press");
        n.write_input(toggle, 0.0);
        n.process();
        n.write_input(toggle, 1.0);
        n.process();
        assert_eq!(n.values, vec![1.0, 1.0, 0.0, 0.0], "once seen low, a rise counts");
    }

    #[test]
    fn the_buses_are_as_wide_as_the_sequence_in_both_modes() {
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        n.set_param(0, ParamValue::Int(16));
        assert_eq!((n.inputs()[1].lanes, n.outputs()[3].lanes), (16, 16));
        n.set_param(1, ParamValue::Choice(StepMode::Trigger.to_index()));
        assert_eq!((n.inputs()[2].name.as_str(), n.inputs()[2].lanes), ("toggle", 16));
        n.process();
        n.write_input(port_base_index(n.inputs(), 2) + 15, 1.0);
        n.process();
        assert_eq!(n.values[15], 1.0);
        n.load_data(&serde_json::json!({ "values": [0.0, 1.0, 0.0] }));
        assert_eq!((n.inputs()[2].lanes, n.outputs()[3].lanes), (3, 3));
    }

    #[test]
    fn lights_show_the_pattern_and_the_step_being_played() {
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        n.set_param(100 + 1, ParamValue::Float(1.0));
        let lights = port_base_index(n.outputs(), 3);
        let color = |n: &StepSequencerProcessNode, step: usize| [0, 1, 2].map(|c| n.read_output(lights + step * 3 + c));
        assert_eq!(color(&n, 0), [0.0, 0.0, 0.0], "nothing plays yet, so no position");
        assert_eq!(color(&n, 1), [0.0, 1.0, 0.0]);
        n.write_input(0, 0.0);
        n.process();
        assert_eq!(color(&n, 0), [1.0, 0.0, 0.0], "the position on an empty step");
        n.write_input(0, 1.5 / 8.0);
        n.process();
        assert_eq!(color(&n, 1), [1.0, 1.0, 0.0], "the position on a set step shows both");
        assert_eq!(color(&n, 0), [0.0, 0.0, 0.0]);
        assert_eq!(light(&DEFAULT_LIGHTS, 0.5, false), [0.0, 0.5, 0.0]);
    }

    #[test]
    fn in_index_mode_a_number_names_the_step() {
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        n.load_data(&serde_json::json!({ "values": [0.1, 0.2, 0.3, 0.4], "mode": "index" }));
        assert_eq!(n.inputs().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["index", "toggle"]);
        let at = |n: &mut StepSequencerProcessNode, index: f32| {
            n.write_input(0, index);
            n.process();
            (n.read_output(2), n.read_output(1), n.read_output(0))
        };
        assert_eq!(at(&mut n, 2.0), (2.0, 0.3, 1.0));
        assert_eq!(at(&mut n, 2.2), (2.0, 0.3, 0.0), "the same step makes no pulse");
        assert_eq!(at(&mut n, 5.0), (1.0, 0.2, 1.0), "past the end it goes round");
        assert_eq!(at(&mut n, -1.0), (3.0, 0.4, 1.0));
        assert_eq!(n.save_data().unwrap()["mode"], "index");
    }

    #[test]
    fn an_empty_sequence_falls_back_to_the_default_length() {
        let mut n = StepSequencerProcessNode::new(NodeId(1));
        n.load_data(&serde_json::json!({ "values": [] }));
        assert_eq!(n.values.len(), DEFAULT_STEPS);
    }
}
