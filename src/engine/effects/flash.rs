//! Flash Burst: each trigger lights the whole group and lets it decay.

use crate::engine::types::*;

use super::node::{EffectKind, RenderCtx, UpdateCtx};
use super::{LayerBuffer, Pixel};

pub struct Flash {
    decay: f32,
    intensity: f32,
    /// Seconds since the last trigger; infinite until the first one.
    age: f32,
}

impl Default for Flash {
    fn default() -> Self {
        Self { decay: 0.4, intensity: 1.0, age: f32::INFINITY }
    }
}

/// Brightness `age` seconds after a trigger. Squared so that the flash drops
/// fast and lingers at the end, which reads as a flash and not a fade; it
/// reaches exactly zero at `decay`.
fn level(age: f32, decay: f32) -> f32 {
    let left = 1.0 - age / decay;
    if left <= 0.0 { 0.0 } else { left * left }
}

impl EffectKind for Flash {
    fn type_name(&self) -> &'static str { "Flash Burst" }

    fn inputs(&self) -> Vec<PortDef> {
        vec![PortDef::new("trigger", PortType::Logic), PortDef::new("gradient", PortType::Gradient)]
    }

    fn trigger_ports(&self) -> Vec<usize> { vec![0] }

    fn params(&self) -> Vec<ParamDef> {
        vec![
            ParamDef::Float { name: "Decay".into(), value: self.decay, min: 0.02, max: 5.0, step: 0.01, unit: "s" },
            ParamDef::Float { name: "amount".into(), value: self.intensity, min: 0.0, max: 1.0, step: 0.01, unit: "" },
        ]
    }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        let v = value.as_f32();
        match index {
            0 => self.decay = v.max(0.01),
            1 => self.intensity = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    fn update(&mut self, ctx: &UpdateCtx) {
        self.age += ctx.dt;
        // Any number of triggers in one tick restart at full once.
        if ctx.triggers.first().copied().unwrap_or(0) > 0 {
            self.age = 0.0;
        }
    }

    fn render(&self, ctx: &RenderCtx, buf: &mut LayerBuffer) {
        let level = level(self.age, self.decay);
        if level <= 0.0 {
            return;
        }
        for (t, strip) in buf.iter_mut().enumerate() {
            for (i, px) in strip.iter_mut().enumerate() {
                let (x, _) = ctx.geometry.position(t, i);
                let (color, alpha) = ctx.gradient.sample_with_alpha(x.clamp(0.0, 1.0));
                *px = Pixel { color, alpha: alpha * level * self.intensity };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flash_starts_full_and_decays_to_zero() {
        assert_eq!(level(0.0, 0.4), 1.0);
        assert!(level(0.2, 0.4) < level(0.1, 0.4));
        assert_eq!(level(0.4, 0.4), 0.0);
        assert_eq!(level(f32::INFINITY, 0.4), 0.0, "dark before the first trigger");
    }

    #[test]
    fn a_retrigger_restarts_at_full() {
        let mut f = Flash::default();
        f.update(&UpdateCtx { dt: 0.0, triggers: &[1] });
        f.update(&UpdateCtx { dt: 0.3, triggers: &[0] });
        assert!(level(f.age, f.decay) < 0.1);
        f.update(&UpdateCtx { dt: 0.001, triggers: &[2] });
        assert_eq!(level(f.age, f.decay), 1.0);
        f.update(&UpdateCtx { dt: 1.0, triggers: &[0] });
        assert_eq!(level(f.age, f.decay), 0.0);
    }
}
