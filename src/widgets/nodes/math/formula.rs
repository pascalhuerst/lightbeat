use egui::text::{CCursor, CCursorRange};
use egui::{self, Ui};

use crate::audio::manager::SharedAudioInputs;
use crate::audio::references;
use crate::engine::nodes::math::formula::FormulaDisplay;
use crate::engine::types::*;
use crate::theme;
use crate::widgets::nodes::node::{NodeWidget, node_identity, with_display};
use crate::widgets::nodes::types::UiPortDef;

/// Where the operators and functions the formula understands are listed.
const SYNTAX_URL: &str = "https://docs.rs/meval/latest/meval/#supported-expressions";

/// The suggestions for the reference being typed.
#[derive(Clone)]
struct Completions {
    /// The chars after the `@` that a pick replaces.
    range: std::ops::Range<usize>,
    items: Vec<String>,
    selected: usize,
}

/// Most suggestions shown at once; typing narrows the rest down.
const MAX_SUGGESTIONS: usize = 12;

pub struct FormulaWidget {
    id: NodeId,
    shared: SharedState,
    formula: String,
    /// The engine's copy has been read once (it holds what a loaded project
    /// saved); after that this widget is the source of truth while typing.
    synced: bool,
    error: Option<String>,
    audio: SharedAudioInputs,
    completions: Option<Completions>,
    /// Where the list was drawn last frame: a press on it takes the focus
    /// from the field, and the list must survive until the click is over.
    completions_rect: Option<egui::Rect>,
}

impl FormulaWidget {
    pub fn new(id: NodeId, shared: SharedState, audio: SharedAudioInputs) -> Self {
        Self {
            id,
            shared,
            formula: "x".to_string(),
            synced: false,
            error: None,
            audio,
            completions: None,
            completions_rect: None,
        }
    }

    /// Put suggestion `pick` in place of what was typed after the `@`, leave
    /// the cursor behind it and keep typing where it was.
    fn accept(&mut self, ctx: &egui::Context, field: egui::Id, pick: usize) {
        let Some(c) = self.completions.take() else { return };
        let Some(item) = c.items.get(pick) else { return };
        let chars: Vec<char> = self.formula.chars().collect();
        let mut text: String = chars[..c.range.start].iter().collect();
        text.push_str(item);
        text.extend(&chars[c.range.end.min(chars.len())..]);
        self.formula = text;
        self.push();
        let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
        let cursor = CCursor::new(c.range.start + item.chars().count());
        state.cursor.set_char_range(Some(CCursorRange::one(cursor)));
        state.store(ctx, field);
        ctx.memory_mut(|m| m.request_focus(field));
    }

    /// Enter and Tab take the picked suggestion, the arrows move in the list.
    /// Taken before the field sees them, or Enter would leave it.
    fn suggestion_keys(&mut self, ui: &Ui, field: egui::Id) {
        let Some(list) = &mut self.completions else { return };
        if list.items.is_empty() || !ui.memory(|m| m.has_focus(field)) {
            return;
        }
        use egui::{Key, Modifiers};
        let (down, up, accept) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter) | i.consume_key(Modifiers::NONE, Key::Tab),
            )
        });
        let shown = list.items.len().min(MAX_SUGGESTIONS);
        if down {
            list.selected = (list.selected + 1) % shown;
        }
        if up {
            list.selected = (list.selected + shown - 1) % shown;
        }
        if accept {
            let pick = list.selected;
            self.accept(ui.ctx(), field, pick);
        }
    }

    /// Find what is being typed behind the cursor and ask the setup for
    /// what could follow.
    fn update_suggestions(&mut self, output: &egui::text_edit::TextEditOutput) {
        let at_cursor = output
            .cursor_range
            .filter(|c| c.primary == c.secondary)
            .and_then(|c| references::token_before(&self.formula, c.primary.ccursor.index));
        let Some(range) = at_cursor else {
            let pointer_on_list = self.completions_rect.zip(output.response.ctx.pointer_latest_pos())
                .is_some_and(|(r, p)| r.contains(p));
            if !pointer_on_list {
                self.completions = None;
            }
            return;
        };
        let typed: String = self.formula.chars().skip(range.start).take(range.len()).collect();
        let items = references::complete(&self.audio.lock(), &typed);
        let selected = match &self.completions {
            Some(old) if old.items == items => old.selected,
            _ => 0,
        };
        self.completions = Some(Completions { range, items, selected });
    }

    fn show_suggestions(&mut self, ui: &Ui, field: &egui::Response) {
        let Some(list) = self.completions.clone().filter(|c| !c.items.is_empty()) else {
            self.completions_rect = None;
            return;
        };
        let mut clicked = None;
        let area = egui::Area::new(egui::Id::new(("formula-suggestions", self.id)))
            .order(egui::Order::Foreground)
            .fixed_pos(field.rect.left_bottom())
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    for (i, item) in list.items.iter().take(MAX_SUGGESTIONS).enumerate() {
                        let label = egui::RichText::new(item).monospace();
                        if ui.selectable_label(i == list.selected, label).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            });
        self.completions_rect = Some(area.response.rect);
        if let Some(pick) = clicked {
            self.accept(ui.ctx(), field.id, pick);
        }
    }

    fn sync_from_display(&mut self) {
        with_display::<FormulaDisplay, _>(&self.shared, |d| {
            if !self.synced {
                self.formula = d.formula.clone();
                self.synced = true;
            }
            self.error = d.error.clone();
        });
    }

    fn push(&self) {
        self.shared.lock().pending_config = Some(serde_json::json!({ "formula": self.formula }));
    }
}

impl NodeWidget for FormulaWidget {
    node_identity!("Formula");
    fn description(&self) -> &'static str {
        "Writes a function of its input to its output. The input is x (or i); \
         write the result as 2*x+7 or y = sin(x*2*PI). Operators and functions: \
         https://docs.rs/meval/latest/meval/#supported-expressions"
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::math::formula::ports().0) }
    fn ui_outputs(&self) -> Vec<UiPortDef> { UiPortDef::from_defs(&crate::engine::nodes::math::formula::ports().1) }

    fn min_width(&self) -> f32 { 130.0 }
    fn min_content_height(&self) -> f32 { 20.0 }

    fn show_content(&mut self, ui: &mut Ui, _zoom: f32) {
        self.sync_from_display();
        let color = if self.error.is_some() { theme::SEM_WARNING } else { theme::TEXT };
        ui.add(egui::Label::new(egui::RichText::new(&self.formula).color(color).monospace()).truncate());
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        self.sync_from_display();
        ui.label("Formula");
        // A fixed id: the field keeps its focus when the widgets above it
        // (the error line, the list) come and go.
        let field = egui::Id::new(("formula", self.id));
        self.suggestion_keys(ui, field);
        let output = egui::TextEdit::singleline(&mut self.formula)
            .id(field)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY)
            .hint_text("y = 2*x + 7")
            .show(ui);
        if output.response.changed() {
            self.push();
        }
        self.update_suggestions(&output);
        self.show_suggestions(ui, &output.response);
        match &self.error {
            Some(e) => {
                ui.colored_label(theme::SEM_WARNING, e);
            }
            None => {
                ui.colored_label(theme::TEXT_DIM, "x or i is the input; y = or o = in front is optional.");
            }
        }
        ui.colored_label(
            theme::TEXT_DIM,
            "@input.analyzer.setting reads a setting of an audio input's analyzer, e.g. \
             @master_in.beat_clock.min_bpm; type @ for the list.",
        );
        ui.add_space(4.0);
        ui.colored_label(theme::TEXT_DIM, "Constants: PI, TAU, E");
        ui.colored_label(
            theme::TEXT_DIM,
            "Operators: + - * / % ^   Functions: sin cos tan asin acos atan atan2 sinh cosh tanh \
             sqrt cbrt exp ln log2 log10 pow abs signum floor ceil round trunc fract clamp min max",
        );
        ui.hyperlink_to("Syntax reference (meval)", SYNTAX_URL);
    }
}
