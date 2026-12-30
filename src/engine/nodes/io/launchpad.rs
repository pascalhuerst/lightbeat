//! Dedicated Novation Launchpad S node.
//!
//! Binds to an `InputControllerKind::LaunchpadS` runtime and surfaces every
//! physical button as a named port — 64 grid pads, 8 side scene-launch
//! buttons and 8 top mode buttons, all Logic (a button is down or up; the
//! Launchpad S does not sense how hard), plus an `any change` trigger. Every button has a
//! matching LED-feedback input typed as `Color` — the node quantizes the
//! RGB input to the Mk1's 4-level red × 4-level green palette (blue is
//! ignored; the hardware can't do it). Amber / yellow / orange fall out
//! of the RG mix.

use crate::engine::types::*;
use crate::input_controller::midi::MidiSource;
use crate::engine::nodes::io::status::{bind_controller, level, with_status_port};
use crate::input_controller::{
    InputControllerKind, InputSource, SharedControllers,
};

pub struct LaunchpadDisplay {
    pub controller_id: u32,
    pub controller_name: String,
    pub connected: bool,
}

pub struct LaunchpadProcessNode {
    id: NodeId,
    controller_id: u32,
    controllers: SharedControllers,

    inputs: Vec<PortDef>,
    outputs: Vec<PortDef>,

    /// Per-output latched values, one slot per port. Index 0 is the
    /// `any change` trigger; 1..N mirror the physical controls in the
    /// order declared by `build_outputs()`.
    out_values: Vec<f32>,
    /// Previous tick's control values (skipping the trigger at index 0).
    prev_control_values: Vec<f32>,
    /// Per-input staged values (LED brightness before we push to
    /// `c.out_values` on the runtime).
    in_values: Vec<f32>,
    /// Cached mapping: output port index → runtime `values[]` index.
    /// Index 0 is always `usize::MAX` (the `any change` trigger is
    /// computed locally, not read from the runtime).
    out_to_runtime: Vec<usize>,
    /// Cached mapping: input port index → runtime `out_values[]` index.
    in_to_runtime: Vec<usize>,
    /// Controller id the maps were computed against. `0` = not yet built.
    cached_for: u32,

    connected: bool,
    controller_name: String,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree.
pub fn ports() -> (Vec<PortDef>, Vec<PortDef>) {
    (build_inputs(), outputs_with_status_and_bus(build_outputs()))
}

/// The grid's 64 pads as one bus, right after `connected`, next to the single
/// pad ports, and each row of 8 as a bus of its own at the end: a row is one
/// track of a step sequencer, and a bus input takes only its own width.
fn outputs_with_status_and_bus(mut outputs: Vec<PortDef>) -> Vec<PortDef> {
    outputs.insert(0, PortDef::new("pads", PortType::Logic).with_lanes(pad_lanes()).apart());
    outputs.extend((1..=N_ROWS).map(|row| PortDef::new(format!("row {row}"), PortType::Logic).with_lanes(ROW_LANES).apart()));
    with_status_port(outputs)
}

/// How many pads the bus carries. Where a source's width comes from is this
/// one function.
fn pad_lanes() -> usize { N_PADS }

impl LaunchpadProcessNode {
    pub fn new(id: NodeId, controllers: SharedControllers) -> Self {
        let outputs = build_outputs();
        let inputs = build_inputs();
        let n_out = outputs.len();
        // Inputs are `Color` ports (3 channels each). `in_values` is a flat
        // channel buffer sized to the total channel count, since
        // `write_input` writes per-channel indices.
        let n_in_channels = total_channels(&inputs);
        Self {
            id,
            controller_id: 0,
            controllers,
            inputs,
            outputs: outputs_with_status_and_bus(outputs),
            out_values: vec![0.0; n_out],
            prev_control_values: Vec::new(),
            in_values: vec![0.0; n_in_channels],
            out_to_runtime: Vec::new(),
            in_to_runtime: Vec::new(),
            cached_for: 0,
            connected: false,
            controller_name: String::new(),
        }
    }
}

impl ProcessNode for LaunchpadProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Launchpad S" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn write_input(&mut self, port_index: usize, value: f32) {
        if let Some(slot) = self.in_values.get_mut(port_index) {
            *slot = value;
        }
    }

    fn process(&mut self) {
        if self.controller_id == 0 {
            self.out_values.fill(0.0);
            self.connected = false;
            return;
        }

        let mut state = self.controllers.lock();
        let Some(c) = bind_controller(
            &mut state, self.controller_id,
            |k| matches!(k, InputControllerKind::LaunchpadS { .. }),
            &mut self.controller_name, &mut self.connected,
        ) else {
            self.out_values.fill(0.0);
            return;
        };

        if self.cached_for != self.controller_id
            || self.out_to_runtime.len() != out_count()
        {
            rebuild_maps(c, &mut self.out_to_runtime, &mut self.in_to_runtime);
            self.cached_for = self.controller_id;
        }

        // Read runtime values into output slots (skip slot 0 — the trigger).
        for (pi, &rt_idx) in self.out_to_runtime.iter().enumerate().skip(1) {
            // Down or up, whatever velocity or CC value the device sent with it.
            self.out_values[pi] = level(rt_idx != usize::MAX && c.values.get(rt_idx).is_some_and(|v| *v > 0.0));
        }

        // "any change" trigger — one-tick pulse whenever any control
        // differs from last tick's snapshot.
        let n_controls = self.out_values.len().saturating_sub(1);
        if self.prev_control_values.len() != n_controls {
            self.prev_control_values = vec![0.0; n_controls];
        }
        let changed = self.out_values[1..].iter()
            .zip(self.prev_control_values.iter())
            .any(|(cur, prev)| (cur - prev).abs() > f32::EPSILON);
        self.out_values[0] = if changed { 1.0 } else { 0.0 };
        self.prev_control_values.copy_from_slice(&self.out_values[1..]);

        // Push LED feedback. Each input port is `Color` (R, G, B — 3
        // channels). We read R and G, quantize to the Mk1's 4-level red
        // and 4-level green, pack into the color byte, and store it as a
        // normalized f32 in `c.out_values`. The MIDI feedback worker
        // sends this as the velocity byte of a NoteOn (or the value byte
        // of a CC for the top row) — `(v * 127).round()` round-trips the
        // byte exactly.
        for (pi, &rt_idx) in self.in_to_runtime.iter().enumerate() {
            if rt_idx == usize::MAX { continue; }
            let base = pi * 3;
            // A pad is lit by its own input and by its lane of the row bus;
            // the brighter of the two shows, so either can be left unwired.
            let row_base = (pi < N_PADS).then_some((N_CONTROLS + pi) * 3);
            let channel = |c: usize| {
                let own = self.in_values.get(base + c).copied().unwrap_or(0.0);
                let row = row_base.and_then(|b| self.in_values.get(b + c)).copied().unwrap_or(0.0);
                own.max(row).clamp(0.0, 1.0)
            };
            let (r, g) = (channel(0), channel(1));
            let red_level = (r * 3.0).round().clamp(0.0, 3.0) as u8;
            let green_level = (g * 3.0).round().clamp(0.0, 3.0) as u8;
            let byte: u8 = 0x0C | red_level | (green_level << 4);
            if let Some(slot) = c.out_values.get_mut(rt_idx) {
                *slot = byte as f32 / 127.0;
            }
        }
    }

    fn read_output(&self, ch: usize) -> f32 {
        // Channel 0 is `connected`, then the pad bus, then the single ports
        // from "any change" on, which `out_values` holds.
        let bus = pad_lanes();
        let singles = 1 + bus + out_count();
        match ch {
            0 => level(self.connected),
            // The pads follow "any change" in `out_values`.
            c if c <= bus => self.out_values.get(c).copied().unwrap_or(0.0),
            c if c < singles => self.out_values.get(c - 1 - bus).copied().unwrap_or(0.0),
            // The row buses: the pads once more, row by row.
            c => self.out_values.get(1 + c - singles).copied().unwrap_or(0.0),
        }
    }
    fn read_input(&self, pi: usize) -> f32 {
        self.in_values.get(pi).copied().unwrap_or(0.0)
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "controller_id": self.controller_id }))
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Some(id) = data.get("controller_id").and_then(|v| v.as_u64()) {
            let new_id = id as u32;
            if new_id != self.controller_id {
                self.controller_id = new_id;
                self.cached_for = 0;
            }
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(LaunchpadDisplay {
            controller_id: self.controller_id,
            controller_name: self.controller_name.clone(),
            connected: self.connected,
        }));
    }
}

// ---------- port layout -----------------------------------------------------

const N_PADS: usize = 64;
const N_SIDE: usize = 8;
const N_TOP: usize = 8;
const N_CONTROLS: usize = N_PADS + N_SIDE + N_TOP; // 80
const N_ROWS: usize = 8;
const ROW_LANES: usize = 8;

fn out_count() -> usize { N_CONTROLS + 1 }  // +1 for "any change"

fn pad_name(row: u8, col: u8) -> String { format!("pad r{}c{}", row + 1, col + 1) }
fn side_name(row: u8) -> String { format!("side {}", row + 1) }

const TOP_LABELS: [&str; 8] = [
    "Up", "Down", "Left", "Right", "Session", "User 1", "User 2", "Mixer",
];

fn build_outputs() -> Vec<PortDef> {
    let mut v = Vec::with_capacity(out_count());
    v.push(PortDef::new("any change", PortType::Logic));
    for row in 0..8u8 {
        for col in 0..8u8 {
            v.push(PortDef::new(pad_name(row, col), PortType::Logic));
        }
    }
    for row in 0..8u8 {
        v.push(PortDef::new(side_name(row), PortType::Logic));
    }
    for label in TOP_LABELS {
        v.push(PortDef::new(format!("top {}", label), PortType::Logic));
    }
    v
}

fn build_inputs() -> Vec<PortDef> {
    // One Color LED-feedback input per physical button. Same order as
    // outputs (minus the "any change" trigger). Each input is 3 channels
    // (R, G, B) — the B channel is ignored since the Mk1 can't do blue.
    let mut v = Vec::with_capacity(N_CONTROLS);
    for row in 0..8u8 {
        for col in 0..8u8 {
            v.push(PortDef::new(format!("LED {}", pad_name(row, col)), PortType::Color));
        }
    }
    for row in 0..8u8 {
        v.push(PortDef::new(format!("LED {}", side_name(row)), PortType::Color));
    }
    for label in TOP_LABELS {
        v.push(PortDef::new(format!("LED top {}", label), PortType::Color));
    }
    v.extend((1..=N_ROWS).map(|row| PortDef::new(format!("LED row {row}"), PortType::Color).with_lanes(ROW_LANES).apart()));
    v
}

/// Build the source for each control in the layout order used by
/// `build_outputs`. Used to resolve port index → runtime index.
fn layout_sources() -> Vec<MidiSource> {
    let mut v = Vec::with_capacity(N_CONTROLS);
    for row in 0..8u8 {
        for col in 0..8u8 {
            v.push(MidiSource::NoteVelocity { channel: 1, note: row * 16 + col });
        }
    }
    for row in 0..8u8 {
        v.push(MidiSource::NoteVelocity { channel: 1, note: row * 16 + 8 });
    }
    for i in 0..8u8 {
        v.push(MidiSource::Cc { channel: 1, controller: 104 + i });
    }
    v
}

fn rebuild_maps(
    runtime: &crate::input_controller::ControllerRuntime,
    out_map: &mut Vec<usize>,
    in_map: &mut Vec<usize>,
) {
    out_map.clear();
    out_map.resize(out_count(), usize::MAX);
    in_map.clear();
    in_map.resize(N_CONTROLS, usize::MAX);
    // Port 0 is the "any change" trigger — stays usize::MAX.

    let sources = layout_sources();
    for (ctrl_idx, src) in sources.iter().enumerate() {
        let rt_idx = runtime.inputs.iter().position(|i| matches!(
            &i.source,
            InputSource::Midi(ms) if ms == src
        ));
        if let Some(rt_idx) = rt_idx {
            out_map[ctrl_idx + 1] = rt_idx;
            in_map[ctrl_idx] = rt_idx;
        }
    }
}

#[cfg(test)]
mod bus_tests {
    use super::*;

    fn node() -> LaunchpadProcessNode {
        LaunchpadProcessNode::new(NodeId(1), crate::input_controller::InputControllerManager::new().shared)
    }

    #[test]
    fn the_pad_bus_sits_right_after_connected_and_is_as_wide_as_the_grid() {
        let n = node();
        let out = n.outputs();
        assert_eq!(out[0].name, "connected");
        assert_eq!((out[1].name.as_str(), out[1].lanes, out[1].port_type), ("pads", 64, PortType::Logic));
        assert_eq!(out[2].name, "any change");
        assert_eq!(out[3].name, "pad r1c1");
    }

    #[test]
    fn a_pad_reads_the_same_on_its_lane_and_on_its_own_port() {
        let mut n = node();
        // out_values: "any change" first, then the 64 pads, 8 side, 8 top.
        for (i, v) in n.out_values.iter_mut().enumerate() {
            *v = i as f32 / 100.0;
        }
        let lane = |k: usize| n.read_output(port_base_index(n.outputs(), 1) + k);
        let own = |pad: usize| n.read_output(port_base_index(n.outputs(), 3 + pad));
        for pad in [0, 9, 63] {
            assert_eq!(lane(pad), own(pad), "pad {pad}");
            assert_eq!(own(pad), (pad + 1) as f32 / 100.0);
        }
        assert_eq!(n.read_output(port_base_index(n.outputs(), 2)), 0.0, "any change is out_values[0]");
        // The last single port, top "Mixer".
        let rows = port_base_index(n.outputs(), n.outputs().len() - 8);
        assert_eq!(n.read_output(rows - 1), 80.0 / 100.0);
        // Row 2 is pads 9 to 16.
        let row2 = n.outputs().iter().position(|p| p.name == "row 2").unwrap();
        assert_eq!(n.outputs()[row2].lanes, 8);
        assert_eq!(n.read_output(port_base_index(n.outputs(), row2) + 3), own(11));
        assert_eq!(n.read_output(total_channels(n.outputs()) - 1), own(63));
    }

    #[test]
    fn the_led_rows_follow_the_single_led_inputs() {
        let n = node();
        let ins = n.inputs();
        assert_eq!(ins.len(), 80 + 8);
        assert_eq!((ins[80].name.as_str(), ins[80].lanes, ins[80].port_type), ("LED row 1", 8, PortType::Color));
        assert_eq!(port_base_index(ins, 80), 240);
        assert_eq!(total_channels(ins), 240 + 64 * 3);
    }
}
