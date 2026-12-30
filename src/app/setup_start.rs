//! The Start page of the Setup window: five steps from an empty setup to light
//! on the fixtures, each ticked off when the setup and the graph say it is done.

use eframe::egui;
use egui_phosphor::regular as icon;

use crate::LightBeatApp;
use crate::app::panels::SetupTab;
use crate::app::view::View;
use crate::objects::group::Group;
use crate::objects::object::Object;
use crate::theme;
use crate::widgets::nodes::graph::LightPath;

/// What the five steps are judged by, as plain numbers and flags.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
    pub enabled_outputs: usize,
    pub fixtures: usize,
    /// Fixtures whose output exists in the setup.
    pub fixtures_with_output: usize,
    pub group_with_member: bool,
    pub path: LightPath,
}

/// `outputs` are (id, enabled) of the DMX outputs.
pub(crate) fn facts_of(outputs: &[(u32, bool)], fixtures: &[Object], groups: &[Group], path: LightPath) -> Facts {
    Facts {
        enabled_outputs: outputs.iter().filter(|(_, on)| *on).count(),
        fixtures: fixtures.len(),
        fixtures_with_output: fixtures.iter().filter(|o| outputs.iter().any(|(id, _)| *id == o.interface_id)).count(),
        group_with_member: groups.iter().any(|g| !g.object_ids.is_empty()),
        path,
    }
}

/// Which of the five steps are done, in order.
pub(crate) fn done(f: &Facts) -> [bool; 5] {
    [
        f.enabled_outputs > 0,
        f.fixtures_with_output > 0,
        f.group_with_member,
        f.path.output_with_target,
        f.path.effect_on_output,
    ]
}

pub(crate) fn all_done(f: &Facts) -> bool {
    done(f).iter().all(|d| *d)
}

/// Fixtures are there but none of them is sent anywhere.
pub(crate) fn fixtures_have_no_output(f: &Facts) -> bool {
    f.fixtures > 0 && f.fixtures_with_output == 0
}

enum Action {
    Go(SetupTab),
    AddOutput,
    AddFill,
    Help,
}

/// One row: tick, what to do, an optional note, and the button.
struct Row {
    done: bool,
    title: &'static str,
    note: &'static str,
    warn: Option<&'static str>,
    button: Option<(&'static str, Action)>,
}

fn rows(f: &Facts) -> [Row; 5] {
    let d = done(f);
    [
        Row {
            done: d[0],
            title: "Add a DMX output",
            note: "Where the light is sent: Art-Net or sACN.",
            warn: None,
            button: Some(("DMX outputs", Action::Go(SetupTab::DmxOutputs))),
        },
        Row {
            done: d[1],
            title: "Add your fixtures",
            note: "Each with its type, DMX address and output.",
            warn: fixtures_have_no_output(f).then_some("Fixtures exist, but none has an output: nothing is sent."),
            button: Some(("Fixtures", Action::Go(SetupTab::Fixtures))),
        },
        Row {
            done: d[2],
            title: "Put them in a group",
            note: "A group is what an effect draws on.",
            warn: None,
            button: Some(("Groups", Action::Go(SetupTab::Groups))),
        },
        Row {
            done: d[3],
            title: "Add an Output and pick the group",
            note: if f.path.has_output && !d[3] {
                "Select the Output on the canvas and pick the group in its inspector."
            } else {
                "The Output says which fixtures get the light."
            },
            warn: None,
            button: (!f.path.has_output).then_some(("Add an Output", Action::AddOutput)),
        },
        Row {
            done: d[4],
            title: "Send an effect to it",
            note: if f.path.has_effect && !d[4] {
                "Pick the Output under Send to in the effect's inspector. No wire is needed."
            } else {
                "A Fill with a gradient lights the whole group."
            },
            warn: None,
            button: (!f.path.has_effect).then_some(("Add a Fill", Action::AddFill)),
        },
    ]
}

impl LightBeatApp {
    pub(crate) fn show_start_page(&mut self, ui: &mut egui::Ui) {
        let outputs: Vec<(u32, bool)> = self.interface_manager.interfaces.iter().map(|e| (e.id, e.enabled)).collect();
        let facts = facts_of(&outputs, &self.object_manager.objects, &self.group_manager.groups, self.graph.light_path());

        if all_done(&facts) {
            ui.colored_label(theme::SEM_SUCCESS, egui::RichText::new("Light is set up.").strong());
            ui.add_space(4.0);
        }

        let mut action = None;
        egui::Grid::new("start_steps").num_columns(3).spacing([10.0, 10.0]).show(ui, |ui| {
            for (n, row) in rows(&facts).into_iter().enumerate() {
                let (glyph, color) = if row.done { (icon::CHECK_CIRCLE, theme::SEM_SUCCESS) } else { (icon::CIRCLE, theme::TEXT_DIM) };
                ui.label(egui::RichText::new(glyph).size(20.0).color(color));
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(format!("{}. {}", n + 1, row.title)).strong());
                    ui.colored_label(theme::TEXT_DIM, row.note);
                    if let Some(warn) = row.warn {
                        ui.colored_label(theme::SEM_WARNING, warn);
                    }
                });
                if let Some((caption, a)) = row.button
                    && ui.button(caption).clicked()
                {
                    action = Some(a);
                }
                ui.end_row();
            }
        });

        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.colored_label(theme::TEXT_DIM, "Press F1 on any node for help.");
            if ui.button("Getting started").clicked() {
                action = Some(Action::Help);
            }
        });

        match action {
            Some(Action::Go(tab)) => self.setup_active_tab = tab,
            Some(Action::AddOutput) => self.add_at_view_centre("Output", egui::Vec2::ZERO),
            Some(Action::AddFill) => self.add_at_view_centre(crate::widgets::nodes::output::effect::FILL.type_name, egui::vec2(-300.0, 0.0)),
            Some(Action::Help) => self.open_help_topic("getting-started"),
            None => {}
        }
    }

    /// A node of the registry on the root canvas, in the middle of what the
    /// canvas shows (the output and its first effect sit side by side through
    /// `shift`, so neither lands on the other).
    fn add_at_view_centre(&mut self, label: &str, shift: egui::Vec2) {
        let Some(idx) = self.graph.registry_entries().iter().position(|e| e.label == label) else { return };
        self.view = View::Patch;
        if self.graph.active_level_index() != 0 {
            self.graph.go_to_level(0);
        }
        let centre = self.graph.screen_to_world(self.graph.canvas_rect().center());
        self.graph.spawn_from_registry(idx, centre + shift);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::fixture::{DmxAddress, Fixture};

    fn fixture_on(output: u32) -> Object {
        let mut o = Object::new(1, "Par", &Fixture::new(1, "Par"), DmxAddress::default());
        o.interface_id = output;
        o
    }

    fn group(members: &[u32]) -> Group {
        let mut g = Group::new(1, "G");
        g.object_ids = members.to_vec();
        g
    }

    #[test]
    fn nothing_is_done_in_an_empty_setup() {
        let f = facts_of(&[], &[], &[], LightPath::default());
        assert_eq!(done(&f), [false; 5]);
        assert!(!all_done(&f));
        assert!(!fixtures_have_no_output(&f));
    }

    #[test]
    fn a_disabled_output_does_not_count_but_one_that_exists_does_for_fixtures() {
        let f = facts_of(&[(1, false)], &[fixture_on(1)], &[], LightPath::default());
        assert_eq!(done(&f)[..2], [false, true]);
    }

    #[test]
    fn fixtures_with_a_missing_output_are_called_out() {
        let f = facts_of(&[(1, true)], &[fixture_on(0)], &[], LightPath::default());
        assert_eq!(done(&f)[..2], [true, false]);
        assert!(fixtures_have_no_output(&f));
        let f = facts_of(&[(1, true)], &[fixture_on(7)], &[], LightPath::default());
        assert!(fixtures_have_no_output(&f), "an output that was deleted is the same as none");
    }

    #[test]
    fn a_group_needs_a_member() {
        assert!(!facts_of(&[], &[], &[group(&[])], LightPath::default()).group_with_member);
        assert!(facts_of(&[], &[], &[group(&[3])], LightPath::default()).group_with_member);
    }

    #[test]
    fn the_last_two_steps_follow_the_graph() {
        let path = LightPath { has_output: true, output_with_target: true, has_effect: true, effect_on_output: false };
        let f = facts_of(&[], &[], &[], path);
        assert_eq!(done(&f)[3..], [true, false]);
        let f = facts_of(&[], &[], &[], LightPath { effect_on_output: true, ..path });
        assert_eq!(done(&f)[3..], [true, true]);
    }

    #[test]
    fn all_five_make_light() {
        let path = LightPath { has_output: true, output_with_target: true, has_effect: true, effect_on_output: true };
        let f = facts_of(&[(1, true)], &[fixture_on(1)], &[group(&[1])], path);
        assert!(all_done(&f));
    }

    #[test]
    fn a_step_that_is_done_offers_no_button_that_would_add_a_duplicate() {
        let path = LightPath { has_output: true, output_with_target: false, has_effect: true, effect_on_output: false };
        let r = rows(&facts_of(&[], &[], &[], path));
        assert!(r[3].button.is_none() && r[4].button.is_none());
        assert!(rows(&Facts::default())[3].button.is_some());
    }
}
