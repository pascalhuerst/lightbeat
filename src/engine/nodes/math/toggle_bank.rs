//! Toggle Bank — N independent toggle flip-flops in one node.
//!
//! Each input is a rising-edge trigger; every rising edge flips the
//! corresponding output between 0 and 1. The inputs take any signal (a
//! logic trigger, or a number rising past one half), and "Output type" says
//! whether the states go out as logic or as numbers, so the bank fits
//! between whatever is on either side. Output state survives across
//! ticks (held), making this useful for building latch-style button
//! banks that mirror a physical surface (Launchpad / Push pads).

use crate::engine::types::*;

pub const MIN_CHANNELS: usize = 1;
pub const MAX_CHANNELS: usize = 16;

/// The order of the "Output type" dropdown; saved settings go by position.
pub const OUTPUT_TYPES: [(PortType, &str); 2] = [(PortType::Logic, "Logic"), (PortType::Untyped, "Number")];

pub struct ToggleBankDisplay {
    pub n: usize,
    pub states: Vec<bool>,
    pub output_type: PortType,
}

pub struct ToggleBankProcessNode {
    id: NodeId,
    n: usize,
    in_vals: Vec<f32>,
    prev_in: Vec<f32>,
    states: Vec<bool>,
    output_type: PortType,
    inputs: Vec<PortDef>,
    outputs: Vec<PortDef>,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree. The first output is all the states as one bus.
/// A trigger is `Any`: only its rising past one half counts, whatever it carries.
pub fn ports_for(n: usize, output_type: PortType) -> (Vec<PortDef>, Vec<PortDef>) {
    let outs = (0..n).map(|i| PortDef::new(format!("out {}", i + 1), output_type));
    (
        (0..n).map(|i| PortDef::new(format!("trigger {}", i + 1), PortType::Any)).collect(),
        std::iter::once(PortDef::new("bus", output_type).with_lanes(n).apart()).chain(outs).collect(),
    )
}

impl ToggleBankProcessNode {
    pub fn new(id: NodeId) -> Self {
        let n = 4;
        let mut s = Self {
            id,
            n,
            in_vals: Vec::new(),
            prev_in: Vec::new(),
            states: Vec::new(),
            output_type: PortType::Logic,
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        s.rebuild_ports();
        s
    }

    fn rebuild_ports(&mut self) {
        (self.inputs, self.outputs) = ports_for(self.n, self.output_type);
        self.in_vals.resize(self.n, 0.0);
        self.prev_in.resize(self.n, 0.0);
        self.states.resize(self.n, false);
    }
}

impl ProcessNode for ToggleBankProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Toggle Bank" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn write_input(&mut self, pi: usize, v: f32) {
        if let Some(slot) = self.in_vals.get_mut(pi) { *slot = v; }
    }
    fn read_input(&self, pi: usize) -> f32 {
        self.in_vals.get(pi).copied().unwrap_or(0.0)
    }

    fn process(&mut self) {
        for i in 0..self.n {
            let cur = self.in_vals[i];
            let prev = self.prev_in[i];
            // Rising edge: below threshold → above threshold.
            if cur >= 0.5 && prev < 0.5 {
                self.states[i] = !self.states[i];
            }
            self.prev_in[i] = cur;
        }
    }

    fn read_output(&self, ch: usize) -> f32 {
        // The bus lanes come first, then the single outputs, all of one kind.
        let state = if ch < self.n { ch } else { ch - self.n };
        if let Some(&b) = self.states.get(state) {
            if b { 1.0 } else { 0.0 }
        } else {
            0.0
        }
    }

    fn non_promotable_params(&self) -> &'static [&'static str] {
        &["Channels", "Output type"]
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Int {
                name: "Channels".into(),
                value: self.n as i64,
                min: MIN_CHANNELS as i64,
                max: MAX_CHANNELS as i64,
            },
            ParamDef::Choice {
                name: "Output type".into(),
                value: OUTPUT_TYPES.iter().position(|(t, _)| *t == self.output_type).unwrap_or(0),
                options: OUTPUT_TYPES.iter().map(|(_, label)| (*label).into()).collect(),
            },
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        if index == 0 {
            let new_n = (value.as_i64() as usize).clamp(MIN_CHANNELS, MAX_CHANNELS);
            if new_n != self.n {
                self.n = new_n;
                self.rebuild_ports();
            }
        }
        if index == 1 {
            let wanted = OUTPUT_TYPES.get(value.as_usize()).map_or(PortType::Logic, |(t, _)| *t);
            if wanted != self.output_type {
                self.output_type = wanted;
                self.rebuild_ports();
            }
        }
    }

    /// Which toggles are on is what the node is doing, not how it is set up.
    fn running_state_keys(&self) -> &'static [&'static str] { &["states"] }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({
            "n": self.n,
            "states": self.states,
        }))
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Some(n) = data.get("n").and_then(|v| v.as_u64()) {
            let n = (n as usize).clamp(MIN_CHANNELS, MAX_CHANNELS);
            if n != self.n {
                self.n = n;
                self.rebuild_ports();
            }
        }
        if let Some(arr) = data.get("states").and_then(|v| v.as_array()) {
            for (i, v) in arr.iter().enumerate() {
                if let (Some(b), Some(slot)) = (v.as_bool(), self.states.get_mut(i)) {
                    *slot = b;
                }
            }
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(ToggleBankDisplay {
            n: self.n,
            states: self.states.clone(),
            output_type: self.output_type,
        }));
    }
}

#[cfg(test)]
mod bus_tests {
    use super::*;

    #[test]
    fn the_bus_carries_the_same_states_as_the_single_outputs() {
        let mut n = ToggleBankProcessNode::new(NodeId(1));
        n.write_input(1, 1.0);
        n.process();
        let out = n.outputs();
        assert_eq!((out[0].name.as_str(), out[0].lanes), ("bus", 4));
        let lanes: Vec<f32> = (0..4).map(|k| n.read_output(k)).collect();
        let own: Vec<f32> = (1..=4).map(|p| n.read_output(port_base_index(out, p))).collect();
        assert_eq!(lanes, vec![0.0, 1.0, 0.0, 0.0]);
        assert_eq!(own, lanes);
    }

    #[test]
    fn a_trigger_takes_any_signal_and_the_states_go_out_as_logic_or_numbers() {
        let mut n = ToggleBankProcessNode::new(NodeId(1));
        assert!(n.inputs().iter().all(|p| p.port_type == PortType::Any));
        assert!(n.outputs().iter().all(|p| p.port_type == PortType::Logic));
        // A number rising past one half is an edge like a logic one.
        n.write_input(0, 0.8);
        n.process();
        n.write_input(0, 0.9);
        n.process();
        assert_eq!(n.read_output(0), 1.0, "flipped once, not again while it stays up");
        n.set_param(1, ParamValue::Choice(1));
        assert!(n.outputs().iter().all(|p| p.port_type == PortType::Untyped));
        assert_eq!((n.outputs()[0].lanes, n.read_output(0)), (4, 1.0), "the states stay");
    }
}
