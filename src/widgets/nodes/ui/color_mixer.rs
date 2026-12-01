use egui::{self, Ui};

use crate::engine::nodes::ui::color_mixer::{ColorMixerDisplay, MixerConfig, MixerMode, MIXER_MODE_NAMES};
use crate::engine::types::*;
use crate::widgets::nodes::node::{Detail, NodeLayout, NodeWidget, node_identity, with_display};
use crate::widgets::nodes::types::UiPortDef;

pub struct ColorMixerWidget {
    id: NodeId,
    shared: SharedState,
    name: String,
    mode: MixerMode,
    values: [f32; 3],
}

impl ColorMixerWidget {
    pub fn new(id: NodeId, shared: SharedState) -> Self {
        Self { id, shared, name: String::new(), mode: MixerMode::Rgb, values: [1.0; 3] }
    }

    fn sync_from_display(&mut self) {
        with_display::<ColorMixerDisplay, _>(&self.shared, |d| {
            self.name = d.name.clone();
            self.mode = d.mode;
            self.values = d.values;
        });
    }

    fn push_config(&self) {
        let mut s = self.shared.lock();
        s.pending_config = Some(MixerConfig::new(&self.name, self.mode, self.values).to_value());
    }

    fn set_mode(&mut self, mode: MixerMode) {
        if mode == self.mode { return; }
        let c = self.mode.to_rgb(self.values);
        self.values = mode.sliders_for(c);
        self.mode = mode;
        self.push_config();
    }
}

impl NodeWidget for ColorMixerWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    node_identity!("Color Mixer");
    fn title(&self) -> &str { &self.name }
    fn description(&self) -> &'static str {
        "Three sliders that mix a color in RGB, HSV or CMY. Switching mode keeps the color."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::ui::color_mixer::ports().0) }
    fn ui_outputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::ui::color_mixer::ports().1) }

    fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
        self.push_config();
    }

    fn layout(&self) -> NodeLayout { NodeLayout::compact().with_side_inset(8.0) }
    fn min_width(&self) -> f32 { 150.0 }
    fn min_content_height(&self) -> f32 { 84.0 }
    fn resizable(&self) -> bool { true }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        self.sync_from_display();
        let detail = Detail::of(zoom);
        let names = self.mode.channel_names();
        let mut changed = false;
        ui.spacing_mut().slider_width = (ui.available_width() - 60.0 * zoom).max(40.0 * zoom);
        // Under the point where a slider can be grabbed only the swatch is left.
        for (name, v) in names.iter().zip(self.values.iter_mut()).filter(|_| detail >= Detail::Reduced) {
            let slider = egui::Slider::new(v, 0.0..=1.0).show_value(false);
            let slider = if detail == Detail::Full { slider.text(*name) } else { slider };
            changed |= ui.add(slider).changed();
        }
        let c = self.mode.to_rgb(self.values);
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ui.available_height().max(1.0)),
            egui::Sense::hover(),
        );
        let (r, g, b) = c.to_u8();
        ui.painter().rect_filled(rect, 3.0 * zoom, egui::Color32::from_rgb(r, g, b));
        if changed {
            self.push_config();
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Name");
            if crate::widgets::nodes::node::name_edit(ui, self.id, &mut self.name).changed() {
                self.push_config();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Mode");
            let mut mode = self.mode;
            egui::ComboBox::from_id_salt(("mixer_mode", self.id))
                .selected_text(MIXER_MODE_NAMES[mode.to_index()])
                .show_ui(ui, |ui| {
                    for (i, n) in MIXER_MODE_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut mode, MixerMode::from_index(i), *n);
                    }
                });
            self.set_mode(mode);
        });
    }
}
