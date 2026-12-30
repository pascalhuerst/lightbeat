//! The directions an effect can travel in, shared by every effect that moves.

use crate::engine::types::{ParamDef, ParamValue};

/// Names for the Direction dropdown; the order is saved with projects, so new
/// ones go at the end.
pub const DIRECTIONS: [&str; 7] = ["Right", "Left", "Outward", "Inward", "Down", "Up", "Angle"];
/// The entry that travels along `Travel::angle`.
pub const ANGLE: usize = 6;
/// The setting that entry reads; the widget hides it for the other entries.
pub const ANGLE_PARAM: &str = "Angle";

/// Where an effect travels: one of `DIRECTIONS`, and for "Angle" the angle in
/// degrees, 0 to the right and turning clockwise as seen in the Space picture
/// (90 is down).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Travel {
    pub direction: usize,
    pub angle: f32,
}

impl Travel {
    pub fn direction_param(&self) -> ParamDef {
        ParamDef::Choice { name: "Direction".into(), value: self.direction, options: DIRECTIONS.iter().map(|s| (*s).into()).collect() }
    }

    pub fn angle_param(&self) -> ParamDef {
        ParamDef::Float { name: ANGLE_PARAM.into(), value: self.angle, min: 0.0, max: 360.0, step: 1.0, unit: "°" }
    }

    pub fn set_direction(&mut self, value: ParamValue) {
        self.direction = value.as_usize().min(DIRECTIONS.len() - 1);
    }

    pub fn set_angle(&mut self, value: ParamValue) {
        self.angle = value.as_f32().rem_euclid(360.0);
    }

    /// Where a position falls on the axis of travel, and whether things move
    /// toward larger values of it (`-1.0`, a pattern `u / len - phase`) or
    /// smaller ones (`1.0`).
    pub fn axis(&self, x: f32, y: f32) -> (f32, f32) {
        match self.direction {
            0 => (x, -1.0),
            1 => (x, 1.0),
            2 => ((x - 0.5).abs() * 2.0, -1.0),
            3 => ((x - 0.5).abs() * 2.0, 1.0),
            4 => (y, -1.0),
            5 => (y, 1.0),
            _ => {
                let (sin, cos) = self.angle.to_radians().sin_cos();
                // Scaled so the space's corners are the ends of the axis: a
                // diagonal then takes as long to cross as a straight run.
                let reach = (cos.abs() + sin.abs()).max(1e-6);
                (0.5 + ((x - 0.5) * cos + (y - 0.5) * sin) / reach, -1.0)
            }
        }
    }

    /// Distance travelled: 0 where things start, 1 where they leave, for a
    /// position `x`, `y`.
    pub fn progress(&self, x: f32, y: f32) -> f32 {
        let (u, sign) = self.axis(x, y);
        if sign < 0.0 { u } else { 1.0 - u }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(direction: usize, x: f32, y: f32) -> f32 {
        Travel { direction, angle: 0.0 }.progress(x, y)
    }

    #[test]
    fn progress_starts_where_the_direction_starts() {
        assert_eq!(progress(0, 0.0, 0.3), 0.0);
        assert_eq!(progress(1, 1.0, 0.3), 0.0);
        assert_eq!(progress(2, 0.5, 0.3), 0.0);
        assert_eq!(progress(3, 0.0, 0.3), 0.0);
        assert_eq!(progress(4, 0.7, 0.0), 0.0);
        assert_eq!(progress(5, 0.7, 1.0), 0.0);
        assert!((progress(0, 0.25, 0.0) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn an_angle_is_the_straight_directions_and_everything_between() {
        let at = |angle: f32, x, y| Travel { direction: ANGLE, angle }.progress(x, y);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        // 0 is Right, 90 Down, 180 Left, 270 Up.
        assert!(near(at(0.0, 0.25, 0.9), 0.25) && near(at(90.0, 0.9, 0.25), 0.25));
        assert!(near(at(180.0, 0.25, 0.9), 0.75) && near(at(270.0, 0.9, 0.25), 0.75));
        // A diagonal runs from one corner to the opposite one.
        assert!(near(at(45.0, 0.0, 0.0), 0.0) && near(at(45.0, 1.0, 1.0), 1.0) && near(at(45.0, 0.5, 0.5), 0.5));
        assert!(near(at(45.0, 1.0, 0.0), 0.5), "the other diagonal is crossed halfway");
        let mut t = Travel::default();
        t.set_angle(ParamValue::Float(-90.0));
        assert_eq!(t.angle, 270.0);
    }
}
