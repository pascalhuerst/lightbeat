use egui::{self, Align2, FontId, Pos2, Sense, Stroke, Ui, Vec2};

use crate::engine::nodes::ui::angle_dial::{AngleDialDisplay, FULL_TURN, ports};
use crate::engine::types::*;
use crate::theme;
use crate::widgets::nodes::node::{Detail, NodeLayout, NodeWidget, node_identity, with_display};
use crate::widgets::nodes::types::UiPortDef;

/// What Shift snaps a drag to, in degrees.
const SNAP: f32 = 15.0;

pub struct AngleDialWidget {
    id: NodeId,
    shared: SharedState,
    name: String,
    /// Mirrored from the engine, so a drag here and an edit in the inspector
    /// or by a mapping show the same angle.
    angle: f32,
}

/// The angle in degrees of `pointer` as seen from `center`: 0 to the right,
/// clockwise, since the screen's y grows downward. Snapped when asked.
pub fn angle_at(center: Pos2, pointer: Pos2, snap: bool) -> f32 {
    let d = pointer - center;
    let angle = d.y.atan2(d.x).to_degrees().rem_euclid(FULL_TURN);
    if snap { ((angle / SNAP).round() * SNAP).rem_euclid(FULL_TURN) } else { angle }
}

/// Where on a circle the handle for `angle` sits.
pub fn handle_at(center: Pos2, radius: f32, angle: f32) -> Pos2 {
    let (sin, cos) = angle.to_radians().sin_cos();
    center + Vec2::new(cos, sin) * radius
}

impl AngleDialWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self { id, shared, name: String::new(), angle: 0.0 }
    }

    fn push_angle(&self) {
        self.shared.lock().pending_params.push((0, ParamValue::Float(self.angle)));
    }

    fn push_name(&self) {
        self.shared.lock().pending_config = Some(serde_json::json!({ "name": self.name }));
    }
}

impl NodeWidget for AngleDialWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    node_identity!("Angle Dial");
    fn title(&self) -> &str { &self.name }
    fn description(&self) -> &'static str {
        "A handle you turn on a circle. Outputs the angle in degrees (0 to the right, clockwise) and as a phase."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&ports().0) }
    fn ui_outputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&ports().1) }

    fn layout(&self) -> NodeLayout { NodeLayout::compact() }
    fn min_width(&self) -> f32 { 100.0 }
    fn min_content_height(&self) -> f32 { 100.0 }
    fn resizable(&self) -> bool { true }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        with_display::<AngleDialDisplay, _>(&self.shared, |d| {
            self.name = d.name.clone();
            self.angle = d.angle;
        });

        let avail = ui.available_size();
        let side = avail.x.min(avail.y).max(1.0);
        let (resp, painter) = ui.allocate_painter(Vec2::splat(side), Sense::click_and_drag());
        let rect = resp.rect;
        let center = rect.center();
        let handle_r = (6.0 * zoom.max(0.5)).min(side * 0.12);
        let radius = (side * 0.5 - handle_r - 1.0).max(1.0);
        let detail = Detail::of(zoom);

        painter.circle_filled(center, radius, theme::PLOT_BG);
        painter.circle_stroke(center, radius, Stroke::new(1.5 * zoom.max(0.5), theme::PLOT_FRAME));
        if detail >= Detail::Reduced {
            // A tick each quarter turn; the one at 0 is longer, to read the
            // dial's zero without the number.
            for quarter in 0..4u8 {
                let angle = f32::from(quarter) * 90.0;
                let inner = if quarter == 0 { 0.78 } else { 0.88 };
                painter.line_segment(
                    [handle_at(center, radius * inner, angle), handle_at(center, radius, angle)],
                    Stroke::new(1.0_f32, theme::PLOT_GRID),
                );
            }
        }

        let handle = handle_at(center, radius, self.angle);
        painter.line_segment([center, handle], Stroke::new(1.5 * zoom.max(0.5), theme::HIGHLIGHT.gamma_multiply(0.5)));
        painter.circle_filled(handle, handle_r, theme::SEM_PRIMARY);
        painter.circle_stroke(handle, handle_r, Stroke::new(1.5_f32, theme::PLOT_BG));

        if detail >= Detail::Reduced {
            let text = format!("{:.0}°", self.angle.rem_euclid(FULL_TURN));
            let font = FontId::proportional((side * 0.2).clamp(8.0 * zoom, 28.0 * zoom));
            // A plate under the number, since the hand runs through the middle.
            let galley = painter.layout_no_wrap(text, font, theme::TEXT);
            let plate = egui::Rect::from_center_size(center, galley.size() + Vec2::splat(4.0 * zoom));
            painter.rect_filled(plate, 3.0 * zoom, theme::PLOT_BG);
            painter.galley(Align2::CENTER_CENTER.anchor_size(center, galley.size()).min, galley, theme::TEXT);
        }

        // Drag or click turns the handle to the pointer, Shift snaps to steps
        // of 15 degrees, double-click goes back to 0.
        if resp.double_clicked() {
            self.angle = 0.0;
            self.push_angle();
        } else if (resp.dragged() || resp.clicked() || resp.drag_started())
            && let Some(p) = resp.interact_pointer_pos()
            && p != center
        {
            self.angle = angle_at(center, p, ui.input(|i| i.modifiers.shift));
            self.push_angle();
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Name");
            if crate::widgets::nodes::node::name_edit(ui, self.id, &mut self.name).changed() {
                self.push_name();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_gives_the_angle_clockwise_from_the_right() {
        let c = Pos2::new(50.0, 50.0);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(near(angle_at(c, Pos2::new(90.0, 50.0), false), 0.0));
        assert!(near(angle_at(c, Pos2::new(50.0, 90.0), false), 90.0), "down on screen is 90");
        assert!(near(angle_at(c, Pos2::new(10.0, 50.0), false), 180.0));
        assert!(near(angle_at(c, Pos2::new(50.0, 10.0), false), 270.0));
        assert!(near(angle_at(c, Pos2::new(90.0, 46.0), true), 0.0), "just under a full turn snaps to 0, not 360");
        assert!(near(angle_at(c, Pos2::new(80.0, 82.0), true), 45.0));
        let h = handle_at(c, 10.0, 90.0);
        assert!(near(h.x, 50.0) && near(h.y, 60.0));
        assert!(near(angle_at(c, handle_at(c, 10.0, 213.0), false), 213.0));
    }
}
