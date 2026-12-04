//! The "Mappings" section at the end of a node's inspector: what drives this
//! node's settings and controls, with the options of each, and the button that
//! starts "Learn mapping".

use egui::{RichText, Ui};
use egui_phosphor::regular as icon;

use crate::engine::mappings::labels::{Label, SetupNames, source_is_binary, source_label, target_label_in, targets_of};
use crate::engine::mappings::model::TargetInfo;
use crate::engine::mappings::{BinaryMode, Mapping, Takeover, Target};
use crate::engine::types::{ParamDef, SharedState};
use crate::theme;
use crate::widgets::mapping_ui;
use crate::widgets::setup_ui;

const TAKEOVERS: [(Takeover, &str, &str); 2] = [
    (Takeover::Immediate, "Jump", "The setting follows the source at once."),
    (Takeover::Pickup, "Pick up", "The setting stays until the source has reached its value."),
];

const MODES: [(BinaryMode, &str, &str); 3] = [
    (BinaryMode::Hold, "Hold", "At the top of the range while the key is down, at the bottom when it is up."),
    (BinaryMode::Toggle, "Toggle", "Each press flips between the ends of the range."),
    (BinaryMode::Step, "Step", "Each press goes to the next option."),
];

/// The range of a number setting, to show a mapping's part of it in the
/// setting's own units instead of as 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Units {
    pub min: f32,
    pub max: f32,
    pub unit: &'static str,
    pub whole: bool,
    pub decimals: usize,
}

impl Units {
    /// `None` for what is not a number over a range (a switch, a choice, a
    /// control): those show 0 to 1.
    pub fn of(def: &ParamDef) -> Option<Self> {
        match def {
            ParamDef::Float { min, max, step, unit, .. } => {
                Some(Self { min: *min, max: *max, unit, whole: false, decimals: decimals_for(*step) })
            }
            ParamDef::Int { min, max, .. } => Some(Self { min: *min as f32, max: *max as f32, unit: "", whole: true, decimals: 0 }),
            _ => None,
        }
    }

    /// A position from 0 to 1 over the range, as a value.
    pub fn value(&self, x: f32) -> f32 {
        self.min + x * (self.max - self.min)
    }

    /// A value, as a position over the range.
    pub fn position(&self, v: f32) -> f32 {
        if self.max > self.min { (v - self.min) / (self.max - self.min) } else { 0.0 }
    }
}

/// How many decimals a step of this size needs on screen.
fn decimals_for(step: f32) -> usize {
    if step <= 0.0 || step >= 1.0 { 0 } else { ((-step.log10()).ceil() as usize).min(4) }
}

fn text(label: &Label) -> RichText {
    RichText::new(&label.text).color(if label.missing { theme::SEM_WARNING } else { theme::TEXT })
}

/// The two ends of the range as drags: in the units of the setting when it
/// has some, from 0 to 1 otherwise. Returns whether either changed.
fn range_row(ui: &mut Ui, m: &mut Mapping, units: Option<Units>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let ends = [("from", m.min), ("to", m.max)];
        let mut edited = [m.min, m.max];
        for (n, (caption, fraction)) in ends.into_iter().enumerate() {
            ui.label(caption);
            let drag = match units {
                Some(u) => {
                    let mut v = u.value(fraction);
                    let speed = ((u.max - u.min) / 200.0).max(if u.whole { 1.0 } else { 0.0 });
                    let r = ui.add(
                        egui::DragValue::new(&mut v).range(u.min..=u.max).speed(speed).fixed_decimals(u.decimals).suffix(u.unit),
                    );
                    if r.changed() {
                        edited[n] = u.position(if u.whole { v.round() } else { v });
                    }
                    r
                }
                None => ui.add(egui::DragValue::new(&mut edited[n]).range(0.0..=1.0).speed(0.01).fixed_decimals(2)),
            };
            changed |= drag.changed();
        }
        if ui
            .small_button(icon::ARROWS_LEFT_RIGHT)
            .on_hover_text("Invert: swap from and to, so that the setting goes the other way")
            .clicked()
        {
            edited.swap(0, 1);
            changed = true;
        }
        m.min = edited[0];
        m.max = edited[1];
    });
    changed
}

/// What the section asks of the node's mappings, applied after the loop so
/// the list is not changed while it is walked.
enum Edit {
    Remove(u32),
    Relearn(u32, Target),
    Change(Mapping),
}

/// The section for one node, with the node's name (for the banner a learn
/// shows).
pub fn show(ui: &mut Ui, node: &SharedState, title: &str) {
    let names = mapping_ui::names(ui.ctx());
    let learning = mapping_ui::learning(ui.ctx()).filter(|l| std::sync::Arc::ptr_eq(&l.node, node));
    let (offered, list, live, params) = {
        let s = node.lock();
        (targets_of(&s), s.mappings.clone(), s.mapping_live.clone(), s.current_params.clone())
    };
    ui.separator();
    // Open from the start only when the node has mappings; the state is kept
    // per node so that selecting another one does not carry it over.
    egui::CollapsingHeader::new(RichText::new(format!("Mappings ({})", list.len())).strong())
        .id_salt(("mappings_section", std::sync::Arc::as_ptr(node) as usize))
        .default_open(!list.is_empty())
        .show(ui, |ui| {
            let mut edit = None;
            if list.is_empty() {
                setup_ui::empty_state(ui, "Nothing drives this node. Learn a key, a controller or a DMX channel.");
            }
            for m in &list {
                if let Some(e) = mapping_block(ui, m, &names, &offered, &params, live.iter().find(|l| l.id == m.id).copied()) {
                    edit = Some(e);
                }
                ui.add_space(4.0);
            }
            if let Some(l) = &learning {
                ui.colored_label(theme::MAPPING, format!("Learning {}. Press a key, move a controller or a DMX channel.", l.target.name()));
            } else if !offered.is_empty() {
                let items = offered.iter().map(|t| (t.target.clone(), t.target.name().to_string())).collect();
                if let Some(target) = setup_ui::add_menu(ui, "learn_mapping", "Learn mapping", items) {
                    mapping_ui::request_learn(ui.ctx(), node, title, target);
                }
            }
            match edit {
                Some(Edit::Remove(id)) => node.lock().remove_mapping(id),
                Some(Edit::Relearn(id, target)) => mapping_ui::request_relearn(ui.ctx(), node, title, id, target),
                Some(Edit::Change(m)) => node.lock().edit_mapping(m.id, |slot| *slot = m),
                None => {}
            }
        });
}

/// One mapping as two lines: what drives what, and the options that apply.
fn mapping_block(
    ui: &mut Ui,
    m: &Mapping,
    names: &SetupNames,
    offered: &[TargetInfo],
    params: &[ParamDef],
    live: Option<crate::engine::mappings::MappingLive>,
) -> Option<Edit> {
    let mut result = None;
    let source = source_label(&m.source, names);
    let target = target_label_in(&m.target, offered);
    ui.horizontal(|ui| {
        let (color, hover) = match live {
            Some(l) if l.source_exists => (theme::SEM_SUCCESS, format!("The source is at {:.2}", l.value.unwrap_or(0.0))),
            _ => (theme::TEXT_DIM, "The source is not there".to_string()),
        };
        ui.colored_label(color, icon::CIRCLE).on_hover_text(hover);
        let r = ui.label(text(&source));
        if source.missing {
            r.on_hover_text("This controller, input or DMX channel is not in the setup (a controller that is not plugged in is still listed). The mapping is kept and works again when it is back.");
        }
        ui.label(icon::ARROW_RIGHT);
        let r = ui.label(text(&target));
        if target.missing {
            r.on_hover_text("This node no longer has this setting or control, for example after a mode change. The mapping is kept and works again when it is back.");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if setup_ui::delete_button(ui, "Remove this mapping") {
                result = Some(Edit::Remove(m.id));
            }
            if ui
                .small_button(icon::ARROWS_CLOCKWISE)
                .on_hover_text("Learn another source for this mapping; the range and options stay")
                .clicked()
            {
                result = Some(Edit::Relearn(m.id, m.target.clone()));
            }
        });
    });
    let kind = offered.iter().find(|t| t.target == m.target).map(|t| t.kind);
    let binary = source_is_binary(&m.source, names);
    if let (Some(kind), Some(binary)) = (kind, binary) {
        let options = kind.applicable(binary);
        let units = params.iter().find(|p| p.name() == m.target.name()).and_then(Units::of);
        let mut edited = m.clone();
        ui.indent(("mapping", m.id), |ui| {
            if options.range {
                range_row(ui, &mut edited, units);
            }
            if options.takeover {
                setup_ui::choice_combo(ui, ("takeover", m.id), "When it moves", &mut edited.takeover, &TAKEOVERS);
            }
            if !options.modes.is_empty() {
                let modes: Vec<_> = MODES.iter().copied().filter(|(mode, _, _)| options.modes.contains(mode)).collect();
                setup_ui::choice_combo(ui, ("mode", m.id), "On a press", &mut edited.binary, &modes);
            }
        });
        if edited != *m {
            result = Some(Edit::Change(edited));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate() -> ParamDef {
        ParamDef::Float { name: "Rate".into(), value: 1.0, min: 0.1, max: 20.0, step: 0.01, unit: " Hz" }
    }

    #[test]
    fn a_float_shows_the_mapped_part_of_its_range_in_its_own_units() {
        let u = Units::of(&rate()).expect("a number");
        assert!((u.value(0.0) - 0.1).abs() < 1e-5 && (u.value(1.0) - 20.0).abs() < 1e-5);
        assert!((u.value(0.5) - 10.05).abs() < 1e-4);
        assert!((u.position(u.value(0.25)) - 0.25).abs() < 1e-5);
        assert_eq!((u.unit, u.decimals, u.whole), (" Hz", 2, false));
    }

    #[test]
    fn an_int_goes_in_whole_steps_and_a_switch_has_no_units() {
        let u = Units::of(&ParamDef::Int { name: "Count".into(), value: 1, min: 1, max: 9 }).expect("a number");
        assert!(u.whole);
        assert_eq!(u.value(1.0), 9.0);
        assert!((u.position(5.0) - 0.5).abs() < 1e-6);
        assert!(Units::of(&ParamDef::Bool { name: "On".into(), value: false }).is_none());
        assert!(Units::of(&ParamDef::Choice { name: "Shape".into(), value: 0, options: vec!["a".into()] }).is_none());
    }

    #[test]
    fn a_degenerate_range_does_not_divide_by_zero() {
        let u = Units { min: 1.0, max: 1.0, unit: "", whole: false, decimals: 0 };
        assert_eq!(u.position(1.0), 0.0);
    }

    #[test]
    fn the_decimals_follow_the_step() {
        assert_eq!(decimals_for(1.0), 0);
        assert_eq!(decimals_for(0.1), 1);
        assert_eq!(decimals_for(0.05), 2);
        assert_eq!(decimals_for(0.0001), 4);
        assert_eq!(decimals_for(0.0), 0);
    }
}
