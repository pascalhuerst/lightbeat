use egui::{self, Ui};

use crate::engine::nodes::math::toggle_bank::{
    ports_for, MAX_CHANNELS, MIN_CHANNELS, OUTPUT_TYPES, ToggleBankDisplay,
};
use crate::engine::types::*;
use crate::theme;
use crate::widgets::nodes::node::{Detail, NodeWidget, node_identity, param_usize, with_display};
use crate::widgets::nodes::types::UiPortDef;

pub struct ToggleBankWidget {
    id: NodeId,
    shared: SharedState,
    n: usize,
    states: Vec<bool>,
    output_type: PortType,
}

impl ToggleBankWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self { id, shared, n: 4, states: vec![false; 4], output_type: PortType::Logic }
    }
}

impl NodeWidget for ToggleBankWidget {
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, params: &[(usize, crate::engine::types::ParamValue)]) {
        if let Some((output_type, _)) = param_usize(params, 1).and_then(|i| OUTPUT_TYPES.get(i)) {
            self.output_type = *output_type;
        }
        let Some(data) = data else { return };
        if let Some(n) = data.get("n").and_then(|v| v.as_u64()) {
            self.n = (n as usize).clamp(MIN_CHANNELS, MAX_CHANNELS);
            self.states.resize(self.n, false);
        }
    }

    node_identity!("Toggle Bank");
    fn description(&self) -> &'static str {
        "Bank of independent toggle flip-flops. Each input is a rising-edge \
         trigger (logic, or a number rising past one half); each trigger flips \
         its matching output between 0 and 1, sent as logic or as a number. \
         A small LED per channel shows the current state."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        UiPortDef::from_defs(&ports_for(self.n, self.output_type).0)
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        UiPortDef::from_defs(&ports_for(self.n, self.output_type).1)
    }

    fn min_width(&self) -> f32 { 120.0 }
    fn min_content_height(&self) -> f32 { self.n.max(1) as f32 * 16.0 + 4.0 }
    fn resizable(&self) -> bool { true }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        // Pull the latest state from the engine.
        with_display::<ToggleBankDisplay, _>(&self.shared, |d| {
            self.n = d.n;
            self.states = d.states.clone();
            self.output_type = d.output_type;
        });

        let avail = ui.available_size();
        if avail.x <= 0.0 || avail.y <= 0.0 { return; }
        let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
        let painter = ui.painter_at(rect);

        let n = self.n.max(1);
        let row_h = rect.height() / n as f32;
        let dot_r = (row_h * 0.35).min(5.0 * zoom).max(2.0 * zoom);

        for i in 0..n {
            let y = rect.min.y + row_h * (i as f32 + 0.5);
            let on = self.states.get(i).copied().unwrap_or(false);
            let fill = if on { theme::SEM_PRIMARY } else { theme::OFF_GREY };
            let stroke_col = if on { theme::TEXT } else { theme::TEXT_DIM };

            let center = egui::pos2(rect.center().x - row_h * 0.9, y);
            painter.circle_filled(center, dot_r, fill);
            painter.circle_stroke(center, dot_r, egui::Stroke::new(1.0_f32, stroke_col));

            let label = format!("{}", i + 1);
            if Detail::of(zoom) == Detail::Full {
                painter.text(
                    egui::pos2(rect.center().x - row_h * 0.9 + dot_r + 4.0 * zoom, y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(10.0 * zoom),
                    if on { theme::TEXT } else { theme::TEXT_DIM },
                );
            }
        }
    }
}
