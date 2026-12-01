//! The directions an effect can travel in, shared by every effect that moves.

/// Names for the Direction dropdown; the order is saved with projects.
pub const DIRECTIONS: [&str; 6] = ["Right", "Left", "Outward", "Inward", "Down", "Up"];

/// Where a position falls on the axis of `direction`, and whether things move
/// toward larger values of it (`-1.0`, a pattern `u / len - phase`) or
/// smaller ones (`1.0`).
pub fn axis(direction: usize, x: f32, y: f32) -> (f32, f32) {
    match direction {
        0 => (x, -1.0),
        1 => (x, 1.0),
        2 => ((x - 0.5).abs() * 2.0, -1.0),
        3 => ((x - 0.5).abs() * 2.0, 1.0),
        4 => (y, -1.0),
        _ => (y, 1.0),
    }
}

/// Distance travelled along `direction`: 0 where things start, 1 where they
/// leave, for a position `x`, `y`.
pub fn progress(direction: usize, x: f32, y: f32) -> f32 {
    let (u, sign) = axis(direction, x, y);
    if sign < 0.0 { u } else { 1.0 - u }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
