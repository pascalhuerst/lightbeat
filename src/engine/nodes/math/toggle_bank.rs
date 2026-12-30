//! Toggle Bank — N independent toggle flip-flops in one node.
//!
//! Each input is a rising-edge trigger; every rising edge flips the
//! corresponding output between 0 and 1. Output state survives across
//! ticks (held), making this useful for building latch-style button
//! banks that mirror a physical surface (Launchpad / Push pads).

use crate::engine::types::*;

pub const MIN_CHANNELS: usize = 1;
pub const MAX_CHANNELS: usize = 16;

pub struct ToggleBankDisplay {
    pub n: usize,
    pub states: Vec<bool>,
}

pub struct ToggleBankProcessNode {
    id: NodeId,
    n: usize,
    in_vals: Vec<f32>,
    prev_in: Vec<f32>,
    states: Vec<bool>,
    inputs: Vec<PortDef>,
    outputs: Vec<PortDef>,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree. The first output is all the states as one bus.
pub fn ports_for(n: usize) -> (Vec<PortDef>, Vec<PortDef>) {
    let outs = (0..n).map(|i| PortDef::new(format!("out {}", i + 1), PortType::Logic));
    (
        (0..n).map(|i| PortDef::new(format!("trigger {}", i + 1), PortType::Logic)).collect(),
        std::iter::once(PortDef::new("bus", PortType::Logic).with_lanes(n).apart()).chain(outs).collect(),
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
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        s.rebuild_ports();
        s
    }

    fn rebuild_ports(&mut self) {
        (self.inputs, self.outputs) = ports_for(self.n);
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
        &["Channels"]
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![ParamDef::Int {
            name: "Channels".into(),
            value: self.n as i64,
            min: MIN_CHANNELS as i64,
            max: MAX_CHANNELS as i64,
        }]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        if index == 0 {
            let new_n = (value.as_i64() as usize).clamp(MIN_CHANNELS, MAX_CHANNELS);
            if new_n != self.n {
                self.n = new_n;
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
}
