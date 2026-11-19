use egui::{self, Color32, Sense, Ui, Vec2};

use crate::engine::nodes::display::led_display::LedDisplayData;
use crate::engine::types::*;
use crate::theme;
use crate::widgets::nodes::node::{Detail, NodeLayout, NodeWidget, PORT_RADIUS, node_identity};
use crate::widgets::nodes::types::UiPortDef;

const NAME_GAP: f32 = 2.0;

pub struct LedDisplayWidget {
    id: NodeId,
    shared: SharedState,
    name: String,
}

impl LedDisplayWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self { id, shared, name: String::new() }
    }

    fn push_config(&self) {
        let mut shared = self.shared.lock();
        shared.pending_config = Some(serde_json::json!({ "name": self.name }));
    }
}

impl NodeWidget for LedDisplayWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        if let Some(n) = data.get("name").and_then(|v| v.as_str()) {
            self.name = n.to_string();
        }
    }

    node_identity!("LED Display");
    fn description(&self) -> &'static str { "Shows a value (0..1) as a glowing LED. Name appears above the LED and on parent subgraph nodes." }

    fn ui_inputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::display::led_display::ports().0) }
    fn ui_outputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::display::led_display::ports().1) }

    fn layout(&self) -> NodeLayout { NodeLayout::compact().with_side_inset(PORT_RADIUS + 2.0) }
    fn min_width(&self) -> f32 { 80.0 }
    fn min_content_height(&self) -> f32 { 25.0 }
    fn resizable(&self) -> bool { true }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        let detail = Detail::of(zoom);
        let (name, value) = {
            let shared = self.shared.lock();
            let display = shared.display.as_ref()
                .and_then(|d| d.downcast_ref::<LedDisplayData>());
            if let Some(d) = display {
                (d.name.clone(), d.value)
            } else {
                (self.name.clone(), 0.0)
            }
        };
        self.name = name.clone();

        let avail = ui.available_size();
        let (resp, painter) = ui.allocate_painter(avail, Sense::hover());
        let mut rect = resp.rect;

        // The name is a caption: only when there is room to read it.
        if !name.is_empty() && detail == Detail::Full {
            let label_h = (rect.height() * 0.25).clamp(10.0 * zoom, 18.0 * zoom);
            let label_rect = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), label_h));
            let label_size = fit_label_size(ui, &name, label_rect.size(), zoom);
            painter.text(
                label_rect.center(),
                egui::Align2::CENTER_CENTER,
                &name,
                egui::FontId::proportional(label_size),
                theme::TEXT_MUTED,
            );
            rect = egui::Rect::from_min_max(
                egui::pos2(rect.min.x, label_rect.max.y + NAME_GAP * zoom),
                rect.max,
            );
        }

        let brightness = value.clamp(0.0, 1.0);
        let center = rect.center();
        let radius = (rect.width().min(rect.height()) * 0.45).max(2.0 * zoom);

        if brightness > 0.01 {
            let glow_radius = radius * (1.0 + brightness * 0.5);
            let glow_color = Color32::from_rgba_premultiplied(
                (200.0 * brightness) as u8,
                (40.0 * brightness) as u8,
                (30.0 * brightness) as u8,
                (80.0 * brightness) as u8,
            );
            painter.circle_filled(center, glow_radius, glow_color);
        }

        let led_color = Color32::from_rgb(
            (40.0 + 215.0 * brightness) as u8,
            (10.0 + 20.0 * brightness) as u8,
            (10.0 + 10.0 * brightness) as u8,
        );
        painter.circle_filled(center, radius, led_color);
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Name");
            if ui.text_edit_singleline(&mut self.name).changed() {
                self.push_config();
            }
        });
    }
}

fn fit_label_size(ui: &Ui, text: &str, area: Vec2, zoom: f32) -> f32 {
    let pad_x = 6.0 * zoom;
    let pad_y = 4.0 * zoom;
    let target_w = (area.x - pad_x).max(4.0);
    let target_h = (area.y - pad_y).max(4.0);
    let mut lo = 1.0_f32;
    let mut hi = target_h.max(2.0);
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        let galley = ui.fonts(|f| {
            f.layout_no_wrap(text.to_string(), egui::FontId::proportional(mid), theme::TEXT_BRIGHT)
        });
        let size = galley.size();
        if size.x <= target_w && size.y <= target_h {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}
