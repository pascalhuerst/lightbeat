//! XY Pad: a draggable point inside a unit square, outputting it as one
//! Position (x, y, each clamped 0..=1).

use crate::engine::param_spec::FloatParam;
use crate::engine::types::*;

const X: FloatParam = FloatParam::new("X", 0.0, 1.0, 0.01, "").clamped();
const Y: FloatParam = FloatParam::new("Y", 0.0, 1.0, 0.01, "").clamped();

/// Display snapshot consumed by the widget each frame.
pub struct XyPadDisplay {
    pub name: String,
    pub x: f32,
    pub y: f32,
}

pub struct XyPadProcessNode {
    id: NodeId,
    name: String,
    /// Current point position in the unit square (both clamped 0..=1).
    x: f32,
    y: f32,
    outputs: Vec<PortDef>,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree.
pub fn ports() -> (Vec<PortDef>, Vec<PortDef>) {
    (
        vec![],
        vec![PortDef::new("position", PortType::Position)],
    )
}

impl XyPadProcessNode {
    pub fn new(id: NodeId) -> Self {
        Self {
            id,
            name: String::new(),
            x: 0.5,
            y: 0.5,
            outputs: ports().1,
        }
    }
}

impl ProcessNode for XyPadProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId {
        self.id
    }
    fn type_name(&self) -> &'static str {
        "XY Pad"
    }
    fn inputs(&self) -> &[PortDef] {
        &[]
    }
    fn outputs(&self) -> &[PortDef] {
        &self.outputs
    }

    fn process(&mut self) {
        // Nothing to compute — outputs are the stored coordinates.
    }

    fn read_output(&self, channel: usize) -> f32 {
        match channel {
            0 => self.x.clamp(0.0, 1.0),
            1 => self.y.clamp(0.0, 1.0),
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
        &["X", "Y"]
    }

    /// X and Y are not settings a wire or a mapping may drive (they are what
    /// the pad is), but the mouse moves them, and so can a mapping.
    fn hand_controls(&self) -> Vec<HandControl> {
        vec![HandControl::level("x"), HandControl::level("y")]
    }

    fn hand_value(&self, index: usize) -> f32 {
        if index == 0 { self.x } else { self.y }
    }

    fn set_hand_control(&mut self, index: usize, value: f32) {
        match index {
            0 => self.x = X.apply(&ParamValue::Float(value)),
            1 => self.y = Y.apply(&ParamValue::Float(value)),
            _ => {}
        }
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![X.def(self.x), Y.def(self.y)]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => self.x = X.apply(&value),
            1 => self.y = Y.apply(&value),
            _ => {}
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(XyPadDisplay {
            name: self.name.clone(),
            x: self.x,
            y: self.y,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_and_y_follow_their_hand_controls_inside_the_square() {
        let mut p = XyPadProcessNode::new(NodeId(1));
        let names: Vec<_> = p.hand_controls().into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["x", "y"]);
        p.set_hand_control(0, 0.25);
        p.set_hand_control(1, 4.0);
        assert_eq!((p.read_output(0), p.read_output(1)), (0.25, 1.0));
        assert_eq!((p.hand_value(0), p.hand_value(1)), (0.25, 1.0));
    }
}
