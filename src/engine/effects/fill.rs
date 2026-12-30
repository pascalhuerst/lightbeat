//! Fill: the colour (or gradient across the group) on every pixel.
//! The gradient runs along one of `DIRECTIONS`.

use crate::engine::types::*;

use super::node::{EffectKind, RenderCtx};
use super::{LayerBuffer, Pixel};

/// Names for the Direction dropdown; the order is saved with projects.
const DIRECTIONS: [&str; 3] = ["Horizontal", "Vertical", "Radial"];
/// From the centre of the space to a corner, where a radial gradient ends.
const CORNER: f32 = std::f32::consts::FRAC_1_SQRT_2;

pub struct Fill {
    intensity: f32,
    direction: usize,
}

impl Default for Fill {
    fn default() -> Self {
        Self { intensity: 1.0, direction: 0 }
    }
}

/// Where on the gradient (0..1) the point `x`, `y` of the space is.
fn along(direction: usize, x: f32, y: f32) -> f32 {
    let u = match direction {
        0 => x,
        1 => y,
        _ => ((x - 0.5).powi(2) + (y - 0.5).powi(2)).sqrt() / CORNER,
    };
    u.clamp(0.0, 1.0)
}

impl EffectKind for Fill {
    fn type_name(&self) -> &'static str { "Fill" }

    fn inputs(&self) -> Vec<PortDef> {
        vec![PortDef::new("gradient", PortType::Gradient)]
    }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Float { name: "amount".into(), value: self.intensity, min: 0.0, max: 1.0, step: 0.01, unit: "" },
            ParamDef::Choice { name: "Direction".into(), value: self.direction, options: DIRECTIONS.iter().map(|s| (*s).into()).collect() },
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => self.intensity = value.as_f32().clamp(0.0, 1.0),
            1 => self.direction = value.as_usize().min(DIRECTIONS.len() - 1),
            _ => {}
        }
    }

    fn render(&self, ctx: &RenderCtx, buf: &mut LayerBuffer) {
        for (t, strip) in buf.iter_mut().enumerate() {
            for (i, px) in strip.iter_mut().enumerate() {
                let (x, y) = ctx.geometry.position(t, i);
                let (color, alpha) = ctx.gradient.sample_with_alpha(along(self.direction, x, y));
                *px = Pixel { color, alpha: alpha * self.intensity };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gradient_runs_across_down_or_out_from_the_middle() {
        assert_eq!((along(0, 0.25, 0.9), along(1, 0.25, 0.9)), (0.25, 0.9));
        assert_eq!(along(2, 0.5, 0.5), 0.0);
        assert!((along(2, 1.0, 1.0) - 1.0).abs() < 1e-6 && (along(2, 0.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((along(2, 1.0, 0.5) - CORNER).abs() < 1e-6, "the middle of an edge is nearer than a corner");
    }
}
