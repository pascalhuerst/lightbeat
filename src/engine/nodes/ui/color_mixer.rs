//! Color Picker: a color picked on a plane or typed as numbers, output on a
//! Color port. A line drawn on the plane makes a fade: the colors under it,
//! from the picked color to the line's other end, on the Gradient port. The three stored values are in the node's mode (RGB, HSV or
//! CMY), which older projects chose; a new node is RGB.

use crate::color::{ColorConvert, Gradient, GradientStop, Hsv, Rgb};
use serde::{Deserialize, Serialize};

use crate::engine::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixerMode {
    Rgb,
    Hsv,
    Cmy,
}

/// The ports, stated once: the widget builds its own from this, so the two
/// halves cannot disagree.
pub fn ports() -> (Vec<PortDef>, Vec<PortDef>) {
    (
        vec![],
        vec![PortDef::new("color", PortType::Color), PortDef::new("gradient", PortType::Gradient)],
    )
}

/// A line on the plane, as hue and saturation of its start and of its end.
/// The start is where the picked color is.
pub type Line = [f32; 4];

fn close(a: Rgb, b: Rgb) -> bool {
    (a.r - b.r).abs() < 0.004 && (a.g - b.g).abs() < 0.004 && (a.b - b.b).abs() < 0.004
}

/// The colors under `line` at brightness `value`, as evenly spaced stops:
/// what the plane shows along it, so red to cyan runs through yellow and
/// green and not through grey.
pub fn line_stops(line: Line, value: f32) -> Vec<GradientStop> {
    let last = (GRADIENT_STOP_COUNT - 1) as f32;
    (0..GRADIENT_STOP_COUNT)
        .map(|i| {
            let t = i as f32 / last;
            let at = |a: f32, b: f32| (a + (b - a) * t).clamp(0.0, 1.0);
            GradientStop::opaque(t, Hsv::new(at(line[0], line[2]), at(line[1], line[3]), value).to_rgb())
        })
        .collect()
}

/// The gradient of the picker: the fade along its line, or its one color.
/// A color changed from elsewhere (a mapping, the numbers) no longer sits
/// where the line starts; the line then starts at the color instead.
pub fn fade(color: Rgb, line: Option<Line>) -> Gradient {
    let Some(line) = line else { return Gradient::two(color, color) };
    let hsv = color.to_hsv();
    let start = if close(Hsv::new(line[0], line[1], hsv.v).to_rgb(), color) { [line[0], line[1]] } else { [hsv.h, hsv.s] };
    Gradient::new(line_stops([start[0], start[1], line[2], line[3]], hsv.v))
}

impl MixerMode {
    pub fn to_index(self) -> usize {
        match self {
            MixerMode::Rgb => 0,
            MixerMode::Hsv => 1,
            MixerMode::Cmy => 2,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => MixerMode::Hsv,
            2 => MixerMode::Cmy,
            _ => MixerMode::Rgb,
        }
    }

    /// The color three slider values in this mode stand for.
    pub fn to_rgb(self, v: [f32; 3]) -> Rgb {
        let v = v.map(|x| x.clamp(0.0, 1.0));
        match self {
            MixerMode::Rgb => Rgb::new(v[0], v[1], v[2]),
            MixerMode::Hsv => Hsv::new(v[0], v[1], v[2]).to_rgb(),
            MixerMode::Cmy => Rgb::new(1.0 - v[0], 1.0 - v[1], 1.0 - v[2]),
        }
    }

    /// Slider values in this mode that give `c`, so a mode switch keeps the color.
    pub fn sliders_for(self, c: Rgb) -> [f32; 3] {
        match self {
            MixerMode::Rgb => [c.r, c.g, c.b],
            MixerMode::Hsv => {
                let h = c.to_hsv();
                [h.h, h.s, h.v]
            }
            MixerMode::Cmy => [1.0 - c.r, 1.0 - c.g, 1.0 - c.b],
        }
    }
}

/// The node's settings, as saved and as the widget pushes them.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MixerConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    values: Option<Vec<f32>>,
    /// The line of a fade (see `Line`); empty for none. Absent in an update
    /// that leaves it as it is, and in a file from before there were fades.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<Vec<f32>>,
}

impl MixerConfig {
    pub fn new(name: &str, mode: MixerMode, values: [f32; 3], line: Option<Line>) -> Self {
        Self {
            name: Some(name.to_string()),
            mode: Some(mode.to_index()),
            values: Some(values.to_vec()),
            line: Some(line.map_or(Vec::new(), |l| l.to_vec())),
        }
    }

    /// Malformed data loads as an empty update, which changes nothing.
    pub fn from_value(v: &serde_json::Value) -> Self {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }

    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }
}

/// Display snapshot consumed by the widget each frame.
pub struct ColorMixerDisplay {
    pub name: String,
    pub mode: MixerMode,
    pub values: [f32; 3],
    pub line: Option<Line>,
}

pub struct ColorMixerProcessNode {
    id: NodeId,
    name: String,
    mode: MixerMode,
    values: [f32; 3],
    line: Option<Line>,
    out: [f32; 3],
    gradient: [f32; GRADIENT_STOP_COUNT * GRADIENT_STOP_FLOATS],
    outputs: Vec<PortDef>,
}

impl ColorMixerProcessNode {
    pub fn new(id: NodeId) -> Self {
        let (_, outputs) = ports();
        Self {
            id,
            name: String::new(),
            mode: MixerMode::Rgb,
            values: [1.0; 3],
            line: None,
            out: [1.0; 3],
            gradient: fade(Rgb::WHITE, None).to_channels(),
            outputs,
        }
    }
}

impl ProcessNode for ColorMixerProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Color Picker" }
    fn inputs(&self) -> &[PortDef] { &[] }
    fn outputs(&self) -> &[PortDef] { &self.outputs }

    fn process(&mut self) {
        let c = self.mode.to_rgb(self.values);
        self.out = [c.r, c.g, c.b];
        self.gradient = fade(c, self.line).to_channels();
    }

    fn read_output(&self, channel: usize) -> f32 {
        // The color's three channels, then the gradient's.
        match channel.checked_sub(self.out.len()) {
            None => self.out[channel],
            Some(i) => self.gradient.get(i).copied().unwrap_or(0.0),
        }
    }

    fn hand_controls(&self) -> Vec<HandControl> {
        ["hue", "saturation", "value"].into_iter().map(HandControl::level).collect()
    }

    fn hand_value(&self, index: usize) -> f32 {
        let hsv = self.mode.to_rgb(self.values).to_hsv();
        [hsv.h, hsv.s, hsv.v].get(index).copied().unwrap_or(0.0)
    }

    /// One of hue, saturation and value of the color, whatever the sliders
    /// stand for. In HSV mode the slider is set directly, so a hue survives
    /// a saturation of zero.
    fn set_hand_control(&mut self, index: usize, value: f32) {
        let value = value.clamp(0.0, 1.0);
        if index >= 3 {
            return;
        }
        if self.mode == MixerMode::Hsv {
            self.values[index] = value;
            return;
        }
        let mut hsv = self.mode.to_rgb(self.values).to_hsv();
        match index {
            0 => hsv.h = value,
            1 => hsv.s = value,
            _ => hsv.v = value,
        }
        self.values = self.mode.sliders_for(hsv.to_rgb());
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        Some(MixerConfig::new(&self.name, self.mode, self.values, self.line).to_value())
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        let cfg = MixerConfig::from_value(data);
        if let Some(n) = cfg.name {
            self.name = n;
        }
        if let Some(m) = cfg.mode {
            self.mode = MixerMode::from_index(m);
        }
        if let Some(vs) = cfg.values {
            for (slot, x) in self.values.iter_mut().zip(vs) {
                *slot = x.clamp(0.0, 1.0);
            }
        }
        if let Some(line) = cfg.line {
            self.line = <Line>::try_from(line).ok().map(|l| l.map(|x| x.clamp(0.0, 1.0)));
        }
    }

    fn update_display(&self, shared: &mut NodeSharedState) {
        shared.display = Some(Box::new(ColorMixerDisplay {
            name: self.name.clone(),
            mode: self.mode,
            values: self.values,
            line: self.line,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_makes_the_color_its_sliders_describe() {
        let mut n = ColorMixerProcessNode::new(NodeId(1));
        n.load_data(&serde_json::json!({ "mode": 2, "values": [1.0, 0.0, 0.0] }));
        n.process();
        // Full cyan is no red, all green and blue.
        assert_eq!([n.read_output(0), n.read_output(1), n.read_output(2)], [0.0, 1.0, 1.0]);
        n.load_data(&serde_json::json!({ "mode": 1, "values": [0.0, 1.0, 1.0] }));
        n.process();
        assert_eq!([n.read_output(0), n.read_output(1), n.read_output(2)], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn hue_saturation_and_value_are_set_whatever_the_mode() {
        for mode in [0, 1, 2] {
            let mut n = ColorMixerProcessNode::new(NodeId(1));
            n.load_data(&serde_json::json!({ "mode": mode, "values": [1.0, 1.0, 1.0] }));
            n.set_hand_control(1, 0.0);
            n.set_hand_control(2, 0.5);
            n.process();
            let grey = [n.read_output(0), n.read_output(1), n.read_output(2)];
            assert!(grey.iter().all(|c| (c - 0.5).abs() < 1e-3), "mode {mode}: {grey:?}");
            n.set_hand_control(1, 1.0);
            n.set_hand_control(0, 0.0);
            n.process();
            assert!((n.read_output(0) - 0.5).abs() < 1e-3 && n.read_output(1) < 1e-3, "mode {mode}: pure red at half value");
            assert!((n.hand_value(2) - 0.5).abs() < 1e-3);
        }
    }

    #[test]
    fn the_hand_written_save_shape_loads_and_saves_unchanged() {
        let saved = serde_json::json!({ "name": "Wash", "mode": 1, "values": [0.25, 0.5, 0.75], "line": [] });
        let mut n = ColorMixerProcessNode::new(NodeId(1));
        n.load_data(&saved);
        assert_eq!(n.name, "Wash");
        assert_eq!(n.mode, MixerMode::Hsv);
        assert_eq!(n.values, [0.25, 0.5, 0.75]);
        assert_eq!(n.save_data(), Some(saved));
    }

    fn gradient_of(n: &ColorMixerProcessNode) -> Gradient {
        let channels: Vec<f32> = (3..3 + GRADIENT_STOP_COUNT * GRADIENT_STOP_FLOATS).map(|c| n.read_output(c)).collect();
        Gradient::from_channels(&channels)
    }

    #[test]
    fn without_a_line_the_gradient_is_the_one_color() {
        let mut n = ColorMixerProcessNode::new(NodeId(1));
        n.load_data(&serde_json::json!({ "mode": 0, "values": [0.2, 0.4, 0.6] }));
        n.process();
        let g = gradient_of(&n);
        for t in [0.0, 0.5, 1.0] {
            assert!(close(g.sample_with_alpha(t).0, Rgb::new(0.2, 0.4, 0.6)), "{t}");
        }
        assert_eq!(n.save_data().unwrap()["line"], serde_json::json!([]));
    }

    #[test]
    fn a_line_fades_through_the_colors_it_crosses_at_the_colors_brightness() {
        let mut n = ColorMixerProcessNode::new(NodeId(1));
        // Red at half brightness, and a line along the top of the plane to cyan.
        n.load_data(&serde_json::json!({ "mode": 1, "values": [0.0, 1.0, 0.5], "line": [0.0, 1.0, 0.5, 1.0] }));
        n.process();
        assert!((n.read_output(0) - 0.5).abs() < 1e-4, "the color output is the start of the line");
        let g = gradient_of(&n);
        let (start, mid, end) = (g.sample_with_alpha(0.0).0, g.sample_with_alpha(0.5).0, g.sample_with_alpha(1.0).0);
        assert!(close(start, Rgb::new(0.5, 0.0, 0.0)) && close(end, Rgb::new(0.0, 0.5, 0.5)), "{start:?} {end:?}");
        assert!(mid.g > 0.4 && mid.b < 0.05, "through yellow and green, not grey: {mid:?}");
        assert_eq!(g.sample_with_alpha(0.3).1, 1.0);
        // Saved with the node, and an update without the key leaves it.
        let saved = n.save_data().unwrap();
        assert_eq!(saved["line"], serde_json::json!([0.0, 1.0, 0.5, 1.0]));
        n.load_data(&serde_json::json!({ "name": "x" }));
        assert!(n.line.is_some());
        n.load_data(&MixerConfig::new("x", MixerMode::Hsv, [0.0, 1.0, 0.5], None).to_value());
        assert!(n.line.is_none(), "an empty line takes the fade away");
    }

    #[test]
    fn a_color_set_from_elsewhere_becomes_the_start_of_the_fade() {
        let mut n = ColorMixerProcessNode::new(NodeId(1));
        n.load_data(&serde_json::json!({ "mode": 1, "values": [0.0, 1.0, 1.0], "line": [0.0, 1.0, 0.5, 1.0] }));
        n.set_hand_control(0, 0.25);
        n.process();
        let g = gradient_of(&n);
        assert!(close(g.sample_with_alpha(0.0).0, Hsv::new(0.25, 1.0, 1.0).to_rgb()));
        assert!(close(g.sample_with_alpha(1.0).0, Hsv::new(0.5, 1.0, 1.0).to_rgb()), "the far end stays");
    }

    #[test]
    fn switching_mode_keeps_the_color() {
        let c = Rgb::new(0.2, 0.6, 0.9);
        for from in [MixerMode::Rgb, MixerMode::Hsv, MixerMode::Cmy] {
            for to in [MixerMode::Rgb, MixerMode::Hsv, MixerMode::Cmy] {
                let back = to.to_rgb(to.sliders_for(from.to_rgb(from.sliders_for(c))));
                assert!((back.r - c.r).abs() < 1e-4 && (back.g - c.g).abs() < 1e-4 && (back.b - c.b).abs() < 1e-4);
            }
        }
    }
}
