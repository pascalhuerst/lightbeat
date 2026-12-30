use std::any::Any;

use egui::{self, Color32, Pos2, Stroke, StrokeKind, Ui};

use crate::audio::analyzers::AnalyzerKind;
use crate::audio::manager::{AudioInputManager, SharedAudioInputs};
use crate::engine::nodes::io::status::status_port;
use crate::engine::nodes::io::audio_input::AudioInputDisplay;
use crate::engine::types::*;
use crate::theme;
use crate::widgets::setup_ui;
use crate::widgets::fader::FaderStyle;
use crate::widgets::nodes::node::NodeWidget;
use crate::widgets::nodes::types::UiPortDef;
use crate::widgets::nodes::ui::peak_meter::{self, MeterState};

/// Number of envelope samples kept in the rolling buffer. With UI repaint
/// at ~60 fps this works out to ~5 s of history; if the frame rate dips,
/// the visible time stretches a little — that's fine for a glance display.
const ENVELOPE_BUFFER_SIZE: usize = 300;
const ENVELOPE_PLOT_HEIGHT: f32 = 36.0;
/// Reserved gap on the right so the plot's effective width matches the peak
/// meter's bar (which leaves space for the clip indicator on the right).
const PLOT_RIGHT_GAP: f32 = 16.0;

/// How far the beat clock can be moved, as `lead_ms` allows.
const LEAD_LIMIT_MS: f32 = 250.0;

pub struct AudioInputWidget {
    id: NodeId,
    shared: SharedState,
    input_id: u32,
    /// Mirror from engine display.
    outputs: Vec<(String, PortType, f32)>,
    /// (kind, values) per analyzer — drives the inline mini-visualisations.
    analyzer_results: Vec<(AnalyzerKind, Vec<f32>)>,
    /// Per-analyzer-index UI state for inline meters (peak hold, clip latch).
    /// Indices align with `analyzer_results`; non-PeakLevel slots are unused.
    meter_state: Vec<MeterState>,
    /// Per-analyzer rolling envelope history (just values; index in the
    /// vec maps linearly to time across the plot width).
    envelope_history: Vec<Vec<f32>>,
    audio: SharedAudioInputs,
    /// Last input_id we registered as bound — used to update the binding
    /// when the engine display reveals a load-time input_id we didn't pick.
    bound_input: u32,
}

impl AudioInputWidget {
    pub fn new(id: NodeId, shared: SharedState, audio: SharedAudioInputs) -> Self {
        Self {
            id,
            shared,
            input_id: 0,
            outputs: Vec::new(),
            analyzer_results: Vec::new(),
            meter_state: Vec::new(),
            envelope_history: Vec::new(),
            audio,
            bound_input: 0,
        }
    }

    fn push_config(&self) {
        let mut shared = self.shared.lock();
        shared.pending_config = Some(serde_json::json!({ "input_id": self.input_id }));
    }

    /// The `lead_ms` parameter of analyzer `index`: its position in the
    /// node's parameter list and its value now. A change still on its way to
    /// the engine counts, so the control does not jump back while it waits.
    fn lead_param(&self, index: usize) -> Option<(usize, f32)> {
        let name = format!("a{index}.lead_ms");
        let s = self.shared.lock();
        let (param, current) = s.current_params.iter().enumerate().find_map(|(i, p)| match p {
            ParamDef::Float { name: n, value, .. } if *n == name => Some((i, *value)),
            _ => None,
        })?;
        let pending = s.pending_params.iter().rev().find(|(i, _)| *i == param).map(|(_, v)| v.as_f32());
        Some((param, pending.unwrap_or(current)))
    }

    fn set_lead(&self, param: usize, ms: f32) {
        let ms = ms.clamp(-LEAD_LIMIT_MS, LEAD_LIMIT_MS);
        self.shared.lock().pending_params.push((param, ParamValue::Float(ms)));
    }

    fn rebind_to(&mut self, new_id: u32) {
        if new_id == self.bound_input {
            return;
        }
        AudioInputManager::rebind(&self.audio, self.id.0, new_id);
        self.bound_input = new_id;
    }
}

impl Drop for AudioInputWidget {
    fn drop(&mut self) {
        AudioInputManager::release(&self.audio, self.id.0);
    }
}

impl NodeWidget for AudioInputWidget {
    /// Pre-populate `input_id` and the output-port list from save_data + the
    /// live audio-inputs registry, so connections survive the first frame's
    /// `cleanup_stale_connections` after a project load.
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let Some(data) = data else { return };
        if let Some(id) = data.get("input_id").and_then(|v| v.as_u64()) {
            self.input_id = id as u32;
        }
        if self.input_id == 0 {
            return;
        }
        let state = self.audio.lock();
        if let Some(input) = state.iter().find(|c| c.id == self.input_id) {
            // Mirror the engine's port layout (matches
            // AudioInputProcessNode::process): per-analyzer prefixed ports.
            let mut outs = vec![("connected".to_string(), PortType::Logic, 0.0)];
            for (i, kind) in input.analyzer_kinds.iter().enumerate() {
                let prefix = crate::audio::analyzers::port_prefix(&input.analyzer_kinds, i);
                for p in kind.outputs() {
                    outs.push((format!("{prefix}{}", p.name), p.port_type, 0.0));
                }
            }
            self.outputs = outs;
        }
    }

    fn node_id(&self) -> NodeId {
        self.id
    }
    fn type_name(&self) -> &'static str {
        "Audio Input"
    }
    fn description(&self) -> &'static str {
        "Outputs analyzer values from the selected audio input. Add analyzers in Setup, Audio inputs."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        vec![]
    }

    /// Params are keyed "a0.min_bpm", which means nothing to a user: list
    /// them under the analyzer's name, as the audio inputs window shows it.
    fn param_display(&self, name: &str) -> (Option<String>, String) {
        let parsed = name
            .strip_prefix('a')
            .and_then(|rest| rest.split_once('.'))
            .and_then(|(i, local)| Some((i.parse::<usize>().ok()?, local)));
        let Some((index, local)) = parsed else { return (None, name.to_string()) };
        let Some((kind, _)) = self.analyzer_results.get(index) else { return (None, name.to_string()) };
        let same = self.analyzer_results.iter().filter(|(k, _)| k == kind).count();
        let group = if same > 1 {
            let nth = self.analyzer_results[..=index].iter().filter(|(k, _)| k == kind).count();
            format!("{} #{nth}", kind.label())
        } else {
            kind.label().to_string()
        };
        (Some(group), local.replace('_', " "))
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> {
        self.outputs
            .iter()
            .enumerate()
            // The first is the status port, which the list keeps by name only.
            .map(|(i, (name, ty, _))| if i == 0 { UiPortDef::from_def(&status_port()) } else { UiPortDef::from_def(&PortDef::new(name.clone(), *ty)) })
            .collect()
    }

    // Many outputs and little else: write their names beside them.
    fn show_port_labels(&self) -> bool { true }
    fn layout(&self) -> crate::widgets::nodes::node::NodeLayout {
        crate::widgets::nodes::node::NodeLayout::STANDARD.with_gutters(
            0.0,
            crate::widgets::nodes::node::label_gutter(self.outputs.iter().map(|(n, _, _)| n.as_str())),
        )
    }

    fn min_width(&self) -> f32 {
        180.0
    }
    fn min_content_height(&self) -> f32 {
        // Per-analyzer mini-row heights vary by kind: envelope plot is the
        // tallest, the others are single-line.
        let mut h = 24.0_f32;
        for (kind, _) in &self.analyzer_results {
            h += match kind {
                AnalyzerKind::Envelope => ENVELOPE_PLOT_HEIGHT + 4.0,
                AnalyzerKind::Spectrum | AnalyzerKind::Drums | AnalyzerKind::Buildup
                | AnalyzerKind::Brightness | AnalyzerKind::Loudness => SPECTRUM_HEIGHT + 4.0,
                AnalyzerKind::BeatClock => 40.0,
                _ => 18.0,
            };
        }
        h
    }
    fn resizable(&self) -> bool {
        true
    }
    fn shared_state(&self) -> &SharedState {
        &self.shared
    }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        let snapshot = {
            let shared = self.shared.lock();
            shared
                .display
                .as_ref()
                .and_then(|d| d.downcast_ref::<AudioInputDisplay>())
                .map(|d| {
                    (
                        d.input_id,
                        d.input_name.clone(),
                        d.outputs.clone(),
                        d.analyzer_results.clone(),
                    )
                })
        };
        if let Some((id, _name, outs, results)) = snapshot {
            self.input_id = id;
            self.outputs = outs;
            self.analyzer_results = results;
            self.rebind_to(id);
        }

        if self.input_id == 0 {
            ui.colored_label(theme::TEXT_DIM, "No input selected");
            return;
        }
        if self.analyzer_results.is_empty() {
            ui.colored_label(theme::TEXT_DIM, "No analyzers");
            return;
        }

        // Resize per-analyzer meter state and envelope history.
        if self.meter_state.len() != self.analyzer_results.len() {
            self.meter_state
                .resize(self.analyzer_results.len(), MeterState::default());
        }
        if self.envelope_history.len() != self.analyzer_results.len() {
            self.envelope_history
                .resize(self.analyzer_results.len(), Vec::new());
        }
        let now = ui.ctx().input(|i| i.time);

        let _style = FaderStyle::default();
        for (i, (kind, vals)) in self.analyzer_results.iter().enumerate() {
            match kind {
                AnalyzerKind::BeatClock => {
                    let step = vals.get(4).copied().unwrap_or(0.0) as usize;
                    let bpm = vals.get(5).copied().unwrap_or(0.0);
                    let confidence = vals.get(6).copied().unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::TEXT_DIM, format!("a{}", i));
                        if bpm > 0.0 {
                            ui.colored_label(
                                theme::TEXT,
                                format!("{:.1} BPM  {}.{}  {:.0}%", bpm, step / 4 + 1, step % 4 + 1, confidence * 100.0),
                            );
                        } else {
                            ui.colored_label(theme::TEXT_DIM, "listening...");
                        }
                    });
                    // Nudge: the lights lag behind the sound by the audio buffer,
                    // the analysis and the fixtures; move the clock ahead to match.
                    if let Some((param, lead)) = self.lead_param(i) {
                        ui.horizontal(|ui| {
                            ui.colored_label(theme::TEXT_DIM, "nudge");
                            let step = if ui.input(|inp| inp.modifiers.shift) { 10.0 } else { 1.0 };
                            let hint = "Run the beat clock ahead (+) or behind (-) to make up for latency. Click: 1 ms, Shift-click: 10 ms.";
                            if ui.small_button(egui_phosphor::regular::MINUS).on_hover_text(hint).clicked() {
                                self.set_lead(param, lead - step);
                            }
                            let mut ms = lead;
                            let drag = setup_ui::unit_drag(&mut ms, setup_ui::Unit::Milliseconds).speed(0.5).range(-LEAD_LIMIT_MS..=LEAD_LIMIT_MS).fixed_decimals(0);
                            if ui.add(drag).on_hover_text(hint).changed() {
                                self.set_lead(param, ms);
                            }
                            if ui.small_button(egui_phosphor::regular::PLUS).on_hover_text(hint).clicked() {
                                self.set_lead(param, lead + step);
                            }
                            if lead != 0.0 && ui.small_button(egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE).on_hover_text("Reset to 0 ms").clicked() {
                                self.set_lead(param, 0.0);
                            }
                        });
                    }
                }
                AnalyzerKind::PeakLevel => {
                    let peak = vals.first().copied().unwrap_or(0.0);
                    let rms = vals.get(1).copied().unwrap_or(0.0);
                    self.meter_state[i].tick(peak, now);
                    let state = self.meter_state[i];
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::TEXT_DIM, format!("a{}", i));
                        let avail = ui.available_size();
                        let bar_size = egui::Vec2::new(avail.x.max(60.0 * zoom), 12.0 * zoom);
                        let (resp, painter) = ui.allocate_painter(bar_size, egui::Sense::hover());
                        peak_meter::draw_horizontal(
                            &painter,
                            resp.rect,
                            peak,
                            rms,
                            state.peak_hold,
                            state.clipping(now),
                            zoom,
                        );
                    });
                }
                AnalyzerKind::Presence => {
                    let on = vals.first().copied().unwrap_or(0.0) >= 0.5;
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::TEXT_DIM, format!("a{}", i));
                        ui.colored_label(if on { theme::SEM_SUCCESS } else { theme::TEXT_DIM }, if on { "signal" } else { "silence" });
                    });
                }
                AnalyzerKind::Key => {
                    let key = vals.first().copied().unwrap_or(0.0) as usize % 12;
                    let major = vals.get(1).copied().unwrap_or(0.0) >= 0.5;
                    let confidence = vals.get(2).copied().unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::TEXT_DIM, format!("a{}", i));
                        if confidence > 0.0 {
                            const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                            ui.colored_label(
                                theme::TEXT,
                                format!("{} {}  {:.0}%", NAMES[key], if major { "major" } else { "minor" }, confidence * 100.0),
                            );
                        } else {
                            ui.colored_label(theme::TEXT_DIM, "listening...");
                        }
                    });
                }
                AnalyzerKind::Spectrum | AnalyzerKind::Drums | AnalyzerKind::Brightness
                | AnalyzerKind::Buildup | AnalyzerKind::Loudness => {
                    // Drums and build-up show their level outputs; their
                    // triggers are 0 here.
                    let shown: &[f32] = match kind {
                        AnalyzerKind::Drums => vals.get(3..).unwrap_or(&[]),
                        _ => vals,
                    };
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::TEXT_DIM, format!("a{}", i));
                        let width = (ui.available_width() - PLOT_RIGHT_GAP * zoom).max(60.0 * zoom);
                        let (resp, painter) =
                            ui.allocate_painter(egui::Vec2::new(width, SPECTRUM_HEIGHT * zoom), egui::Sense::hover());
                        draw_spectrum_bars(&painter, resp.rect, shown);
                    });
                }
                AnalyzerKind::Envelope => {
                    let env = vals.first().copied().unwrap_or(0.0);

                    // Push current value, drop oldest if over capacity.
                    let history = &mut self.envelope_history[i];
                    history.push(env);
                    if history.len() > ENVELOPE_BUFFER_SIZE {
                        let drop = history.len() - ENVELOPE_BUFFER_SIZE;
                        history.drain(..drop);
                    }

                    ui.horizontal(|ui| {
                        ui.colored_label(theme::TEXT_DIM, format!("a{}", i));
                        let avail = ui.available_size();
                        // Match peak-meter width: leave a gap on the right
                        // (where the peak meter places its clip indicator).
                        let plot_w = (avail.x - PLOT_RIGHT_GAP * zoom).max(60.0 * zoom);
                        let plot_size = egui::Vec2::new(plot_w, ENVELOPE_PLOT_HEIGHT * zoom);
                        let (resp, painter) = ui.allocate_painter(plot_size, egui::Sense::hover());
                        draw_envelope_plot(&painter, resp.rect, history);
                    });
                }
            }
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        // Tuple: (id, name, available_to_us). Available = unbound or bound to self.
        let inputs: Vec<(u32, String, bool)> = {
            let state = self.audio.lock();
            state
                .iter()
                .map(|c| {
                    let avail = match c.bound_to {
                        None => true,
                        Some(other) => other == self.id.0,
                    };
                    (c.id, c.name.clone(), avail)
                })
                .collect()
        };

        ui.horizontal(|ui| {
            ui.label("Audio input");
            let current = inputs
                .iter()
                .find(|(id, _, _)| *id == self.input_id)
                .map(|(_, n, _)| n.clone())
                .unwrap_or_else(|| "(none)".to_string());
            egui::ComboBox::from_id_salt(("ai_pick", self.id))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.input_id == 0, "(none)").clicked() {
                        self.input_id = 0;
                        self.rebind_to(0);
                        self.push_config();
                    }
                    for (id, name, avail) in &inputs {
                        // Hide inputs already bound to a different node.
                        if !avail {
                            continue;
                        }
                        if ui.selectable_label(self.input_id == *id, name).clicked() {
                            self.input_id = *id;
                            self.rebind_to(*id);
                            self.push_config();
                        }
                    }
                });
        });

        if !self.outputs.is_empty() {
            ui.separator();
            setup_ui::section(ui, "Live Outputs");
            for (name, _ty, value) in &self.outputs {
                ui.horizontal(|ui| {
                    ui.label(name);
                    ui.colored_label(theme::TEXT_MUTED, format!("{:.2}", value));
                });
            }
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

const SPECTRUM_HEIGHT: f32 = 26.0;

/// One bar per band, lowest on the left.
fn draw_spectrum_bars(painter: &egui::Painter, rect: egui::Rect, levels: &[f32]) {
    painter.rect_filled(rect, 2.0, theme::BG_DEEP);
    let n = levels.len().max(1) as f32;
    let slot = rect.width() / n;
    for (i, &level) in levels.iter().enumerate() {
        let h = (rect.height() - 2.0) * level.clamp(0.0, 1.0);
        let x = rect.min.x + i as f32 * slot;
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x + 1.5, rect.max.y - 1.0 - h),
                egui::pos2(x + slot - 1.5, rect.max.y - 1.0),
            ),
            1.0,
            theme::SEM_PRIMARY,
        );
    }
}

const ENV_BG: Color32 = theme::PLOT_BG;
const ENV_BORDER: Color32 = theme::PLOT_BORDER;
const ENV_LINE: Color32 = theme::CURVE;

/// Plot the rolling envelope buffer across `rect`. Samples are drawn evenly
/// spaced with index 0 at the left and the latest sample at the right edge
/// (or earlier when the buffer hasn't filled yet).
fn draw_envelope_plot(painter: &egui::Painter, rect: egui::Rect, history: &[f32]) {
    painter.rect_filled(rect, 2.0, ENV_BG);
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, ENV_BORDER), StrokeKind::Inside);

    if history.len() < 2 {
        return;
    }

    let w = rect.width();
    let h = rect.height();
    let bottom = rect.max.y;
    let cap = ENVELOPE_BUFFER_SIZE.max(2) as f32 - 1.0;

    let mut prev: Option<Pos2> = None;
    for (i, &v) in history.iter().enumerate() {
        let x = rect.min.x + (i as f32 / cap) * w;
        let y = bottom - v.clamp(0.0, 1.0) * h;
        let pos = Pos2::new(x, y);
        if let Some(p) = prev {
            painter.line_segment([p, pos], Stroke::new(1.5_f32, ENV_LINE));
        }
        prev = Some(pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(kinds: &[AnalyzerKind]) -> AudioInputWidget {
        let audio: SharedAudioInputs = Default::default();
        let mut w = AudioInputWidget::new(NodeId(1), new_shared_state(0, 8), audio);
        w.analyzer_results = kinds.iter().map(|k| (*k, Vec::new())).collect();
        w
    }

    #[test]
    fn params_are_listed_under_the_analyzers_name() {
        let w = widget(&[AnalyzerKind::BeatClock, AnalyzerKind::PeakLevel]);
        assert_eq!(
            w.param_display("a0.min_bpm"),
            (Some(AnalyzerKind::BeatClock.label().to_string()), "min bpm".to_string())
        );
        assert_eq!(w.param_display("a1.release_ms").0.as_deref(), Some("Peak Level"));
        assert_eq!(w.param_display("whatever"), (None, "whatever".to_string()));
    }

    #[test]
    fn two_analyzers_of_one_kind_are_numbered() {
        let w = widget(&[AnalyzerKind::PeakLevel, AnalyzerKind::Envelope, AnalyzerKind::PeakLevel]);
        assert_eq!(w.param_display("a0.release_ms").0.as_deref(), Some("Peak Level #1"));
        assert_eq!(w.param_display("a2.release_ms").0.as_deref(), Some("Peak Level #2"));
        assert_eq!(w.param_display("a1.attack_ms").0.as_deref(), Some("Envelope"));
    }
}

#[cfg(test)]
mod nudge_tests {
    use super::*;
    use std::sync::Arc;
    use parking_lot::Mutex;

    fn nudge_widget() -> AudioInputWidget {
        let shared = new_shared_state(0, 1);
        shared.lock().current_params = vec![
            ParamDef::Float { name: "a0.min_bpm".into(), value: 80.0, min: 40.0, max: 240.0, step: 1.0, unit: "BPM" },
            ParamDef::Float { name: "a0.lead_ms".into(), value: 12.0, min: -250.0, max: 250.0, step: 1.0, unit: "ms" },
        ];
        AudioInputWidget::new(NodeId(1), shared, Arc::new(Mutex::new(Vec::new())))
    }

    #[test]
    fn the_nudge_finds_the_lead_parameter_of_its_analyzer_and_shows_a_change_before_the_engine_has_it() {
        let w = nudge_widget();
        assert_eq!(w.lead_param(0), Some((1, 12.0)));
        assert_eq!(w.lead_param(1), None);
        w.set_lead(1, 15.0);
        assert_eq!(w.lead_param(0), Some((1, 15.0)), "the pending value, not the old one");
        let pending = w.shared.lock().pending_params.clone();
        assert_eq!(pending.len(), 1);
    }

    #[test]
    fn the_nudge_stays_within_what_the_clock_accepts() {
        let w = nudge_widget();
        w.set_lead(1, 900.0);
        assert_eq!(w.lead_param(0), Some((1, 250.0)));
        w.set_lead(1, -900.0);
        assert_eq!(w.lead_param(0), Some((1, -250.0)));
    }
}
