use egui::{self, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use crate::objects::fixture::{DmxAddress, Fixture};
use crate::objects::fixture_presets::{self, DEFAULT_PIXELS};
use crate::objects::group::Group;
use crate::objects::object::Object;
use std::collections::HashMap;

use crate::dmx_io::{SharedDmxState, UniverseKey};
use crate::objects::patch::{self, Conflict, UNIVERSE_CHANNELS};
use crate::theme;
use crate::widgets::fixture_list::FixtureManager;
use crate::widgets::group_list::GroupManager;
use crate::widgets::identify::{Identify, Target};
use crate::widgets::setup_ui;
use crate::widgets::universe_map::{self, Ghost, MapInput};

const NOT_SENT: &str = "This fixture is not sent anywhere";

/// What the "Add fixtures" step makes: one of the user's templates or a
/// built-in preset (which becomes a template on Add).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TypeChoice {
    Template(u32),
    Preset(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupChoice {
    NoGroup,
    Existing(u32),
    New,
}

/// The fields of the "Add fixtures" step. They stay between frames and adds,
/// so adding a second run starts where the first stopped.
struct AddForm {
    kind: TypeChoice,
    count: i32,
    /// None follows the default (last used, most used, first).
    output: Option<u32>,
    last_output: Option<u32>,
    /// `start_channel` is the one shown in the form.
    address: DmxAddress,
    gap: i32,
    /// True once the start channel was typed in for the current combination
    /// of output, address and footprint; until then it is proposed.
    start_manual: bool,
    start_key: Option<(u32, u8, u8, u8, usize)>,
    pixels: i32,
    layout: usize,
    group: GroupChoice,
    new_group_name: String,
    /// Where Add would put the fixtures right now, for the universe map.
    preview: Vec<Ghost>,
}

impl AddForm {
    fn new() -> Self {
        Self {
            kind: TypeChoice::Preset(0),
            count: 1,
            output: None,
            last_output: None,
            address: DmxAddress::default(),
            gap: 0,
            start_manual: false,
            start_key: None,
            pixels: DEFAULT_PIXELS as i32,
            layout: 0,
            group: GroupChoice::NoGroup,
            new_group_name: String::new(),
            preview: Vec::new(),
        }
    }
}

/// Fields of the bar that edits the selected rows.
struct BulkForm {
    net: u8,
    subnet: u8,
    universe: u8,
    start_channel: i32,
    gap: i32,
}

/// Manages object instances.
pub struct ObjectManager {
    pub objects: Vec<Object>,
    pub needs_sync: bool,
    next_id: u32,
    selected: Vec<u32>,
    last_clicked: Option<u32>,
    bulk: BulkForm,
    add: AddForm,
}

impl ObjectManager {
    pub fn new() -> Self {
        Self::from_objects(Vec::new())
    }

    pub fn from_objects(objects: Vec<Object>) -> Self {
        let next_id = objects.iter().map(|o| o.id).max().unwrap_or(0) + 1;
        Self {
            objects,
            needs_sync: false,
            next_id,
            selected: Vec::new(),
            last_clicked: None,
            bulk: BulkForm { net: 0, subnet: 0, universe: 0, start_channel: 1, gap: 0 },
            add: AddForm::new(),
        }
    }

    /// The ids of the rows ticked in the table.
    pub fn selected(&self) -> &[u32] {
        &self.selected
    }

    /// The selection in the order of the table, which is the order it is patched in.
    fn selected_in_order(&self) -> Vec<u32> {
        self.objects.iter().map(|o| o.id).filter(|id| self.selected.contains(id)).collect()
    }

    /// A copy right after the original, with a fresh id. It is patched right
    /// behind the original when that fits in the universe, so the two do not
    /// overlap.
    fn duplicate(&mut self, id: u32) {
        let Some(pos) = self.objects.iter().position(|o| o.id == id) else { return };
        let mut copy = self.objects[pos].clone();
        copy.id = self.next_id;
        self.next_id += 1;
        copy.name = setup_ui::copy_name(&copy.name);
        let next_start = u32::from(copy.address.start_channel) + copy.dmx_footprint() as u32;
        if next_start + copy.dmx_footprint() as u32 <= 513 {
            copy.address.start_channel = next_start as u16;
        }
        self.objects.insert(pos + 1, copy);
        self.needs_sync = true;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        fixtures: &mut FixtureManager,
        groups: &mut GroupManager,
        interface_names: &[(u32, String)],
        dmx: &SharedDmxState,
        identify: &mut Identify,
    ) {
        self.selected.retain(|id| self.objects.iter().any(|o| o.id == *id));

        let conflicts = patch::conflicts(&self.objects);
        let conflict_texts: HashMap<u32, String> = conflicts.iter()
            .map(|(id, c)| (*id, conflict_text(c, &self.objects)))
            .collect();
        let blocked = Identify::blocked_by(dmx);

        if self.objects.is_empty() {
            setup_ui::empty_state(ui, "No fixtures yet. Add some below.");
        } else {
            if let Some(summary) = conflict_summary(&conflicts) {
                ui.colored_label(theme::SEM_DANGER, summary);
            }
            if !self.selected().is_empty() {
                self.show_bulk_bar(ui, groups, interface_names, blocked, identify);
            }
            self.show_table(ui, &fixtures.fixtures, &groups.groups, interface_names, &conflict_texts, blocked, identify);
        }

        self.show_map(ui, &fixtures.fixtures, interface_names, identify.ids());

        ui.separator();
        self.show_add(ui, fixtures, groups, interface_names);
    }

    /// The universe map, and what a click or a drag in it does to the table's
    /// selection and the objects.
    fn show_map(&mut self, ui: &mut Ui, fixtures: &[Fixture], interface_names: &[(u32, String)], identified: &[u32]) {
        if self.objects.is_empty() && self.add.preview.is_empty() {
            return;
        }
        ui.add_space(6.0);
        let mut out = None;
        egui::CollapsingHeader::new(RichText::new("Universe map").strong())
            .id_salt("universe_map")
            .default_open(true)
            .show(ui, |ui| {
                out = Some(universe_map::show(ui, MapInput {
                    objects: &mut self.objects,
                    fixtures,
                    interface_names,
                    selected: &self.selected,
                    identified,
                    ghosts: &self.add.preview,
                }));
            });
        let Some(out) = out else { return };
        if out.moved {
            self.needs_sync = true;
        }
        if let Some(id) = out.select_only {
            self.selected = vec![id];
            self.last_clicked = Some(id);
        }
        match out.click {
            Some(click) if click.id.is_some() => {
                let Some(id) = click.id else { return };
                if click.ctrl || click.shift {
                    let order: Vec<u32> = self.objects.iter().map(|o| o.id).collect();
                    let on = click.shift || !self.selected.contains(&id);
                    patch::click_select(&mut self.selected, &order, &mut self.last_clicked, id, on, click.shift);
                } else {
                    self.selected = vec![id];
                    self.last_clicked = Some(id);
                }
            }
            Some(click) if !click.ctrl && !click.shift => self.selected.clear(),
            _ => {}
        }
    }

    fn show_table(
        &mut self,
        ui: &mut Ui,
        fixtures: &[Fixture],
        groups: &[Group],
        interface_names: &[(u32, String)],
        conflict_texts: &HashMap<u32, String>,
        blocked: Option<&str>,
        identify: &mut Identify,
    ) {
        let group_object_ids: Vec<u32> = groups.iter().flat_map(|g| g.object_ids.iter().copied()).collect();
        let mut remove_id = None;
        let mut duplicate_id = None;
        let mut dirty = false;
        let mut clicked: Option<(u32, bool, bool)> = None;
        let mut toggle_all: Option<bool> = None;
        let all_selected = !self.objects.is_empty() && self.selected.len() == self.objects.len();
        let selected = &self.selected;

        TableBuilder::new(ui)
            .striped(true)
            .column(Column::exact(24.0))   // selection
            .column(Column::remainder().at_least(120.0).clip(true)) // Name
            .column(Column::remainder().at_least(120.0).clip(true)) // Template
            .column(Column::exact(60.0))   // Ch
            .column(Column::exact(150.0))  // Address
            .column(Column::initial(140.0).at_least(100.0).clip(true)) // Interface
            .column(Column::exact(50.0))   // Foot
            .column(Column::exact(78.0))   // identify, duplicate and delete
            .header(20.0, |mut header| {
                header.col(|ui| {
                    let mut on = all_selected;
                    if ui.checkbox(&mut on, "").on_hover_text("Select all or none").changed() {
                        toggle_all = Some(on);
                    }
                });
                header.col(|ui| { ui.strong("Name"); });
                header.col(|ui| { ui.strong("Type"); });
                header.col(|ui| { ui.strong("Ch").on_hover_text("Start channel"); });
                header.col(|ui| { ui.strong("Address").on_hover_text("Net.subnet.universe"); });
                header.col(|ui| { ui.strong("Output"); });
                header.col(|ui| { ui.strong("Foot").on_hover_text("DMX footprint in channels"); });
                header.col(|_ui| {});
            })
            .body(|mut body| {
                for obj in &mut self.objects {
                    let is_selected = selected.contains(&obj.id);
                    let sends = interface_names.iter().any(|(id, _)| *id == obj.interface_id);
                    body.row(22.0, |mut row| {
                        row.set_selected(is_selected);
                        row.col(|ui| {
                            ui.push_id(("select", obj.id), |ui| {
                                let mut on = is_selected;
                                let r = ui.checkbox(&mut on, "").on_hover_text("Select; Shift+click selects a range");
                                if r.changed() {
                                    clicked = Some((obj.id, on, ui.input(|i| i.modifiers.shift)));
                                }
                            });
                        });
                        let lit = identify.ids().contains(&obj.id);
                        row.col(|ui| {
                            let mut edit = egui::TextEdit::singleline(&mut obj.name).id_salt(("name", obj.id));
                            if lit {
                                edit = edit.text_color(theme::IDENTIFY).background_color(theme::IDENTIFY_FILL);
                            }
                            ui.add_sized([ui.available_width(), 20.0], edit);
                        });
                        row.col(|ui| {
                            let fixture_name = fixtures.iter()
                                .find(|f| f.id == obj.fixture_id)
                                .map(|f| f.name.as_str())
                                .unwrap_or(setup_ui::MISSING);
                            ui.colored_label(theme::TEXT_MUTED, fixture_name);
                        });
                        row.col(|ui| {
                            ui.push_id(("channel", obj.id), |ui| {
                                let problem = conflict_texts.get(&obj.id);
                                if problem.is_some() {
                                    danger_text(ui);
                                }
                                let mut addr = obj.address.start_channel as i32;
                                let drag = ui.add(egui::DragValue::new(&mut addr).range(1..=UNIVERSE_CHANNELS as i32));
                                if drag.changed() {
                                    obj.address.start_channel = addr as u16;
                                    dirty = true;
                                }
                                if let Some(text) = problem {
                                    drag.on_hover_text(text);
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.push_id(("address", obj.id), |ui| {
                                let a = &mut obj.address;
                                if setup_ui::dmx_address(ui, &mut a.net, &mut a.subnet, &mut a.universe) {
                                    dirty = true;
                                }
                            });
                        });
                        row.col(|ui| {
                            let known = interface_names.iter().find(|(id, _)| *id == obj.interface_id);
                            let not_sent = known.is_none();
                            let current = known.map_or(
                                if obj.interface_id == 0 { "(none)" } else { setup_ui::MISSING },
                                |(_, name)| name.as_str(),
                            );
                            let mut shown = RichText::new(current);
                            if not_sent {
                                shown = shown.color(theme::SEM_WARNING);
                            }
                            let combo = egui::ComboBox::from_id_salt(("iface", obj.id))
                                .width(ui.available_width())
                                .selected_text(shown)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_value(&mut obj.interface_id, 0, "(none)").changed() {
                                        dirty = true;
                                    }
                                    for (iid, iname) in interface_names {
                                        if ui.selectable_value(&mut obj.interface_id, *iid, iname).changed() {
                                            dirty = true;
                                        }
                                    }
                                });
                            if not_sent {
                                combo.response.on_hover_text(NOT_SENT);
                            }
                        });
                        row.col(|ui| {
                            ui.colored_label(
                                theme::TEXT_DIM,
                                format!("{}", obj.dmx_footprint()),
                            );
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                let target = Target::Fixture(obj.id);
                                let on = identify.is_on(&target);
                                let hover = if sends {
                                    setup_ui::identify_hover("this fixture", on, blocked)
                                } else {
                                    "Identify needs a DMX output: this fixture is not sent anywhere".to_string()
                                };
                                if setup_ui::identify_toggle(ui, on, sends, &hover) {
                                    identify.toggle(target);
                                }
                                if setup_ui::duplicate_button(ui, "Duplicate fixture") {
                                    duplicate_id = Some(obj.id);
                                }
                                let hover = setup_ui::delete_hover("Delete fixture", setup_ui::use_count(obj.id, &group_object_ids), "group");
                                if setup_ui::delete_button(ui, &hover) {
                                    remove_id = Some(obj.id);
                                }
                            });
                        });
                    });
                }
            });

        if let Some(on) = toggle_all {
            self.selected = if on { self.objects.iter().map(|o| o.id).collect() } else { Vec::new() };
        }
        if let Some((id, on, range)) = clicked {
            let order: Vec<u32> = self.objects.iter().map(|o| o.id).collect();
            patch::click_select(&mut self.selected, &order, &mut self.last_clicked, id, on, range);
        }
        if let Some(id) = remove_id {
            self.objects.retain(|o| o.id != id);
            self.needs_sync = true;
        }
        if let Some(id) = duplicate_id {
            self.duplicate(id);
        }
        if dirty {
            self.needs_sync = true;
        }
    }

    /// The bar above the table while rows are ticked. Every edit is a pure
    /// function of `objects::patch`, applied to the selection in table order.
    fn show_bulk_bar(
        &mut self,
        ui: &mut Ui,
        groups: &mut GroupManager,
        interface_names: &[(u32, String)],
        blocked: Option<&str>,
        identify: &mut Identify,
    ) {
        let ids = self.selected_in_order();
        let can_identify = self.objects.iter()
            .any(|o| ids.contains(&o.id) && interface_names.iter().any(|(id, _)| *id == o.interface_id));
        let mut delete = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{} selected", ids.len())).strong());

            let mut output = None;
            egui::ComboBox::from_id_salt("bulk_output")
                .selected_text("Output...")
                .show_ui(ui, |ui| {
                    if ui.selectable_label(false, "(none)").clicked() {
                        output = Some(0);
                    }
                    for (iid, iname) in interface_names {
                        if ui.selectable_label(false, iname).clicked() {
                            output = Some(*iid);
                        }
                    }
                });
            if let Some(iid) = output {
                patch::set_output(&mut self.objects, &ids, iid);
                self.needs_sync = true;
            }

            ui.separator();
            ui.label("Address");
            let b = &mut self.bulk;
            setup_ui::dmx_address(ui, &mut b.net, &mut b.subnet, &mut b.universe);
            if ui.button("Set").on_hover_text("Move the selected to this universe; their start channels stay").clicked() {
                patch::set_address(&mut self.objects, &ids, b.net, b.subnet, b.universe);
                self.needs_sync = true;
            }

            ui.separator();
            ui.label("Start ch");
            ui.add(egui::DragValue::new(&mut b.start_channel).range(1..=UNIVERSE_CHANNELS as i32));
            ui.label("Gap");
            ui.add(egui::DragValue::new(&mut b.gap).range(0..=64));
            let hover = "Patch the selected one after the other from this channel, in the order of the table. What does not fit in a universe goes to channel 1 of the next one.";
            if ui.button("Renumber").on_hover_text(hover).clicked() {
                patch::renumber(&mut self.objects, &ids, b.start_channel as u16, b.gap as usize);
                self.needs_sync = true;
            }

            ui.separator();
            let mut items: Vec<(Option<u32>, String)> = groups.groups.iter().map(|g| (Some(g.id), g.name.clone())).collect();
            items.push((None, "New group".to_string()));
            if let Some(target) = setup_ui::add_menu(ui, "bulk_group", "Group selected", items) {
                match target {
                    Some(group_id) => groups.add_members(group_id, &ids),
                    None => {
                        let name = unused_group_name(&groups.groups);
                        groups.add_group_with(&name, &ids);
                    }
                }
            }

            ui.separator();
            let target = Target::selection(&ids);
            let on = identify.is_on(&target);
            let hover = if can_identify {
                setup_ui::identify_hover("the selected fixtures", on, blocked)
            } else {
                "Identify needs a DMX output: none of the selected is sent anywhere".to_string()
            };
            if setup_ui::identify_toggle_captioned(ui, "Identify", on, can_identify, &hover) {
                identify.toggle(target);
            }

            ui.separator();
            delete = setup_ui::confirm_button(ui, "bulk_delete", "Delete", "Really delete", "Delete the selected fixtures");
        });
        if delete {
            self.objects.retain(|o| !ids.contains(&o.id));
            self.selected.clear();
            self.needs_sync = true;
        }
    }

    /// The one step that makes fixtures: type, how many, where they are sent
    /// and patched, and which group they join.
    fn show_add(
        &mut self,
        ui: &mut Ui,
        fixtures: &mut FixtureManager,
        groups: &mut GroupManager,
        interface_names: &[(u32, String)],
    ) {
        setup_ui::section(ui, "Add fixtures");
        let presets = fixture_presets::presets();
        let layouts = fixture_presets::strip_layouts();
        let interface_ids: Vec<u32> = interface_names.iter().map(|(id, _)| *id).collect();
        let objects = &self.objects;
        let form = &mut self.add;

        let kind_ok = match form.kind {
            TypeChoice::Template(id) => fixtures.fixtures.iter().any(|f| f.id == id),
            TypeChoice::Preset(i) => i < presets.len(),
        };
        if !kind_ok {
            form.kind = fixtures.fixtures.first().map_or(TypeChoice::Preset(0), |f| TypeChoice::Template(f.id));
        }
        if let GroupChoice::Existing(id) = form.group
            && !groups.groups.iter().any(|g| g.id == id)
        {
            form.group = GroupChoice::NoGroup;
        }
        form.layout = form.layout.min(layouts.len() - 1);
        let output = match form.output {
            Some(id) if id == 0 || interface_ids.contains(&id) => id,
            _ => patch::default_output(objects, &interface_ids, form.last_output),
        };

        let candidate: Fixture = match form.kind {
            TypeChoice::Template(id) => fixtures.fixtures.iter().find(|f| f.id == id).cloned()
                .unwrap_or_else(fixture_presets::dimmer),
            TypeChoice::Preset(i) => presets[i].build(form.pixels.max(1) as usize, &layouts[form.layout].1),
        };
        let footprint = candidate.dmx_footprint();

        // The proposal follows the combination it was made for; typing in the
        // field freezes it until the combination changes.
        let key = (output, form.address.net, form.address.subnet, form.address.universe, footprint);
        if form.start_key != Some(key) {
            form.start_manual = false;
        }
        if !form.start_manual {
            if (1..=UNIVERSE_CHANNELS).contains(&footprint) {
                // A full universe moves the proposal on to the next ones.
                for _ in 0..16 {
                    let a = &form.address;
                    match patch::next_free_channel(objects, output, a.net, a.subnet, a.universe, footprint) {
                        Some(ch) => {
                            form.address.start_channel = ch;
                            break;
                        }
                        None => match patch::universe_after(a) {
                            Some(next) => form.address = next,
                            None => break,
                        },
                    }
                }
            }
            let a = &form.address;
            form.start_key = Some((output, a.net, a.subnet, a.universe, footprint));
        }

        egui::Grid::new("add_fixtures_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Type");
            egui::ComboBox::from_id_salt("add_type")
                .selected_text(match form.kind {
                    TypeChoice::Template(_) => candidate.name.as_str(),
                    TypeChoice::Preset(i) => presets[i].name,
                })
                .show_ui(ui, |ui| {
                    for f in &fixtures.fixtures {
                        ui.selectable_value(&mut form.kind, TypeChoice::Template(f.id), &f.name);
                    }
                    if !fixtures.fixtures.is_empty() {
                        ui.separator();
                    }
                    ui.colored_label(theme::TEXT_DIM, "Built-in");
                    for (i, p) in presets.iter().enumerate() {
                        ui.selectable_value(&mut form.kind, TypeChoice::Preset(i), p.name)
                            .on_hover_text(p.description);
                    }
                });
            ui.end_row();

            if let TypeChoice::Preset(i) = form.kind
                && presets[i].needs_pixels
            {
                ui.label("Pixels");
                ui.add(egui::DragValue::new(&mut form.pixels).range(1..=UNIVERSE_CHANNELS as i32));
                ui.end_row();
                ui.label("Layout");
                egui::ComboBox::from_id_salt("add_layout")
                    .selected_text(layouts[form.layout].0)
                    .show_ui(ui, |ui| {
                        for (n, (label, _)) in layouts.iter().enumerate() {
                            ui.selectable_value(&mut form.layout, n, *label);
                        }
                    });
                ui.end_row();
            }

            ui.label("Count");
            ui.add(egui::DragValue::new(&mut form.count).range(1..=512));
            ui.end_row();

            ui.label("Output");
            let shown = interface_names.iter().find(|(id, _)| *id == output).map_or("(none)", |(_, n)| n.as_str());
            egui::ComboBox::from_id_salt("add_output")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut form.output, Some(0), "(none)");
                    for (iid, iname) in interface_names {
                        ui.selectable_value(&mut form.output, Some(*iid), iname);
                    }
                });
            ui.end_row();

            ui.label("Address");
            let a = &mut form.address;
            setup_ui::dmx_address(ui, &mut a.net, &mut a.subnet, &mut a.universe);
            ui.end_row();

            ui.label("Start channel");
            let mut start = i32::from(form.address.start_channel);
            if ui.add(egui::DragValue::new(&mut start).range(1..=UNIVERSE_CHANNELS as i32)).changed() {
                form.address.start_channel = start as u16;
                form.start_manual = true;
            }
            ui.end_row();

            ui.label("Gap");
            ui.add(egui::DragValue::new(&mut form.gap).range(0..=64));
            ui.end_row();

            ui.label("Add to group");
            ui.horizontal(|ui| {
                let shown = match form.group {
                    GroupChoice::NoGroup => "(none)",
                    GroupChoice::New => "New group",
                    GroupChoice::Existing(id) => groups.groups.iter().find(|g| g.id == id).map_or(setup_ui::MISSING, |g| g.name.as_str()),
                };
                egui::ComboBox::from_id_salt("add_group")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut form.group, GroupChoice::NoGroup, "(none)");
                        for g in &groups.groups {
                            ui.selectable_value(&mut form.group, GroupChoice::Existing(g.id), &g.name);
                        }
                        ui.selectable_value(&mut form.group, GroupChoice::New, "New group");
                    });
                if form.group == GroupChoice::New {
                    ui.add(
                        egui::TextEdit::singleline(&mut form.new_group_name)
                            .id_salt("add_group_name")
                            .hint_text(format!("{} group", candidate.name))
                            .desired_width(140.0),
                    );
                }
            });
            ui.end_row();
        });

        if interface_ids.is_empty() {
            ui.colored_label(
                theme::SEM_WARNING,
                "There is no DMX output yet. Nothing will light until you add one on the DMX outputs page.",
            );
        }

        let count = form.count.max(1) as usize;
        let placed = patch::place_sequence(&form.address, footprint, form.gap.max(0) as usize, count);
        let mut can_add = false;
        if footprint == 0 {
            ui.colored_label(theme::SEM_WARNING, format!("{} has no channels, there is nothing to patch.", candidate.name));
        } else if footprint > UNIVERSE_CHANNELS {
            ui.colored_label(
                theme::SEM_WARNING,
                format!(
                    "{} takes {} channels and a universe has {}: it would be cut off. Make it smaller or split it over several fixtures.",
                    candidate.name, footprint, UNIVERSE_CHANNELS
                ),
            );
        } else if placed.len() < count {
            ui.colored_label(theme::SEM_WARNING, "There are not enough universes left for that many.");
        } else if let (Some(first), Some(last)) = (placed.first(), placed.last()) {
            can_add = true;
            let universes = 1 + placed.windows(2).filter(|w| universe_of(&w[0]) != universe_of(&w[1])).count();
            ui.colored_label(
                theme::TEXT_DIM,
                format!(
                    "{} x {}, {} channels each: from {} ch {} to {} ch {}, {} universe{}.",
                    count, candidate.name, footprint,
                    address_text(first), first.start_channel,
                    address_text(last), usize::from(last.start_channel) + footprint - 1,
                    universes, if universes == 1 { "" } else { "s" },
                ),
            );
        }

        let preview: Vec<Ghost> = if can_add {
            let key = |a: &DmxAddress| UniverseKey { interface_id: output, net: a.net, subnet: a.subnet, universe: a.universe };
            placed.iter().map(|a| Ghost { key: key(a), first: usize::from(a.start_channel), len: footprint }).collect()
        } else {
            Vec::new()
        };
        // The map above was drawn before this frame's form was known.
        if form.preview != preview {
            form.preview = preview;
            ui.ctx().request_repaint();
        }

        let add = ui.add_enabled_ui(can_add, |ui| setup_ui::add_button(ui, "Add fixtures")).inner;
        if add {
            let template_id = match form.kind {
                TypeChoice::Template(id) => id,
                TypeChoice::Preset(_) => fixtures.add(candidate.clone()),
            };
            let Some(template) = fixtures.fixtures.iter().find(|f| f.id == template_id) else { return };
            let mut new_ids = Vec::with_capacity(placed.len());
            for at in placed {
                let id = self.next_id;
                self.next_id += 1;
                let mut obj = Object::new(id, format!("{} #{}", template.name, id), template, at);
                obj.interface_id = output;
                self.objects.push(obj);
                new_ids.push(id);
            }
            match form.group {
                GroupChoice::NoGroup => {}
                GroupChoice::Existing(id) => groups.add_members(id, &new_ids),
                GroupChoice::New => {
                    let typed = form.new_group_name.trim();
                    let name = if typed.is_empty() { format!("{} group", template.name) } else { typed.to_string() };
                    groups.add_group_with(&name, &new_ids);
                    form.new_group_name.clear();
                }
            }
            // The type now points at the template the preset made, so the
            // next add reuses it.
            form.kind = TypeChoice::Template(template_id);
            form.last_output = Some(output);
            form.start_key = None;
            form.start_manual = false;
            self.needs_sync = true;
        }
    }
}

/// What a row's Ch cell says when its object collides with others or runs
/// past the universe.
fn conflict_text(conflict: &Conflict, objects: &[Object]) -> String {
    let mut lines: Vec<String> = conflict.overlaps.iter()
        .map(|o| {
            let name = objects.iter().find(|x| x.id == o.id).map_or(setup_ui::MISSING, |x| x.name.as_str());
            format!("Overlaps {} (ch {}-{})", name, o.first, o.last)
        })
        .collect();
    if conflict.truncated > 0 {
        lines.push(format!(
            "Runs past channel {}: the last {} channel{} not sent",
            UNIVERSE_CHANNELS,
            conflict.truncated,
            if conflict.truncated == 1 { " is" } else { "s are" },
        ));
    }
    lines.join("\n")
}

/// The line above the table: how many fixtures collide, how many are cut off.
fn conflict_summary(conflicts: &HashMap<u32, Conflict>) -> Option<String> {
    let noun = |n: usize| if n == 1 { "fixture" } else { "fixtures" };
    let overlapping = conflicts.values().filter(|c| !c.overlaps.is_empty()).count();
    let cut = conflicts.values().filter(|c| c.truncated > 0).count();
    let mut parts = Vec::new();
    if overlapping > 0 {
        parts.push(format!("{} {} overlap", overlapping, noun(overlapping)));
    }
    if cut > 0 {
        parts.push(format!("{} {} run past channel {}", cut, noun(cut), UNIVERSE_CHANNELS));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Text of the widgets in this ui in the danger colour.
fn danger_text(ui: &mut Ui) {
    let visuals = ui.visuals_mut();
    visuals.override_text_color = Some(theme::SEM_DANGER);
    for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
        state.fg_stroke.color = theme::SEM_DANGER;
    }
}

fn universe_of(a: &DmxAddress) -> (u8, u8, u8) {
    (a.net, a.subnet, a.universe)
}

fn address_text(a: &DmxAddress) -> String {
    format!("{}.{}.{}", a.net, a.subnet, a.universe)
}

/// "Group N" for the first N that no group has as its name.
fn unused_group_name(groups: &[Group]) -> String {
    (groups.len() + 1..)
        .map(|n| format!("Group {n}"))
        .find(|name| !groups.iter().any(|g| &g.name == name))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::channel::{Channel, ColorMode};

    fn template() -> Fixture {
        let mut f = Fixture::new(1, "Par");
        f.add_channel(Channel::color("Color", ColorMode::rgb()));
        f
    }

    #[test]
    fn duplicate_is_patched_behind_the_original() {
        let f = template();
        let obj = Object::new(4, "Par #4", &f, DmxAddress { start_channel: 10, ..Default::default() });
        let mut m = ObjectManager::from_objects(vec![obj]);
        m.duplicate(4);
        assert_eq!(m.objects[1].id, 5);
        assert_eq!(m.objects[1].name, "Par #4 copy");
        assert_eq!(m.objects[1].address.start_channel, 13);
        assert!(m.needs_sync);
    }

    #[test]
    fn duplicate_stays_put_when_the_universe_is_full() {
        let f = template();
        let obj = Object::new(1, "Par", &f, DmxAddress { start_channel: 511, ..Default::default() });
        let mut m = ObjectManager::from_objects(vec![obj]);
        m.duplicate(1);
        assert_eq!(m.objects[1].address.start_channel, 511);
    }

    #[test]
    fn a_new_group_is_named_with_the_first_free_number() {
        let groups = vec![Group::new(1, "Group 2"), Group::new(2, "Shelf")];
        assert_eq!(unused_group_name(&groups), "Group 3");
        assert_eq!(unused_group_name(&[]), "Group 1");
        let groups = vec![Group::new(1, "Group 2")];
        assert_eq!(unused_group_name(&groups), "Group 3");
    }

    #[test]
    fn the_selection_is_in_table_order() {
        let f = template();
        let objs = (1..=3).map(|i| Object::new(i, format!("o{i}"), &f, DmxAddress::default())).collect();
        let mut m = ObjectManager::from_objects(objs);
        m.selected = vec![3, 1];
        assert_eq!(m.selected(), [3, 1]);
        assert_eq!(m.selected_in_order(), [1, 3]);
    }
}
