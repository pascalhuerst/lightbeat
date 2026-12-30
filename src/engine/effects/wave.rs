//! Wave: a repeating pattern that travels across the group with the phase
//! it is given, e.g. the beat clock's bar phase.

use crate::engine::types::*;

use super::direction::Travel;
use super::node::{EffectKind, RenderCtx};
use super::{LayerBuffer, Pixel};

const SHAPES: [&str; 4] = ["Sine", "Triangle", "Saw", "Square"];

pub struct Wave {
    wavelength: f32,
    shape: usize,
    travel: Travel,
    intensity: f32,
}

impl Default for Wave {
    fn default() -> Self {
        Self { wavelength: 0.5, shape: 0, travel: Travel::default(), intensity: 1.0 }
    }
}

/// 0..1 for a position in a cycle (`p` in cycles, any real number).
fn shape_value(shape: usize, p: f32) -> f32 {
    let f = p.rem_euclid(1.0);
    match shape {
        0 => 0.5 + 0.5 * (std::f32::consts::TAU * f).cos(),
        1 => 1.0 - (2.0 * f - 1.0).abs(),
        2 => 1.0 - f,
        _ => (f < 0.5) as u8 as f32,
    }
}

impl EffectKind for Wave {
    fn type_name(&self) -> &'static str { "Wave Loop" }

    fn inputs(&self) -> Vec<PortDef> {
        vec![PortDef::new("phase", PortType::Phase), PortDef::new("gradient", PortType::Gradient)]
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Float { name: "Wavelength".into(), value: self.wavelength, min: 0.05, max: 4.0, step: 0.01, unit: "" },
            ParamDef::Choice { name: "Shape".into(), value: self.shape, options: SHAPES.iter().map(|s| (*s).into()).collect() },
            self.travel.direction_param(),
            ParamDef::Float { name: "amount".into(), value: self.intensity, min: 0.0, max: 1.0, step: 0.01, unit: "" },
            // Last, because settings are saved by their place in this list.
            self.travel.angle_param(),
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => self.wavelength = value.as_f32().max(0.01),
            1 => self.shape = value.as_usize().min(SHAPES.len() - 1),
            2 => self.travel.set_direction(value),
            4 => self.travel.set_angle(value),
            3 => self.intensity = value.as_f32().clamp(0.0, 1.0),
            _ => {}
        }
    }

    fn render(&self, ctx: &RenderCtx, buf: &mut LayerBuffer) {
        let phase = ctx.inputs.first().copied().unwrap_or(0.0);
        for (t, strip) in buf.iter_mut().enumerate() {
            for (i, px) in strip.iter_mut().enumerate() {
                let (x, y) = ctx.geometry.position(t, i);
                // Distance along the direction of travel.
                let (u, sign) = self.travel.axis(x, y);
                let v = shape_value(self.shape, u / self.wavelength + sign * phase);
                let (color, alpha) = ctx.gradient.sample_with_alpha(x.clamp(0.0, 1.0));
                *px = Pixel { color, alpha: alpha * v * self.intensity };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_stay_in_range_and_peak_where_expected() {
        for shape in 0..4 {
            for k in -40..40 {
                let v = shape_value(shape, k as f32 * 0.137);
                assert!((0.0..=1.0).contains(&v), "shape {shape} gave {v}");
            }
        }
        assert!((shape_value(0, 0.0) - 1.0).abs() < 1e-6);
        assert!((shape_value(0, 0.5) - 0.0).abs() < 1e-6);
        assert!((shape_value(1, 0.5) - 1.0).abs() < 1e-6);
        assert_eq!(shape_value(3, 0.25), 1.0);
        assert_eq!(shape_value(3, 0.75), 0.0);
    }

    #[test]
    fn heights_set_by_hand_reach_the_wave_through_the_layout() {
        use super::super::{Geometry, TargetSpec};
        let strip = |object_id, y| TargetSpec::Strip { object_id, logical_start: 0.0, logical_end: 1.0, y: Some(y) };
        let ys = Geometry::heights(&[strip(1, 0.0), strip(2, 0.25)]);
        assert_eq!((ys[0], ys[1]), (0.0, 0.25));
        // A downward wave reads the height, so the two strips differ.
        assert!((shape_value(0, ys[0] / 0.5) - shape_value(0, ys[1] / 0.5)).abs() > 0.5);
    }
}
