//! Angle Dial: a handle on a circle. Outputs the angle in degrees and as a
//! phase, 0 to the right and turning clockwise, the way the effects' Angle
//! setting and the group's Space picture read it.

use crate::engine::param_spec::FloatParam;
use crate::engine::types::*;

pub const FULL_TURN: f32 = 360.0;
const ANGLE: FloatParam = FloatParam::new("Angle", 0.0, FULL_TURN, 1.0, "°").clamped();

/// Display snapshot consumed by the widget each frame.
pub struct AngleDialDisplay {
    pub name: String,
    pub angle: f32,
}

pub struct AngleDialProcessNode {
    id: NodeId,
    name: String,
    angle: f32,
    outputs: Vec<PortDef>,
}

/// The ports, stated once: the widget builds its own from this.
pub fn ports() -> (Vec<PortDef>, Vec<PortDef>) {
    (vec![], vec![PortDef::new("angle", PortType::Untyped), PortDef::new("phase", PortType::Phase)])
}

impl AngleDialProcessNode {
    pub fn new(id: NodeId) -> Self {
        Self { id, name: String::new(), angle: 0.0, outputs: ports().1 }
    }
}

impl ProcessNode for AngleDialProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Angle Dial" }
    fn inputs(&self) -> &[PortDef] { &[] }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn process(&mut self) {}

    fn read_output(&self, channel: usize) -> f32 {
        match channel {
            0 => self.angle,
            // A full turn is the same place as none, and a phase says so.
            1 => (self.angle / FULL_TURN).rem_euclid(1.0),
            _ => 0.0,
        }
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "name": self.name }))
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Some(n) = data.get("name").and_then(|v| v.as_str()) {
            self.name = n.to_string();
        }
    }

    fn non_promotable_params(&self) -> &'static [&'static str] {
        &["Angle"]
    }

    /// The angle is what the dial is, so no wire sets it, but the mouse
    /// turns it, and so can a mapping: 0..1 is one turn.
    fn hand_controls(&self) -> Vec<HandControl> {
        vec![HandControl::level("angle")]
    }

    fn hand_value(&self, _index: usize) -> f32 {
        self.angle / FULL_TURN
    }

    fn set_hand_control(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.angle = ANGLE.apply(&ParamValue::Float(value * FULL_TURN));
        }
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![ANGLE.def(self.angle)]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        if index == 0 {
            self.angle = ANGLE.apply(&value);
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(AngleDialDisplay { name: self.name.clone(), angle: self.angle }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_angle_goes_out_in_degrees_and_as_a_phase() {
        let mut d = AngleDialProcessNode::new(NodeId(1));
        d.set_param(0, ParamValue::Float(90.0));
        assert_eq!((d.read_output(0), d.read_output(1)), (90.0, 0.25));
        d.set_hand_control(0, 0.5);
        assert_eq!((d.read_output(0), d.hand_value(0)), (180.0, 0.5));
        d.set_param(0, ParamValue::Float(400.0));
        assert_eq!((d.read_output(0), d.read_output(1)), (360.0, 0.0), "a full turn is phase 0 again");
    }
}
