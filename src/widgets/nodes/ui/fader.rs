use egui::{self, Color32, Ui};

use crate::engine::nodes::ui::common::MouseOverrideMode;
use crate::engine::nodes::ui::fader::{ports_for, step_of, FaderDisplay, FaderOrientation};
use crate::engine::types::*;
use crate::theme;
use crate::widgets::setup_ui;
use crate::widgets::fader::{self, highlight_alpha, FaderStyle};
use crate::widgets::nodes::node::{Detail, param_usize, NodeLayout, NodeWidget, node_identity, with_display};
use crate::widgets::nodes::types::UiPortDef;

const HIGHLIGHT_DURATION: f64 = 0.5;
const OVERRIDE_OVERLAY_COLOR: Color32 = theme::SEM_WARNING_FILL;
const OVERRIDE_ICON_COLOR: Color32 = theme::SEM_WARNING_BRIGHT;
const CENTER_LINE_COLOR: Color32 = theme::CENTER_LINE;

/// Icon string indicating how the override clears for the given mode.
pub fn override_mode_icon(mode: MouseOverrideMode) -> &'static str {
    match mode {
        MouseOverrideMode::PickupIncrease => egui_phosphor::regular::ARROW_UP,
        MouseOverrideMode::PickupDecrease => egui_phosphor::regular::ARROW_DOWN,
        MouseOverrideMode::ClearOnReset => egui_phosphor::regular::X,
        MouseOverrideMode::No => "",
    }
}

/// Paint the small reset-mode glyph at the top of `rect` (used when an
/// override is active).
pub fn draw_override_indicator(
    painter: &egui::Painter,
    rect: egui::Rect,
    mode: MouseOverrideMode,
    zoom: f32,
) {
    let icon = override_mode_icon(mode);
    if icon.is_empty() { return; }
    painter.text(
        egui::pos2(rect.center().x, rect.min.y + 4.0 * zoom),
        egui::Align2::CENTER_TOP,
        icon,
        egui::FontId::proportional(12.0 * zoom),
        OVERRIDE_ICON_COLOR,
    );
}

/// Where the knob's travel starts and how far it turns, in degrees: 0 is to
/// the right and the angle grows clockwise, so the gap is at the bottom.
const KNOB_START: f32 = 135.0;
const KNOB_SWEEP: f32 = 270.0;
/// Pointer travel for the knob's whole range, unzoomed.
const KNOB_THROW: f32 = 160.0;

fn knob_point(center: egui::Pos2, radius: f32, value: f32) -> egui::Pos2 {
    let (sin, cos) = (KNOB_START + KNOB_SWEEP * value.clamp(0.0, 1.0)).to_radians().sin_cos();
    center + egui::vec2(cos, sin) * radius
}

/// The part of the knob's arc between two values, as a line.
fn knob_arc(center: egui::Pos2, radius: f32, from: f32, to: f32) -> Vec<egui::Pos2> {
    let (lo, hi) = (from.min(to), from.max(to));
    let pieces = (((hi - lo) * 48.0).ceil() as usize).max(1);
    (0..=pieces).map(|k| knob_point(center, radius, lo + (hi - lo) * k as f32 / pieces as f32)).collect()
}

/// What a drag of `delta` pixels makes of `value`: up and right turn it up.
fn knob_drag(value: f32, delta: egui::Vec2, zoom: f32, fine: bool) -> f32 {
    let travel = (delta.x - delta.y) / (KNOB_THROW * zoom.max(0.1));
    (value + travel * if fine { fader::FINE_FACTOR } else { 1.0 }).clamp(0.0, 1.0)
}

/// The text of a fader's value: the step's number when it has steps.
fn value_text(position: f32, steps: usize) -> String {
    match step_of(position, steps) {
        Some((_, index)) => index.to_string(),
        None => format!("{position:.2}"),
    }
}

pub struct FaderWidget {
    id: NodeId,
    shared: SharedState,
    // Mirrored from engine display.
    name: String,
    orientation: FaderOrientation,
    output_value: f32,
    input_value: f32,
    inputs_enabled: bool,
    mouse_override: MouseOverrideMode,
    override_active: bool,
    override_value: f32,
    bipolar: bool,
    position: f32,
    steps: usize,
    /// The value under the hand during a drag, before it is put on a step.
    /// A fine drag adds small amounts, which a stepped position would swallow.
    drag_value: Option<f32>,
    /// Last timestamp the user touched the fader — drives port highlight.
    last_interact_time: Option<f64>,
}

impl FaderWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self {
            id,
            shared,
            name: String::new(),
            orientation: FaderOrientation::Vertical,
            output_value: 0.0,
            input_value: 0.0,
            inputs_enabled: false,
            mouse_override: MouseOverrideMode::No,
            override_active: false,
            override_value: 0.0,
            bipolar: false,
            position: 0.0,
            steps: 0,
            drag_value: None,
            last_interact_time: None,
        }
    }

    fn push_config(&self, mouse_value: Option<f32>, override_value: Option<Option<f32>>) {
        let mut shared = self.shared.lock();
        let mut cfg = serde_json::json!({
            "name": self.name,
        });
        if let Some(v) = mouse_value {
            cfg["mouse_value"] = serde_json::json!(v);
        }
        if let Some(ov) = override_value {
            cfg["override_value"] = match ov {
                Some(v) => serde_json::json!(v),
                None => serde_json::Value::Null,
            };
        }
        shared.pending_config = Some(cfg);
    }

    fn push_settings(&self) {
        self.push_config(None, None);
    }
}

impl NodeWidget for FaderWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    /// Restore port-affecting state directly from save_data. See
    /// `FaderGroupWidget::restore_from_save` for rationale.
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, params: &[(usize, crate::engine::types::ParamValue)]) {
        // Files from before the settings were params keep it in the config.
        self.inputs_enabled = match param_usize(params, 1) {
            Some(v) => v != 0,
            None => data.and_then(|d| d.get("inputs_enabled")).and_then(|v| v.as_bool()).unwrap_or(false),
        };
    }

    node_identity!("Fader");
    fn title(&self) -> &str { &self.name }
    fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
        self.push_config(None, None);
    }
    fn description(&self) -> &'static str {
        "Draggable fader. Optional signal input with override; double-click resets."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        UiPortDef::from_defs(&ports_for(self.inputs_enabled).0)
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        UiPortDef::from_defs(&ports_for(self.inputs_enabled).1)
    }

    fn layout(&self) -> NodeLayout { NodeLayout::compact() }
    fn min_width(&self) -> f32 { 80.0 }
    fn min_content_height(&self) -> f32 { 80.0 }
    fn resizable(&self) -> bool { true }

    fn output_highlight(&self, port_idx: usize, now: f64) -> f32 {
        if port_idx != 0 { return 0.0; }
        highlight_alpha(self.last_interact_time, now, HIGHLIGHT_DURATION)
    }

    fn input_highlight(&self, port_idx: usize, now: f64) -> f32 {
        if port_idx != 0 { return 0.0; }
        highlight_alpha(self.last_interact_time, now, HIGHLIGHT_DURATION)
    }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        // Sync from engine display.
        with_display::<FaderDisplay, _>(&self.shared, |d| {
            self.name = d.name.clone();
            self.orientation = d.orientation;
            self.output_value = d.output;
            self.input_value = d.input;
            self.inputs_enabled = d.inputs_enabled;
            self.mouse_override = d.mouse_override;
            self.override_active = d.override_active;
            self.override_value = d.override_value;
            self.bipolar = d.bipolar;
            self.position = d.position;
            self.steps = d.steps;
        });

        let avail = ui.available_size();
        if avail.x <= 0.0 || avail.y <= 0.0 { return; }

        let knob = self.orientation == FaderOrientation::Knob;
        let orient = match self.orientation {
            FaderOrientation::Horizontal => fader::Orientation::Horizontal,
            FaderOrientation::Vertical | FaderOrientation::Knob => fader::Orientation::Vertical,
        };
        let detail = Detail::of(zoom);

        let mouse_interactive = !self.inputs_enabled || self.mouse_override.allows_override();
        let sense = if mouse_interactive {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        };

        let (response, painter) = ui.allocate_painter(avail, sense);
        let rect = response.rect;

        // Main fill = the value the fader is "tracking":
        //   inputs disabled: where the fader stands
        //   inputs enabled:  input value (always visible; override drawn on top)
        let on_step = |v: f32| step_of(v, self.steps).map_or(v, |(position, _)| position);
        let main_value = if self.inputs_enabled { on_step(self.input_value) } else { self.position };
        let overridden = self.inputs_enabled && self.override_active;
        let style = FaderStyle::default();
        if knob {
            let side = rect.width().min(rect.height());
            let stroke = (side * 0.09).clamp(1.5, 8.0 * zoom.max(0.5));
            let center = rect.center();
            let radius = (side * 0.5 - stroke).max(1.0);
            let zero = if self.bipolar { 0.5 } else { 0.0 };
            painter.add(egui::Shape::line(knob_arc(center, radius, 0.0, 1.0), egui::Stroke::new(stroke, style.bg)));
            if (main_value - zero).abs() > 1e-4 {
                painter.add(egui::Shape::line(knob_arc(center, radius, zero, main_value), egui::Stroke::new(stroke, style.fill)));
            }
            if overridden {
                painter.add(egui::Shape::line(
                    knob_arc(center, radius, zero, on_step(self.override_value)),
                    egui::Stroke::new(stroke, OVERRIDE_OVERLAY_COLOR),
                ));
            }
            if self.steps >= 2 && detail >= Detail::Reduced && radius * KNOB_SWEEP.to_radians() / (self.steps - 1) as f32 >= 4.0 {
                for k in 0..self.steps {
                    let at = k as f32 / (self.steps - 1) as f32;
                    painter.line_segment(
                        [knob_point(center, radius - stroke * 0.5, at), knob_point(center, radius + stroke * 0.5, at)],
                        egui::Stroke::new(1.0_f32, CENTER_LINE_COLOR),
                    );
                }
            }
            let shown = if overridden { on_step(self.override_value) } else { main_value };
            painter.line_segment(
                [knob_point(center, radius * 0.45, shown), knob_point(center, radius - stroke * 0.5, shown)],
                egui::Stroke::new(1.5 * zoom.max(0.5), theme::TEXT),
            );
            if detail >= Detail::Reduced {
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    value_text(shown, self.steps),
                    egui::FontId::proportional((side * 0.2).clamp(8.0 * zoom, 24.0 * zoom)),
                    theme::TEXT,
                );
            }
            if overridden && detail >= Detail::Reduced {
                draw_override_indicator(&painter, rect, self.mouse_override, zoom);
            }
        } else {
            if self.bipolar {
                painter.rect_filled(rect, style.corner_radius, style.bg);
                fader::draw_bipolar_fill(&painter, rect, main_value, orient, style.fill);
                fader::draw_bipolar_center_line(&painter, rect, orient, CENTER_LINE_COLOR);
                if let Some(b) = style.border {
                    painter.rect_stroke(rect, style.corner_radius,
                        egui::Stroke::new(1.0_f32, b), egui::StrokeKind::Inside);
                }
            } else {
                fader::draw_fader(&painter, rect, main_value, orient, &style, false);
            }

            // Override overlay on top: shows where the user-held value sits.
            if overridden {
                if self.bipolar {
                    fader::draw_bipolar_fill(&painter, rect, on_step(self.override_value), orient, OVERRIDE_OVERLAY_COLOR);
                } else {
                    fader::draw_fader_overlay(&painter, rect, on_step(self.override_value), orient, OVERRIDE_OVERLAY_COLOR);
                }
                if detail >= Detail::Reduced {
                    draw_override_indicator(&painter, rect, self.mouse_override, zoom);
                }
            }

            // A short mark at each step, on the side the fill does not start from.
            let length = match orient {
                fader::Orientation::Vertical => rect.height(),
                fader::Orientation::Horizontal => rect.width(),
            };
            if self.steps >= 2 && detail >= Detail::Reduced && length / (self.steps - 1) as f32 >= 4.0 {
                let mark = 5.0 * zoom;
                for k in 0..self.steps {
                    let at = k as f32 / (self.steps - 1) as f32;
                    let ends = match orient {
                        fader::Orientation::Vertical => {
                            let y = rect.max.y - at * rect.height();
                            [egui::pos2(rect.max.x - mark, y), egui::pos2(rect.max.x, y)]
                        }
                        fader::Orientation::Horizontal => {
                            let x = rect.min.x + at * rect.width();
                            [egui::pos2(x, rect.min.y), egui::pos2(x, rect.min.y + mark)]
                        }
                    };
                    painter.line_segment(ends, egui::Stroke::new(1.0_f32, CENTER_LINE_COLOR));
                }
                if detail == Detail::Full {
                    painter.text(
                        rect.left_top() + egui::vec2(4.0, 3.0) * zoom,
                        egui::Align2::LEFT_TOP,
                        value_text(if overridden { self.override_value } else { main_value }, self.steps),
                        egui::FontId::proportional(11.0 * zoom),
                        theme::TEXT,
                    );
                }
            }
        }

        // Handle interaction.
        if mouse_interactive {
            let overriding = self.inputs_enabled && self.mouse_override.allows_override();
            let stands = if overriding {
                if self.override_active { self.override_value } else { self.input_value }
            } else {
                self.position
            };
            if response.drag_started() {
                self.drag_value = Some(stands);
            } else if !response.dragged() {
                self.drag_value = None;
            }
            let mut v = self.drag_value.unwrap_or(stands);
            let before = v;
            let changed = if knob {
                if response.dragged() {
                    v = knob_drag(v, response.drag_delta(), zoom, ui.input(|i| i.modifiers.shift));
                }
                response.dragged()
            } else {
                fader::handle_fader_interaction(ui, &response, rect, orient, &mut v)
            };
            if self.drag_value.is_some() {
                self.drag_value = Some(v);
            }
            let now = ui.ctx().input(|i| i.time);

            if response.double_clicked() {
                self.last_interact_time = Some(now);
                if overriding {
                    // Clear override; fader will resume tracking input.
                    self.push_config(None, Some(None));
                } else {
                    let reset = if self.bipolar { 0.5 } else { 0.0 };
                    self.push_config(Some(reset), None);
                }
            } else if changed || (v - before).abs() > f32::EPSILON {
                self.last_interact_time = Some(now);
                if overriding {
                    self.push_config(None, Some(Some(v)));
                } else {
                    self.push_config(Some(v), None);
                }
            }
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("Name");
            if crate::widgets::nodes::node::name_edit(ui, self.id, &mut self.name).changed() {
                changed = true;
            }
        });
        ui.separator();
        setup_ui::section(ui, "State");
        if self.inputs_enabled {
            ui.horizontal(|ui| {
                ui.label("Input");
                ui.colored_label(theme::TEXT_MUTED, format!("{:.3}", self.input_value));
            });
        }
        if self.override_active {
            ui.horizontal(|ui| {
                ui.label("Override");
                ui.colored_label(theme::SEM_WARNING, format!("{:.3}", self.override_value));
            });
        }
        ui.horizontal(|ui| {
            ui.label("Output");
            ui.colored_label(theme::TEXT, format!("{:.3}", self.output_value));
        });

        if changed { self.push_settings(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_knob_turns_from_bottom_left_over_the_top_to_bottom_right() {
        let c = egui::pos2(50.0, 50.0);
        let (lo, mid, hi) = (knob_point(c, 10.0, 0.0), knob_point(c, 10.0, 0.5), knob_point(c, 10.0, 1.0));
        assert!(lo.x < 50.0 && lo.y > 50.0 && hi.x > 50.0 && hi.y > 50.0);
        assert!((mid.x - 50.0).abs() < 1e-3 && (mid.y - 40.0).abs() < 1e-3);
        let arc = knob_arc(c, 10.0, 0.75, 0.25);
        assert!((arc[0] - knob_point(c, 10.0, 0.25)).length() < 1e-3 && (arc[arc.len() - 1] - knob_point(c, 10.0, 0.75)).length() < 1e-3);
        // Up and right turn it up, Shift ten times finer, and it stops at the ends.
        assert!((knob_drag(0.5, egui::vec2(0.0, -16.0), 1.0, false) - 0.6).abs() < 1e-6);
        assert!((knob_drag(0.5, egui::vec2(16.0, 0.0), 1.0, true) - 0.51).abs() < 1e-6);
        assert_eq!(knob_drag(0.9, egui::vec2(0.0, -400.0), 2.0, false), 1.0);
        assert_eq!((value_text(0.5, 5), value_text(0.5, 0)), ("2".to_string(), "0.50".to_string()));
    }

    #[test]
    fn the_input_port_comes_back_from_either_form_of_a_saved_fader() {
        let old = serde_json::json!({ "inputs_enabled": true });
        let mut f = FaderWidget::new(NodeId(1), new_shared_state(1, 1));
        f.restore_from_save(Some(&old), &[]);
        assert_eq!(f.ui_inputs().len(), 1);
        let mut f = FaderWidget::new(NodeId(1), new_shared_state(1, 1));
        f.restore_from_save(None, &[(1, ParamValue::Bool(true))]);
        assert_eq!(f.ui_inputs().len(), 1);
        let mut f = FaderWidget::new(NodeId(1), new_shared_state(1, 1));
        f.restore_from_save(None, &[]);
        assert!(f.ui_inputs().is_empty());
    }
}
