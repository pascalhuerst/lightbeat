//! The "Mappings" section at the end of a node's inspector: what drives this
//! node's settings and controls, with the options of each, and the button that
//! starts "Learn mapping".

use egui::{RichText, Ui};
use egui_phosphor::regular as icon;

use crate::engine::mappings::labels::{SetupNames, source_is_binary, source_label, target_label_in, targets_of};
use crate::engine::mappings::{BinaryMode, Takeover, Target};
use crate::engine::types::SharedState;
use crate::theme;
use crate::widgets::setup_ui;

/// What the user asked for in the section.
pub enum Request {
    /// Wait for a key, a controller or a DMX channel for this target.
    Learn(Target),
    Cancel,
}

const TAKEOVERS: [(Takeover, &str, &str); 2] = [
    (Takeover::Immediate, "Jump", "The setting follows the source at once."),
    (Takeover::Pickup, "Pick up", "The setting stays until the source has reached its value."),
];

const MODES: [(BinaryMode, &str, &str); 3] = [
    (BinaryMode::Hold, "Hold", "At the top of the range while the key is down, at the bottom when it is up."),
    (BinaryMode::Toggle, "Toggle", "Each press flips between the ends of the range."),
    (BinaryMode::Step, "Step", "Each press goes to the next option."),
];

/// `learning` is the target this node is waiting to learn, if any.
pub fn show(ui: &mut Ui, node: &SharedState, names: &SetupNames, learning: Option<&Target>) -> Option<Request> {
    let mut request = None;
    ui.separator();
    setup_ui::section(ui, "Mappings");
    let mut shared = node.lock();
    let offered = targets_of(&shared);
    let list = shared.mappings.clone();
    if list.is_empty() {
        setup_ui::empty_state(ui, "Nothing drives this node. Learn a key, a controller or a DMX channel.");
    }
    for m in list {
        let source = source_label(&m.source, names);
        let target = target_label_in(&m.target, &offered);
        let live = shared.mapping_live.iter().find(|l| l.id == m.id).copied();
        let mut remove = false;
        ui.horizontal(|ui| {
            let (color, hover) = match live {
                Some(l) if l.source_exists => (theme::SEM_SUCCESS, format!("{:.2}", l.value.unwrap_or(0.0))),
                _ => (theme::TEXT_DIM, "The source is not there".to_string()),
            };
            ui.colored_label(color, icon::CIRCLE).on_hover_text(hover);
            let text = |label: &crate::engine::mappings::labels::Label| {
                RichText::new(&label.text).color(if label.missing { theme::SEM_DANGER } else { theme::TEXT })
            };
            ui.label(text(&source));
            ui.label(icon::ARROW_RIGHT);
            ui.label(text(&target));
            remove = setup_ui::delete_button(ui, "Remove this mapping");
        });
        let kind = offered.iter().find(|t| t.target == m.target).map(|t| t.kind);
        let binary = source_is_binary(&m.source, names);
        let mut edited = m.clone();
        if let (Some(kind), Some(binary)) = (kind, binary) {
            let options = kind.applicable(binary);
            ui.indent(("mapping", m.id), |ui| {
                if options.range {
                    ui.horizontal(|ui| {
                        ui.label("Range");
                        ui.add(egui::DragValue::new(&mut edited.min).range(0.0..=1.0).speed(0.01).fixed_decimals(2));
                        ui.label("to");
                        ui.add(egui::DragValue::new(&mut edited.max).range(0.0..=1.0).speed(0.01).fixed_decimals(2));
                    });
                }
                if options.takeover {
                    setup_ui::choice_combo(ui, ("takeover", m.id), "When it moves", &mut edited.takeover, &TAKEOVERS);
                }
                if !options.modes.is_empty() {
                    let modes: Vec<_> = MODES.iter().copied().filter(|(mode, _, _)| options.modes.contains(mode)).collect();
                    setup_ui::choice_combo(ui, ("mode", m.id), "On a press", &mut edited.binary, &modes);
                }
            });
        }
        if remove {
            shared.remove_mapping(m.id);
        } else if edited != m {
            shared.edit_mapping(m.id, |slot| *slot = edited);
        }
    }
    if let Some(target) = learning {
        ui.horizontal(|ui| {
            ui.colored_label(theme::SEM_WARNING, format!("Press a key, move a control or a DMX channel for {} ...", target.name()));
            if ui.button("Cancel").clicked() {
                request = Some(Request::Cancel);
            }
        });
    } else if !offered.is_empty() {
        let items = offered.iter().map(|t| (t.target.clone(), t.target.name().to_string())).collect();
        if let Some(target) = setup_ui::add_menu(ui, "learn_mapping", "Learn mapping for", items) {
            request = Some(Request::Learn(target));
        }
    }
    request
}
