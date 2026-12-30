//! Chase Loop: evenly spaced lit segments that move one spacing per cycle of
//! the phase they are given.

use crate::engine::types::*;

use super::direction::Travel;
use super::node::{EffectKind, RenderCtx};
use super::{LayerBuffer, Pixel};

pub struct Chase {
    count: usize,
    width: f32,
    softness: f32,
    travel: Travel,
    intensity: f32,
}

impl Default for Chase {
    fn default() -> Self {
        Self { count: 4, width: 0.5, softness: 0.3, travel: Travel::default(), intensity: 1.0 }
    }
}

/// Brightness at `s` (0..1 along the direction of travel). A segment starts
/// at each multiple of the spacing, offset by the phase, and is lit for
/// `width` of the spacing; its edges fade over `softness` of half its width.
fn segment_value(s: f32, phase: f32, count: usize, width: f32, softness: f32) -> f32 {
    let f = (s * count as f32 - phase).rem_euclid(1.0);
    if f >= width {
        return 0.0;
    }
    let fade = softness * width * 0.5;
    if fade <= 1e-6 {
        return 1.0;
    }
    (f.min(width - f) / fade).clamp(0.0, 1.0)
}

impl EffectKind for Chase {
    fn type_name(&self) -> &'static str { "Chase Loop" }

    fn inputs(&self) -> Vec<PortDef> {
        vec![PortDef::new("phase", PortType::Phase), PortDef::new("gradient", PortType::Gradient)]
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Int { name: "Count".into(), value: self.count as i64, min: 1, max: 64 },
            ParamDef::Float { name: "Width".into(), value: self.width, min: 0.0, max: 1.0, step: 0.01, unit: "" },
            ParamDef::Float { name: "Softness".into(), value: self.softness, min: 0.0, max: 1.0, step: 0.01, unit: "" },
            self.travel.direction_param(),
            ParamDef::Float { name: "amount".into(), value: self.intensity, min: 0.0, max: 1.0, step: 0.01, unit: "" },
            // Last, because settings are saved by their place in this list.
            self.travel.angle_param(),
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => self.count = value.as_i64().clamp(1, 64) as usize,
            1 => self.width = value.as_f32().clamp(0.0, 1.0),
            2 => self.softness = value.as_f32().clamp(0.0, 1.0),
            3 => self.travel.set_direction(value),
            5 => self.travel.set_angle(value),
            4 => self.intensity = value.as_f32().clamp(0.0, 1.0),
            _ => {}
        }
    }

    fn render(&self, ctx: &RenderCtx, buf: &mut LayerBuffer) {
        let phase = ctx.inputs.first().copied().unwrap_or(0.0);
        for (t, strip) in buf.iter_mut().enumerate() {
            for (i, px) in strip.iter_mut().enumerate() {
                let (x, y) = ctx.geometry.position(t, i);
                let v = segment_value(self.travel.progress(x, y), phase, self.count, self.width, self.softness);
                // Colour runs across the whole group, as in Wave Loop, so the
                // segments take the colour of the place they pass.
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
    fn at_phase_zero_four_segments_start_at_each_quarter() {
        // Hard edges, half of each quarter lit: 0..0.125, 0.25..0.375, ...
        let v = |s, phase| segment_value(s, phase, 4, 0.5, 0.0);
        assert_eq!(v(0.05, 0.0), 1.0);
        assert_eq!(v(0.2, 0.0), 0.0);
        assert_eq!(v(0.3, 0.0), 1.0);
        assert_eq!(v(0.7, 0.0), 0.0);
        assert_eq!(v(0.8, 0.0), 1.0);
    }

    #[test]
    fn half_a_cycle_moves_every_segment_half_a_spacing_forward() {
        let v = |s, phase| segment_value(s, phase, 4, 0.5, 0.0);
        // The lit stretch 0..0.125 is now 0.125..0.25.
        assert_eq!(v(0.05, 0.5), 0.0);
        assert_eq!(v(0.2, 0.5), 1.0);
        // A whole cycle is back where it began.
        assert_eq!(v(0.05, 1.0), v(0.05, 0.0));
    }

    #[test]
    fn softness_fades_the_edges_but_keeps_the_middle_lit() {
        let v = |s| segment_value(s, 0.0, 1, 0.5, 1.0);
        assert!(v(0.01) < 0.1 && v(0.49) < 0.1);
        assert!((v(0.25) - 1.0).abs() < 1e-6);
        assert_eq!(v(0.6), 0.0);
    }
}
