//! The flash of a trigger control: lit at once, fading out over a fraction of
//! a second. A trigger pulse lasts about a tick and the UI mirror is read
//! every 16th, so the lit state has to be made here, from a counter that the
//! engine node counts up on every fire.

use egui::{Color32, Ui};

use crate::theme;

/// How long a flash takes to fade out.
pub const FLASH_SECS: f64 = 0.18;

/// A mouse click flashes at once; the engine's counter then moves a frame or
/// two later for that same fire. Within this time the move is not a new fire.
const MIRROR_LAG_SECS: f64 = 0.12;

/// 1 at the start of a flash and 0 at its end, easing out so that it stays
/// bright a moment and then goes.
pub fn flash_level(started: Option<f64>, now: f64) -> f32 {
    let Some(t) = started else { return 0.0 };
    let age = now - t;
    if !(0.0..FLASH_SECS).contains(&age) { return 0.0; }
    let left = 1.0 - (age / FLASH_SECS) as f32;
    left * left
}

#[derive(Debug, Clone, Default)]
pub struct Flash {
    /// The engine's counter as last seen; `None` until the first look, so a
    /// loaded project does not flash for fires it did before.
    seen: Option<u64>,
    started: Option<f64>,
    by_mouse: bool,
    held: bool,
}

impl Flash {
    /// The engine's fire counter, read from the mirror every frame.
    pub fn observe(&mut self, count: u64, now: f64) {
        let moved = self.seen.is_some_and(|s| s != count);
        self.seen = Some(count);
        if !moved { return; }
        let own_echo = self.by_mouse && self.started.is_some_and(|t| now - t < MIRROR_LAG_SECS);
        if !own_echo {
            self.started = Some(now);
            self.by_mouse = false;
        }
    }

    /// A click: the pointer let go on the control.
    pub fn click(&mut self, now: f64) {
        self.started = Some(now);
        self.by_mouse = true;
    }

    /// Whether the pointer is down on the control right now.
    pub fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    /// How lit it is, 0..=1: fully while held, fading after.
    pub fn level(&self, now: f64) -> f32 {
        if self.held { 1.0 } else { flash_level(self.started, now) }
    }

    /// Repaint while a flash fades, and only then.
    pub fn keep_alive(&self, ui: &Ui, now: f64) {
        if flash_level(self.started, now) > 0.0 {
            ui.ctx().request_repaint();
        }
    }
}

/// `base` taken toward the lit colour by `level`.
pub fn lit(base: Color32, level: f32) -> Color32 {
    theme::mix_color(base, theme::SEM_PRIMARY, level)
}

/// The text colour that goes with `lit`.
pub fn lit_text(base: Color32, level: f32) -> Color32 {
    theme::mix_color(base, theme::ON_LIGHT, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flash_starts_full_and_is_gone_after_its_time() {
        assert_eq!(flash_level(None, 5.0), 0.0);
        assert_eq!(flash_level(Some(1.0), 1.0), 1.0);
        let mid = flash_level(Some(1.0), 1.0 + FLASH_SECS / 2.0);
        assert!(mid > 0.0 && mid < 1.0);
        assert!(flash_level(Some(1.0), 1.0 + FLASH_SECS / 4.0) > mid);
        assert_eq!(flash_level(Some(1.0), 1.0 + FLASH_SECS), 0.0);
        assert_eq!(flash_level(Some(1.0), 0.5), 0.0, "not before it began");
    }

    #[test]
    fn the_first_look_does_not_flash_and_a_moved_counter_does() {
        let mut f = Flash::default();
        f.observe(7, 1.0);
        assert_eq!(f.level(1.0), 0.0);
        f.observe(7, 1.1);
        assert_eq!(f.level(1.1), 0.0);
        f.observe(8, 2.0);
        assert_eq!(f.level(2.0), 1.0);
    }

    #[test]
    fn a_click_and_its_own_echo_from_the_engine_are_one_flash() {
        let mut f = Flash::default();
        f.observe(0, 0.0);
        f.click(1.0);
        f.observe(1, 1.03);
        assert_eq!(f.level(1.03), flash_level(Some(1.0), 1.03), "not restarted");
        f.observe(2, 1.5);
        assert_eq!(f.level(1.5), 1.0, "a later fire is a new flash");
    }

    #[test]
    fn held_is_fully_lit() {
        let mut f = Flash::default();
        f.set_held(true);
        assert_eq!(f.level(3.0), 1.0);
        f.set_held(false);
        assert_eq!(f.level(3.0), 0.0);
    }
}
