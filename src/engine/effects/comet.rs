//! Comet Burst: each trigger launches a head that crosses the group once,
//! with a tail fading out behind it.

use crate::color::Rgb;
use crate::engine::types::*;

use super::direction::Travel;
use super::node::{EffectKind, RenderCtx, UpdateCtx};
use super::{LayerBuffer, Pixel};

/// Comets alive at once; more than this and the oldest is dropped.
const MAX_BURSTS: usize = 24;

pub struct Comet {
    lifetime: f32,
    tail: f32,
    travel: Travel,
    intensity: f32,
    /// Age in seconds of each live comet, oldest first.
    bursts: Vec<f32>,
}

impl Default for Comet {
    fn default() -> Self {
        Self { lifetime: 1.0, tail: 0.3, travel: Travel::default(), intensity: 1.0, bursts: Vec::new() }
    }
}

/// Where along the tail (0 at the head, 1 at its end) a point is and how
/// bright it is; `None` ahead of the head and behind the end of the tail.
fn tail_at(s: f32, age: f32, lifetime: f32, tail: f32) -> Option<(f32, f32)> {
    let behind = age / lifetime - s;
    if behind < 0.0 || behind >= tail {
        return None;
    }
    let along = behind / tail;
    Some((along, 1.0 - along))
}

impl EffectKind for Comet {
    fn type_name(&self) -> &'static str { "Comet Burst" }

    fn inputs(&self) -> Vec<PortDef> {
        vec![PortDef::new("trigger", PortType::Logic), PortDef::new("gradient", PortType::Gradient)]
    }

    fn trigger_ports(&self) -> Vec<usize> { vec![0] }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Float { name: "Lifetime".into(), value: self.lifetime, min: 0.1, max: 10.0, step: 0.05, unit: "s" },
            ParamDef::Float { name: "Tail".into(), value: self.tail, min: 0.02, max: 1.0, step: 0.01, unit: "" },
            self.travel.direction_param(),
            ParamDef::Float { name: "amount".into(), value: self.intensity, min: 0.0, max: 1.0, step: 0.01, unit: "" },
            // Last, because settings are saved by their place in this list.
            self.travel.angle_param(),
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        match index {
            0 => self.lifetime = value.as_f32().max(0.05),
            1 => self.tail = value.as_f32().clamp(0.01, 1.0),
            2 => self.travel.set_direction(value),
            4 => self.travel.set_angle(value),
            3 => self.intensity = value.as_f32().clamp(0.0, 1.0),
            _ => {}
        }
    }

    fn update(&mut self, ctx: &UpdateCtx) {
        for age in self.bursts.iter_mut() {
            *age += ctx.dt;
        }
        // Gone once the end of the tail has left the group.
        let (lifetime, tail) = (self.lifetime, self.tail);
        self.bursts.retain(|age| age / lifetime - tail < 1.0);
        for _ in 0..ctx.triggers.first().copied().unwrap_or(0) {
            self.bursts.push(0.0);
        }
        if self.bursts.len() > MAX_BURSTS {
            let extra = self.bursts.len() - MAX_BURSTS;
            self.bursts.drain(..extra);
        }
    }

    fn render(&self, ctx: &RenderCtx, buf: &mut LayerBuffer) {
        if self.bursts.is_empty() {
            return;
        }
        for (t, strip) in buf.iter_mut().enumerate() {
            for (i, px) in strip.iter_mut().enumerate() {
                let (x, y) = ctx.geometry.position(t, i);
                let s = self.travel.progress(x, y);
                let (mut total, mut color) = (0.0f32, Rgb::BLACK);
                for &age in &self.bursts {
                    if let Some((along, brightness)) = tail_at(s, age, self.lifetime, self.tail) {
                        let (c, a) = ctx.gradient.sample_with_alpha(along);
                        let w = brightness * a;
                        total += w;
                        color = Rgb::new(color.r + c.r * w, color.g + c.g * w, color.b + c.b * w);
                    }
                }
                if total > 0.0 {
                    *px = Pixel { color: color.scaled(1.0 / total), alpha: total.min(1.0) * self.intensity };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_is_halfway_at_half_the_lifetime_with_the_tail_behind_it() {
        let (along, bright) = tail_at(0.5, 0.5, 1.0, 0.3).unwrap();
        assert!(along.abs() < 1e-6 && (bright - 1.0).abs() < 1e-6);
        let (along, bright) = tail_at(0.35, 0.5, 1.0, 0.3).unwrap();
        assert!((along - 0.5).abs() < 1e-5 && (bright - 0.5).abs() < 1e-5);
        assert!(tail_at(0.6, 0.5, 1.0, 0.3).is_none(), "nothing ahead of the head");
        assert!(tail_at(0.15, 0.5, 1.0, 0.3).is_none(), "nothing past the end of the tail");
    }

    #[test]
    fn comets_expire_when_their_tail_has_left_and_are_capped() {
        let mut c = Comet::default();
        c.update(&UpdateCtx { dt: 0.0, triggers: &[2] });
        assert_eq!(c.bursts.len(), 2);
        c.update(&UpdateCtx { dt: 1.2, triggers: &[0] });
        assert_eq!(c.bursts.len(), 2, "the head is out but the tail is still crossing");
        c.update(&UpdateCtx { dt: 0.2, triggers: &[0] });
        assert!(c.bursts.is_empty());
        c.update(&UpdateCtx { dt: 0.0, triggers: &[100] });
        assert_eq!(c.bursts.len(), MAX_BURSTS);
    }
}
