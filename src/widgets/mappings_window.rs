//! The Mappings window (View, Mappings): every mapping of the project on one
//! list, whatever level its node is on, to find, filter, jump to and remove.
//!
//! The rows are built by the graph (`NodeGraph::mapping_index`) and handed in;
//! this file knows how to sort and filter them and how to draw them. The
//! layout is a plain filter line above one table, with no panels inside the
//! window, which would collapse it.

use egui::{Context, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use egui_phosphor::regular as icon;

use crate::engine::mappings::labels::{SetupNames, source_is_binary, source_label, targets_of};
use crate::engine::mappings::model::TargetKind;
use crate::engine::mappings::{BinaryMode, Mapping, Takeover};
use crate::engine::types::{NodeId, SharedState};
use crate::theme;
use crate::widgets::setup_ui;

/// One mapping of the project and where it lives.
#[derive(Clone)]
pub struct MappingRow {
    pub node_id: NodeId,
    pub shared: SharedState,
    pub node_title: String,
    pub node_type: String,
    /// The level, as "Root / Shelf".
    pub place: String,
    pub mapping: Mapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// By source: a source that drives several targets shows them together.
    #[default]
    Source,
    Node,
}

#[derive(Default)]
pub struct MappingsWindow {
    pub open: bool,
    filter: String,
    sort: Sort,
}

/// What the user asked for in the window.
pub enum WindowRequest {
    /// Open the level of the node and select it.
    Go(NodeId),
}

/// The words a row can be found by, lowercased: source, node, type, target, place.
fn haystack(row: &MappingRow, names: &SetupNames) -> String {
    let source = source_label(&row.mapping.source, names).text;
    format!("{source} {} {} {} {}", row.node_title, row.node_type, row.mapping.target.name(), row.place).to_lowercase()
}

/// The rows to show, in order: every word of the filter must appear somewhere
/// in a row, then sorted.
pub fn visible_rows(rows: &[MappingRow], names: &SetupNames, filter: &str, sort: Sort) -> Vec<usize> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let mut keep: Vec<(usize, String, String)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let hay = haystack(r, names);
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .map(|(i, r)| {
            let source = source_label(&r.mapping.source, names).text.to_lowercase();
            let node = format!("{} {}", r.node_title, r.place).to_lowercase();
            match sort {
                Sort::Source => (i, source, node),
                Sort::Node => (i, node, source),
            }
        })
        .collect();
    keep.sort_by(|a, b| (&a.1, &a.2, a.0).cmp(&(&b.1, &b.2, b.0)));
    keep.into_iter().map(|(i, _, _)| i).collect()
}

/// One line on what a mapping does besides driving: "Direct", "Hold", "Toggle",
/// "25-75%", "Inverted", "Pick up". Empty when its source or target is gone
/// and the options cannot be told.
pub fn mode_summary(m: &Mapping, source_is_binary: Option<bool>, kind: Option<TargetKind>) -> String {
    let (Some(binary), Some(kind)) = (source_is_binary, kind) else { return String::new() };
    let options = kind.applicable(binary);
    let mut parts: Vec<String> = Vec::new();
    if options.range {
        if m.max < m.min {
            parts.push(format!("inverted {:.0}-{:.0}%", m.min * 100.0, m.max * 100.0));
        } else if m.min != 0.0 || m.max != 1.0 {
            parts.push(format!("{:.0}-{:.0}%", m.min * 100.0, m.max * 100.0));
        }
    }
    if options.takeover && m.takeover == Takeover::Pickup {
        parts.push("pick up".to_string());
    }
    if let Some(mode) = options.modes.iter().find(|&&mode| mode == m.binary) {
        parts.push(
            match mode {
                BinaryMode::Hold => "hold",
                BinaryMode::Toggle => "toggle",
                BinaryMode::Step => "step",
            }
            .to_string(),
        );
    }
    if parts.is_empty() { "direct".to_string() } else { parts.join(", ") }
}

impl MappingsWindow {
    pub fn new(open: bool) -> Self {
        Self { open, ..Self::default() }
    }

    /// Draw the window when it is open. `rows` are all the mappings of the
    /// project; a removal is made here, a jump is returned.
    pub fn show(&mut self, ctx: &Context, rows: &[MappingRow]) -> Option<WindowRequest> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut request = None;
        egui::Window::new("Mappings")
            .id(egui::Id::new("mappings_window"))
            .open(&mut open)
            .resizable(true)
            .default_size([780.0, 340.0])
            .min_width(480.0)
            .min_height(160.0)
            .show(ctx, |ui| {
                let names = crate::widgets::mapping_ui::names(ctx);
                request = self.contents(ui, rows, &names);
            });
        self.open = open;
        request
    }

    fn contents(&mut self, ui: &mut Ui, rows: &[MappingRow], names: &SetupNames) -> Option<WindowRequest> {
        ui.horizontal(|ui| {
            ui.label(icon::MAGNIFYING_GLASS);
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .id(egui::Id::new("mappings_filter"))
                    .hint_text("Filter by source, node or target")
                    .desired_width(220.0),
            );
            ui.label("Sort by");
            ui.selectable_value(&mut self.sort, Sort::Source, "Source").on_hover_text("A source that drives several targets shows them together");
            ui.selectable_value(&mut self.sort, Sort::Node, "Node");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.colored_label(theme::TEXT_DIM, format!("{} mappings", rows.len()));
            });
        });
        ui.separator();
        if rows.is_empty() {
            setup_ui::empty_state(
                ui,
                "Nothing is mapped yet. Right-click a control or a setting, choose Learn mapping, then press a key or move a controller or a DMX channel.",
            );
            return None;
        }
        let shown = visible_rows(rows, names, &self.filter, self.sort);
        if shown.is_empty() {
            setup_ui::empty_state(ui, "No mapping matches the filter.");
            return None;
        }
        let mut request = None;
        let mut remove: Option<(SharedState, u32)> = None;
        let room = ui.available_height();
        TableBuilder::new(ui)
            .id_salt("mappings_table")
            .striped(true)
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .max_scroll_height(room)
            .column(Column::exact(20.0))
            .column(Column::initial(170.0).at_least(80.0).clip(true))
            .column(Column::initial(200.0).at_least(80.0).clip(true))
            .column(Column::initial(120.0).at_least(60.0).clip(true))
            .column(Column::remainder().at_least(80.0).clip(true))
            .column(Column::exact(52.0))
            .header(20.0, |mut header| {
                header.col(|_| {});
                header.col(|ui| {
                    ui.strong("Source");
                });
                header.col(|ui| {
                    ui.strong("Target");
                });
                header.col(|ui| {
                    ui.strong("Where");
                });
                header.col(|ui| {
                    ui.strong("Mode");
                });
                header.col(|_| {});
            })
            .body(|body| {
                body.rows(22.0, shown.len(), |mut row| {
                    let r = &rows[shown[row.index()]];
                    // One lock for everything the row needs from the node.
                    let (live, offered) = {
                        let s = r.shared.lock();
                        (s.mapping_live.iter().find(|l| l.id == r.mapping.id).copied(), targets_of(&s))
                    };
                    let kind = offered.iter().find(|t| t.target == r.mapping.target).map(|t| t.kind);
                    let source = source_label(&r.mapping.source, names);
                    row.col(|ui| {
                        let (color, hover) = match live {
                            Some(l) if l.source_exists => (theme::SEM_SUCCESS, format!("{:.2}", l.value.unwrap_or(0.0))),
                            _ => (theme::TEXT_DIM, "The source is not there".to_string()),
                        };
                        ui.colored_label(color, icon::CIRCLE).on_hover_text(hover);
                    });
                    row.col(|ui| {
                        let text = RichText::new(&source.text).color(if source.missing { theme::SEM_WARNING } else { theme::TEXT });
                        let label = ui.label(text);
                        if source.missing {
                            label.on_hover_text("This controller, input or DMX channel is not in the setup. The mapping is kept.");
                        }
                    });
                    row.col(|ui| {
                        let gone = kind.is_none();
                        let text = RichText::new(format!("{}: {}", r.node_title, r.mapping.target.name()))
                            .color(if gone { theme::SEM_WARNING } else { theme::TEXT });
                        let label = ui.label(text);
                        if gone {
                            label.on_hover_text("The node no longer has this setting or control. The mapping is kept.");
                        }
                    });
                    row.col(|ui| {
                        ui.colored_label(theme::TEXT_DIM, &r.place);
                    });
                    row.col(|ui| {
                        let binary = source_is_binary(&r.mapping.source, names);
                        ui.colored_label(theme::TEXT_DIM, mode_summary(&r.mapping, binary, kind));
                    });
                    row.col(|ui| {
                        if ui.small_button(icon::ARROW_SQUARE_OUT).on_hover_text("Go to the node").clicked() {
                            request = Some(WindowRequest::Go(r.node_id));
                        }
                        if setup_ui::delete_button(ui, "Remove this mapping") {
                            remove = Some((r.shared.clone(), r.mapping.id));
                        }
                    });
                });
            });
        if let Some((shared, id)) = remove {
            shared.lock().remove_mapping(id);
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::{Source, Target};

    fn row(node: &str, place: &str, source: Source, target: &str) -> MappingRow {
        MappingRow {
            node_id: NodeId(1),
            shared: crate::engine::types::new_shared_state(0, 0),
            node_title: node.into(),
            node_type: "Fader".into(),
            place: place.into(),
            mapping: Mapping::new(1, source, Target::Setting { name: target.into() }, TargetKind::Float),
        }
    }

    fn key(k: &str) -> Source {
        Source::Key { key: k.into(), shift: false }
    }

    fn rows() -> Vec<MappingRow> {
        vec![
            row("Master", "Root", key("Q"), "value"),
            row("Strobe", "Root / Shelf", key("Z"), "Rate"),
            row("Spare", "Root / Shelf", key("Q"), "Rate"),
        ]
    }

    #[test]
    fn sorted_by_source_a_key_that_drives_two_targets_sits_together() {
        let r = rows();
        let order = visible_rows(&r, &SetupNames::default(), "", Sort::Source);
        let sources: Vec<String> = order.iter().map(|&i| source_label(&r[i].mapping.source, &SetupNames::default()).text).collect();
        assert_eq!(sources, ["Key Q", "Key Q", "Key Z"]);
    }

    #[test]
    fn sorted_by_node_the_titles_come_first_then_the_levels() {
        let r = rows();
        let order = visible_rows(&r, &SetupNames::default(), "", Sort::Node);
        assert_eq!(order.iter().map(|&i| r[i].node_title.as_str()).collect::<Vec<_>>(), ["Master", "Spare", "Strobe"]);
    }

    #[test]
    fn the_filter_matches_source_node_target_and_place_and_wants_every_word() {
        let r = rows();
        let n = SetupNames::default();
        let find = |f: &str| visible_rows(&r, &n, f, Sort::Source).into_iter().map(|i| r[i].node_title.clone()).collect::<Vec<_>>();
        assert_eq!(find("key z"), ["Strobe"]);
        assert_eq!(find("master"), ["Master"]);
        assert_eq!(find("rate"), ["Spare", "Strobe"], "same target text, sorted by source: Q before Z");
        assert_eq!(find("shelf q"), ["Spare"]);
        assert!(find("nothing like it").is_empty());
        assert_eq!(find("  ").len(), 3);
    }

    #[test]
    fn the_mode_line_names_only_what_applies() {
        let mut m = Mapping::new(1, key("Q"), Target::Setting { name: "x".into() }, TargetKind::Float);
        assert_eq!(mode_summary(&m, Some(true), Some(TargetKind::Float)), "hold");
        m.binary = BinaryMode::Toggle;
        assert_eq!(mode_summary(&m, Some(true), Some(TargetKind::Float)), "toggle");
        m.min = 0.25;
        m.max = 0.75;
        assert_eq!(mode_summary(&m, Some(false), Some(TargetKind::Float)), "25-75%");
        m.takeover = Takeover::Pickup;
        assert_eq!(mode_summary(&m, Some(false), Some(TargetKind::Float)), "25-75%, pick up");
        m.min = 1.0;
        m.max = 0.0;
        assert!(mode_summary(&m, Some(false), Some(TargetKind::Level)).starts_with("inverted 100-0%"));
        let press = Mapping::new(2, key("Q"), Target::Hand { name: "press".into() }, TargetKind::Press);
        assert_eq!(mode_summary(&press, Some(true), Some(TargetKind::Press)), "direct");
        assert_eq!(mode_summary(&press, None, Some(TargetKind::Press)), "");
        assert_eq!(mode_summary(&press, Some(true), None), "");
    }
}
