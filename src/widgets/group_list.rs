use egui::{self, Ui};
use egui_phosphor::regular as icon;

use crate::objects::fixture::Fixture;
use crate::objects::group::Group;
use crate::objects::object::Object;
use crate::theme;
use crate::dmx_io::SharedDmxState;
use crate::widgets::group_space::{self as space, IdentifyAsk};
use crate::widgets::identify::Identify;
use crate::widgets::setup_ui::{self, ItemHeader, Move};

/// Manages groups of objects.
pub struct GroupManager {
    pub groups: Vec<Group>,
    next_id: u32,
    pub needs_refresh: bool,
}

/// More members than this and the list starts collapsed: the picture is where
/// a big group is worked on.
const LONG_LIST: usize = 8;

/// One line per member: name (a click selects it in the picture), order
/// arrows, remove. Order places the fixtures that have no place of their own.
fn members_list(ui: &mut Ui, group: &mut Group, objects: &[Object]) -> bool {
    let mut changed = false;
    let n = group.object_ids.len();
    let selected = space::selected(ui, group.id);
    let mut remove = None;
    let mut mv: Option<(usize, Move)> = None;
    let mut pick = None;
    egui::CollapsingHeader::new(format!("Members ({n}), the order places fixtures that have no place of their own"))
        .id_salt(("members", group.id))
        .default_open(n <= LONG_LIST)
        .show(ui, |ui| {
            for (i, oid) in group.object_ids.iter().enumerate() {
                let name = objects.iter().find(|o| o.id == *oid).map_or(setup_ui::MISSING, |o| o.name.as_str());
                ui.horizontal(|ui| {
                    if let Some(m) = setup_ui::move_buttons(ui, i, n) {
                        mv = Some((i, m));
                    }
                    if ui.selectable_label(selected == Some(*oid), format!("{}. {}", i + 1, name)).clicked() {
                        pick = Some(*oid);
                    }
                    if setup_ui::delete_button(ui, "Remove from group") {
                        remove = Some(*oid);
                    }
                });
            }
        });
    if let Some(id) = pick {
        space::select(ui, group.id, Some(id));
    }
    if let Some((i, m)) = mv
        && setup_ui::apply_move(&mut group.object_ids, i, m)
    {
        changed = true;
    }
    if let Some(oid) = remove {
        group.object_ids.retain(|id| *id != oid);
        changed = true;
    }
    changed
}

/// Identify for the whole group: lights every member that is sent somewhere
/// while the button is held.
fn group_identify(ui: &mut Ui, group: &Group, objects: &[Object], blocked: Option<&str>, held: &mut Vec<u32>) {
    let sends = objects.iter().any(|o| group.object_ids.contains(&o.id) && o.interface_id != 0);
    let hover = if sends {
        format!("Identify: lights every fixture of the group while held{}", blocked.map_or(String::new(), |b| format!("\n{b}")))
    } else {
        "Identify needs a DMX output: no member of this group is sent anywhere".to_string()
    };
    if setup_ui::identify_button_captioned(ui, "Identify group", sends, &hover) {
        held.extend(group.object_ids.iter().copied());
    }
}

/// What the "Add members" panel remembers while it is open.
#[derive(Clone, Default)]
struct AddPanel {
    open: bool,
    filter: String,
    picked: Vec<u32>,
}

/// Objects whose name or template name contains `filter`, ignoring case.
fn matching<'a>(candidates: &'a [(u32, String, String)], filter: &str) -> Vec<&'a (u32, String, String)> {
    let f = filter.trim().to_lowercase();
    candidates
        .iter()
        .filter(|(_, name, template)| f.is_empty() || name.to_lowercase().contains(&f) || template.to_lowercase().contains(&f))
        .collect()
}

/// A panel to put many objects into the group at once: filter, tick, Add.
fn add_members(ui: &mut Ui, group: &mut Group, objects: &[Object], fixtures: &[Fixture]) -> bool {
    let state_id = ui.id().with(("add_members", group.id));
    let mut st: AddPanel = ui.data(|d| d.get_temp(state_id)).unwrap_or_default();
    let candidates: Vec<(u32, String, String)> = objects
        .iter()
        .filter(|o| !group.object_ids.contains(&o.id))
        .map(|o| {
            let template = fixtures.iter().find(|f| f.id == o.fixture_id).map_or(String::new(), |f| f.name.clone());
            (o.id, o.name.clone(), template)
        })
        .collect();
    let mut changed = false;

    if !st.open {
        let button = ui.add_enabled(!candidates.is_empty(), egui::Button::new(format!("{} Add members...", icon::PLUS)));
        if button.on_disabled_hover_text("Every fixture is in this group already").clicked() {
            st = AddPanel { open: true, ..Default::default() };
        }
    } else {
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label("Filter");
                ui.add(egui::TextEdit::singleline(&mut st.filter).desired_width(160.0).hint_text("name or type"));
                if ui.small_button("Close").clicked() {
                    st.open = false;
                }
            });
            let shown = matching(&candidates, &st.filter);
            ui.horizontal(|ui| {
                if ui.small_button("Select all shown").clicked() {
                    for (id, ..) in &shown {
                        if !st.picked.contains(id) {
                            st.picked.push(*id);
                        }
                    }
                }
                if ui.small_button("Select none").clicked() {
                    st.picked.clear();
                }
            });
            egui::ScrollArea::vertical().max_height(180.0).id_salt(("add_members_list", group.id)).show(ui, |ui| {
                for (id, name, template) in &shown {
                    let mut on = st.picked.contains(id);
                    let label = if template.is_empty() { name.clone() } else { format!("{name}  ({template})") };
                    if ui.checkbox(&mut on, label).changed() {
                        if on {
                            st.picked.push(*id);
                        } else {
                            st.picked.retain(|p| p != id);
                        }
                    }
                }
                if shown.is_empty() {
                    ui.colored_label(theme::TEXT_DIM, "Nothing matches.");
                }
            });
            // Ticks stay when the filter hides them, so Add takes all of them, in the order of the objects.
            let to_add: Vec<u32> = candidates.iter().map(|c| c.0).filter(|id| st.picked.contains(id)).collect();
            if ui.add_enabled(!to_add.is_empty(), egui::Button::new(format!("Add {}", to_add.len()))).clicked() {
                for id in &to_add {
                    group.object_ids.push(*id);
                }
                changed = true;
                st = AddPanel::default();
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(state_id, st));
    changed
}

impl GroupManager {
    pub fn new() -> Self {
        Self { groups: Vec::new(), next_id: 1, needs_refresh: false }
    }

    pub fn from_groups(groups: Vec<Group>) -> Self {
        let next_id = groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        Self { groups, next_id, needs_refresh: true }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        objects: &[Object],
        fixtures: &[Fixture],
        dmx: &SharedDmxState,
        identify: &mut Identify,
    ) {
        let blocked = Identify::blocked_by(dmx);
        let mut held: Vec<u32> = Vec::new();
        if self.groups.is_empty() {
            setup_ui::empty_state(ui, "No groups yet. Add one below.");
        }

        let open = setup_ui::open_by_default(self.groups.len());
        let mut remove_id = None;
        let mut duplicate_id = None;

        for group in &mut self.groups {
            let caps = group.capabilities(objects);
            let caps_str = caps.iter().map(|c| c.label()).collect::<Vec<_>>().join(", ");
            let name = if group.name.is_empty() { "(unnamed)" } else { group.name.as_str() };
            let title = format!("{} - {}", name, space::contents_summary(group, objects));
            let mut header = ItemHeader::new(&title, "Delete group");
            header.duplicate = Some("Duplicate group");
            let needs_refresh = &mut self.needs_refresh;
            let actions = setup_ui::item_header(ui, group.id, open, header, |ui| {
                if setup_ui::name_field(ui, &mut group.name) {
                    *needs_refresh = true;
                }

                if !caps_str.is_empty() {
                    setup_ui::info_row(ui, "Capabilities", &caps_str);
                }
                group_identify(ui, group, objects, blocked, &mut held);

                let mut changed = false;
                if !group.object_ids.is_empty() {
                    ui.add_space(4.0);
                    ui.colored_label(
                        theme::TEXT_DIM,
                        "Space: drag strips and fixtures to place them. Effects measure distances here.",
                    );
                    changed |= space::show(ui, group, objects, &mut IdentifyAsk { blocked, held: &mut held });
                    changed |= space::actions(ui, group, objects);
                }

                ui.add_space(4.0);
                changed |= members_list(ui, group, objects);
                changed |= add_members(ui, group, objects, fixtures);
                changed |= space::prune_layout(group, objects);
                if changed {
                    *needs_refresh = true;
                }
                ui.add_space(4.0);
            });
            if actions.delete {
                remove_id = Some(group.id);
            }
            if actions.duplicate {
                duplicate_id = Some(group.id);
            }
        }

        if !held.is_empty() {
            identify.hold(dmx, objects, &held);
        }

        if let Some(id) = remove_id {
            self.groups.retain(|g| g.id != id);
            self.needs_refresh = true;
        }
        if let Some(id) = duplicate_id {
            self.duplicate(id);
        }

        ui.separator();
        if setup_ui::add_button(ui, "Add group") {
            let id = self.next_id;
            self.next_id += 1;
            self.groups.push(Group::new(id, format!("Group {}", id)));
            self.needs_refresh = true;
        }
    }

    /// A copy right after the original, with a fresh id.
    fn duplicate(&mut self, id: u32) {
        let Some(pos) = self.groups.iter().position(|g| g.id == id) else { return };
        let mut copy = self.groups[pos].clone();
        copy.id = self.next_id;
        self.next_id += 1;
        copy.name = setup_ui::copy_name(&copy.name);
        self.groups.insert(pos + 1, copy);
        self.needs_refresh = true;
    }
}


impl GroupManager {
    /// Appends objects to a group, skipping those already in it.
    pub fn add_members(&mut self, group_id: u32, ids: &[u32]) {
        let Some(group) = self.groups.iter_mut().find(|g| g.id == group_id) else { return };
        let before = group.object_ids.len();
        for id in ids {
            if !group.object_ids.contains(id) {
                group.object_ids.push(*id);
            }
        }
        if group.object_ids.len() != before {
            self.needs_refresh = true;
        }
    }

    /// Makes a group holding `ids`, in that order, and returns its id.
    pub fn add_group_with(&mut self, name: &str, ids: &[u32]) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let mut group = Group::new(id, name);
        group.object_ids = ids.to_vec();
        self.groups.push(group);
        self.needs_refresh = true;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_add_filter_looks_at_name_and_template_in_any_case() {
        let c = vec![(1, "Left Par".to_string(), "RGB Par".to_string()), (2, "Back".to_string(), "Strip".to_string())];
        assert_eq!(matching(&c, "").len(), 2);
        assert_eq!(matching(&c, " left ").len(), 1);
        assert_eq!(matching(&c, "strip")[0].0, 2);
        assert!(matching(&c, "zzz").is_empty());
    }

    #[test]
    fn duplicate_keeps_members_and_asks_for_a_refresh() {
        let mut g = Group::new(3, "Shelf");
        g.object_ids = vec![1, 2];
        let mut m = GroupManager::from_groups(vec![g]);
        m.needs_refresh = false;
        m.duplicate(3);
        assert_eq!(m.groups.len(), 2);
        assert_eq!(m.groups[1].id, 4);
        assert_eq!(m.groups[1].name, "Shelf copy");
        assert_eq!(m.groups[1].object_ids, vec![1, 2]);
        assert!(m.needs_refresh);
    }
}

#[cfg(test)]
mod add_members_tests {
    use super::*;

    #[test]
    fn members_are_appended_once_and_a_new_group_gets_a_fresh_id() {
        let mut g = Group::new(3, "Shelf");
        g.object_ids = vec![1];
        let mut m = GroupManager::from_groups(vec![g]);
        m.needs_refresh = false;
        m.add_members(3, &[1, 2, 3]);
        assert_eq!(m.groups[0].object_ids, vec![1, 2, 3]);
        assert!(m.needs_refresh);
        m.needs_refresh = false;
        m.add_members(3, &[2]);
        assert!(!m.needs_refresh);
        let id = m.add_group_with("New", &[7, 8]);
        assert_eq!(id, 4);
        assert_eq!(m.groups[1].object_ids, vec![7, 8]);
        assert!(m.needs_refresh);
    }
}
