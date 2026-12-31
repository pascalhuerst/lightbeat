use egui::{self, Rect, Sense, StrokeKind, Ui, Vec2};

use crate::engine::nodes::transport::step_sequencer::{
    ports_for, Lights, StepMode, StepSequencerConfig, StepSequencerDisplay, DEFAULT_LIGHTS, LIGHT_NAMES,
};
use crate::engine::types::*;
use crate::theme;
use crate::widgets::fader::{self, FaderStyle, Orientation};
use crate::widgets::nodes::node::{NodeWidget, node_identity, with_display};
use crate::widgets::nodes::types::UiPortDef;

pub struct StepSequencerWidget {
    id: NodeId,
    shared: SharedState,
    /// Mirror of engine mode — drives `ui_inputs` so the input port matches.
    mode: StepMode,
    /// Mirror of the step count: the `toggle` and `lights` buses are as wide.
    steps: usize,
    lights: Lights,
}

impl StepSequencerWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self {
            id,
            shared,
            mode: StepMode::Phase,
            steps: 8,
            lights: DEFAULT_LIGHTS,
        }
    }
}

impl NodeWidget for StepSequencerWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    node_identity!("Step Sequencer");
    fn description(&self) -> &'static str { "N-step pattern of values. In Phase mode a phase wire picks the step; in Trigger mode each trigger advances it and a rising edge on reset goes back to step 0; in Index mode a number names the step. Outputs the current step value, its index and a per-step trigger." }

    fn ui_inputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&ports_for(self.mode, self.steps).0) }
    fn ui_outputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&ports_for(self.mode, self.steps).1) }

    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, ParamValue)]) {
        let Some(data) = data else { return };
        let cfg = StepSequencerConfig::from_value(data);
        self.steps = cfg.steps().unwrap_or(self.steps);
        self.mode = cfg.step_mode().unwrap_or(self.mode);
        self.lights = cfg.lights().unwrap_or(self.lights);
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        ui.label("Lights").on_hover_text("The colours of the lights output: a step that is off, one that is on, and the step being played, which is laid over the other two");
        let mut changed = false;
        for (name, color) in LIGHT_NAMES.iter().zip(&mut self.lights) {
            ui.horizontal(|ui| {
                changed |= ui.color_edit_button_rgb(color).changed();
                ui.label(*name);
            });
        }
        if changed {
            self.shared.lock().pending_config = Some(StepSequencerConfig::lights_only(self.lights).to_value());
        }
    }

    fn min_width(&self) -> f32 { 160.0 }
    fn min_content_height(&self) -> f32 { 80.0 }
    fn resizable(&self) -> bool { true }


    fn show_content(&mut self, ui: &mut Ui, _zoom: f32) {
        let (values, current_step, active, mode) = with_display::<StepSequencerDisplay, _>(&self.shared, |d| (d.values.clone(), d.current_step, d.active, d.mode)).unwrap_or((vec![0.0; self.steps], 0, false, self.mode));
        self.mode = mode;
        self.steps = values.len();

        let num_steps = values.len();
        let available_width = ui.available_width();
        let step_width = available_width / num_steps as f32;
        let height = ui.available_height().max(1.0);

        let (response, painter) =
            ui.allocate_painter(Vec2::new(available_width, height), Sense::click_and_drag());
        let rect = response.rect;

        let style = FaderStyle {
            // Border off; we paint a single outer stroke below to avoid double-draws.
            border: None,
            ..FaderStyle::default()
        };
        let active_fill = style.fill_active;
        let line_color = theme::PLOT_FRAME;

        // Use rounded pixel-aligned x boundaries so separator lines render
        // crisply for any step count (sub-pixel `line_segment` lines were
        // disappearing for some columns at large step counts).
        let x_at = |i: usize| -> f32 {
            (rect.min.x + i as f32 * step_width).round()
        };

        for (i, &step_value) in values.iter().enumerate() {
            let x_min = x_at(i);
            let x_max = x_at(i + 1);
            let cell = Rect::from_min_max(
                egui::pos2(x_min, rect.min.y),
                egui::pos2(x_max, rect.max.y),
            );
            let is_active = i == current_step && active;
            fader::draw_fader(&painter, cell, step_value, Orientation::Vertical, &style, is_active);
        }
        // Draw separator lines as 1px-wide filled rects at integer x —
        // independent of cell drawing so no separator can be hidden by a
        // bar fill, and they're guaranteed pixel-aligned.
        for i in 1..num_steps {
            let x = x_at(i);
            painter.rect_filled(
                Rect::from_min_max(
                    egui::pos2(x, rect.min.y),
                    egui::pos2(x + 1.0, rect.max.y),
                ),
                0.0,
                line_color,
            );
        }

        painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, line_color), StrokeKind::Inside);

        if active {
            let i = current_step;
            let step_rect = Rect::from_min_max(
                egui::pos2(x_at(i), rect.min.y),
                egui::pos2(x_at(i + 1), rect.max.y),
            );
            painter.rect_stroke(step_rect, 0.0, egui::Stroke::new(2.0_f32, active_fill), StrokeKind::Inside);
        }

        // Handle fader interaction — send value edits to engine via shared state.
        // The gestures are the fader's own (`handle_fader_interaction`).
        // No "pointer inside" test: once a press started here the drag keeps
        // following the pointer, and the clamps below pin it to the first or
        // last step and to 0..1, so pulling a step to zero can overshoot.
        if let Some(pos) = response.interact_pointer_pos().or_else(|| response.hover_pos()) {
                let step_index = (((pos.x - rect.min.x) / step_width).floor().max(0.0) as usize)
                    .min(num_steps - 1);

                let cell = Rect::from_min_max(
                    egui::pos2(x_at(step_index), rect.min.y),
                    egui::pos2(x_at(step_index + 1), rect.max.y),
                );
                let mut value = values.get(step_index).copied().unwrap_or(0.0);
                if fader::handle_fader_interaction(ui, &response, cell, Orientation::Vertical, &mut value) {
                    let mut shared = self.shared.lock();
                    shared.pending_params.push((100 + step_index, ParamValue::Float(value)));
                }
            }
    }
}
