//! The Effect Stack node: the list of effects and other stacks linked to one
//! name, their order and blending, and a live picture of the result.
//!
//! The effects themselves are separate nodes that pick this stack in their
//! inspector, and a stack picks the stack it is sent to the same way. The
//! graph tells the stack every frame which nodes point at it
//! (`set_stack_members`); the stack keeps their order and per-layer settings.
//! A stack that is sent nowhere is a root and writes to its groups.


use egui::{self, Color32, Rect, Sense, Ui, Vec2};

use crate::color::BlendMode;
use crate::engine::effects::Geometry;
use crate::engine::effects::hub::StackOutput;
use crate::engine::effects::stack::{LayerConfig, PreviewStrip, StackConfig, StackDisplay, StackMode};
use crate::engine::types::*;
use crate::theme;
use crate::widgets::setup_ui;
use crate::widgets::nodes::node::{Detail, LinkJump, LinkedNode, NodeWidget, StackMember, node_identity};
use crate::widgets::group_context::SharedGroupContext;
use crate::widgets::nodes::output::effect::SharedStackNames;
use crate::widgets::nodes::types::UiPortDef;

const BLEND_MODES: &[(&str, BlendMode)] = &[
    ("Override", BlendMode::Override),
    ("Add", BlendMode::Add),
    ("Max", BlendMode::Max),
    ("Min", BlendMode::Min),
    ("Multiply", BlendMode::Multiply),
];

fn blend_label(b: BlendMode) -> &'static str {
    BLEND_MODES.iter().find(|(_, bb)| *bb == b).map(|(s, _)| *s).unwrap_or("?")
}

fn blend_combo(ui: &mut Ui, id: impl std::hash::Hash, blend: &mut BlendMode) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(blend_label(*blend)).show_ui(ui, |ui| {
        for (label, bm) in BLEND_MODES {
            if ui.selectable_label(*blend == *bm, *label).clicked() {
                *blend = *bm;
                changed = true;
            }
        }
    });
    changed
}

/// What the engine last reported, copied out so the lock is not held while drawing.
struct StackDisplaySnapshot {
    pixels: usize,
    preview: Vec<PreviewStrip>,
    rows: usize,
    levels: Vec<(u64, f32)>,
    scenes: Option<(Vec<(u64, f32)>, usize)>,
}

/// A row of the layer list and of the header, unzoomed.
const LINE: f32 = 24.0;
/// The splitter between the picture and the list, unzoomed.
const HANDLE_H: f32 = 6.0;

/// The least the picture is given, unzoomed: its rows at the old fixed size
/// (nothing when there is no picture to show on the canvas), and on a surface
/// never less than a strip to see.
fn picture_min(empty: bool, rows: usize, on_surface: bool) -> f32 {
    let rows_h = if empty { 0.0 } else { rows as f32 * 8.0 + 8.0 };
    if on_surface { rows_h.max(24.0) } else { rows_h }
}

/// The most the list can be given when the picture keeps `min_preview`.
fn max_list(total: f32, min_preview: f32, handle_h: f32) -> f32 {
    (total - handle_h - min_preview).max(0.0)
}

/// How the room of a stack's body is cut.
#[derive(Debug, PartialEq)]
struct SplitLayout {
    preview: Rect,
    /// The strip to grab. With no list it lies over the bottom of the
    /// picture, so that the picture can have all the room.
    handle: Option<Rect>,
    list: Option<Rect>,
}

/// The picture on top, then the handle, then the list, in `area`. `want_list`
/// is the height asked for; it is cut to what leaves the picture its minimum,
/// and a list that gets less than one `row` is not drawn at all. All in the
/// same (zoomed) pixels. A `handle_h` of 0 means no splitter.
fn split_layout(area: Rect, want_list: f32, min_preview: f32, row: f32, handle_h: f32) -> SplitLayout {
    let list_h = want_list.min(max_list(area.height(), min_preview, handle_h));
    if list_h < row || list_h <= 0.0 {
        let handle = (handle_h > 0.0 && area.height() > 2.0 * handle_h)
            .then(|| Rect::from_min_max(egui::pos2(area.min.x, area.max.y - handle_h), area.max));
        return SplitLayout { preview: area, handle, list: None };
    }
    let list = Rect::from_min_max(egui::pos2(area.min.x, area.max.y - list_h), area.max);
    let handle_bottom = list.min.y;
    let handle = (handle_h > 0.0).then(|| Rect::from_min_max(egui::pos2(area.min.x, handle_bottom - handle_h), egui::pos2(area.max.x, handle_bottom)));
    let preview = Rect::from_min_max(area.min, egui::pos2(area.max.x, handle_bottom - handle_h));
    SplitLayout { preview, handle, list: Some(list) }
}

pub struct EffectStackWidget {
    id: NodeId,
    shared: SharedState,
    group_ctx: SharedGroupContext,
    /// The stacks in the graph, for the "send to" list.
    names: SharedStackNames,
    config: StackConfig,
    members: Vec<StackMember>,
    /// Other roots that write to the same groups.
    conflicts: Vec<String>,
    /// The layer whose stack-level settings the inspector shows.
    selected: Option<u64>,
    /// Set when the user renames the stack, for the graph to retarget effects.
    renamed_from: Option<String>,
    links: LinkJump,
    /// Drawn in a Desk item or a front-panel cell (`NodeWidget::set_surface`).
    on_surface: bool,
}

/// What typing a name for a stack comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameVerdict {
    /// Nothing to do: empty, or the name it has.
    Same,
    Taken,
    New,
}

fn name_verdict(typed: &str, current: &str, all: &[String]) -> NameVerdict {
    let typed = typed.trim();
    if typed.is_empty() || typed == current {
        NameVerdict::Same
    } else if all.iter().any(|n| n == typed) {
        NameVerdict::Taken
    } else {
        NameVerdict::New
    }
}

impl EffectStackWidget {
    pub fn new(id: NodeId, shared: SharedState, group_ctx: SharedGroupContext, names: SharedStackNames) -> Self {
        let name = if id.0 == 0 { "Stack".to_string() } else { format!("Stack {}", id.0) };
        Self {
            id,
            shared,
            group_ctx,
            names,
            config: StackConfig { name, ..Default::default() },
            members: Vec::new(),
            conflicts: Vec::new(),
            selected: None,
            renamed_from: None,
            links: LinkJump::default(),
            on_surface: false,
        }
    }

    #[cfg(test)]
    pub fn config(&self) -> &StackConfig {
        &self.config
    }

    #[cfg(test)]
    pub fn conflicts(&self) -> &[String] {
        &self.conflicts
    }

    /// Rename as the inspector does, so the graph can move what is linked to it.
    pub fn rename(&mut self, name: &str) {
        self.renamed_from.get_or_insert_with(|| self.config.name.clone());
        self.config.name = name.to_string();
        self.push_config();
    }

    /// Restore a saved configuration and send it to the engine.
    pub fn set_config(&mut self, config: StackConfig) {
        self.config = config;
        self.refresh_targets();
        self.push_config();
    }

    fn push_config(&self) {
        if let Ok(value) = serde_json::to_value(&self.config) {
            self.shared.lock().pending_config = Some(value);
        }
    }

    /// Work out what the selected groups are made of: LED strips with their
    /// layout, and single fixtures spread evenly along the axis by their
    /// order in the group. True when that differs from what the engine has.
    fn refresh_targets(&mut self) -> bool {
        let ctx = self.group_ctx.lock();
        let mut names = Vec::new();
        let mut targets = Vec::new();
        for gid in &self.config.group_ids {
            let Some(group) = ctx.groups.iter().find(|g| g.id == *gid) else { continue };
            names.push(group.name.clone());

            targets.extend(Geometry::target_specs(group, &ctx.objects));
        }
        drop(ctx);
        let changed = targets != self.config.targets || names != self.config.group_names;
        self.config.targets = targets;
        self.config.group_names = names;
        changed
    }

    /// All stacks as a tree, this one marked, so it is clear where the picture
    /// goes: down the tree to a root, which writes to the groups.
    fn show_tree(&self, ui: &mut Ui) {
        let tree = self.names.lock().tree();
        if tree.len() < 2 {
            return;
        }
        ui.add_space(2.0);
        egui::CollapsingHeader::new("Stack tree").id_salt(("stack_tree", self.id.0)).default_open(true).show(ui, |ui| {
            for (depth, name) in &tree {
                let here = *name == self.config.name;
                let text = format!("{}{}{}", "    ".repeat(*depth), if *depth > 0 { "\u{2514} " } else { "" }, name);
                let text = egui::RichText::new(text);
                ui.label(if here { text.strong().color(theme::SEM_PRIMARY) } else { text.color(theme::TEXT_MUTED) });
            }
        });
    }

    fn label_of(&self, node_id: u64) -> String {
        self.members
            .iter()
            .find(|m| m.node_id.0 == node_id)
            .map(|m| m.label.clone())
            .unwrap_or_else(|| "(missing)".into())
    }

    fn is_root(&self) -> bool {
        self.config.parent.is_empty()
    }

    fn set_parent(&mut self, parent: &str) {
        self.config.parent = parent.to_string();
        self.push_config();
    }

    /// The node type of a layer, when its label does not already say it
    /// (the user named it).
    fn type_beside(&self, node_id: u64) -> Option<&'static str> {
        self.members.iter().find(|m| m.node_id.0 == node_id).filter(|m| m.label != m.type_name).map(|m| m.type_name)
    }

    fn kind_of(&self, node_id: u64) -> &'static str {
        self.members.iter().find(|m| m.node_id.0 == node_id).map(|m| m.kind).unwrap_or("")
    }

    /// The stack's picture, laid out like the group: one line per row, each
    /// strip placed on the group's axis so a strip that starts at the centre
    /// grows outwards from there. The rows share the height of `rect` in the
    /// proportion 3 (a row) to 1 (the gap), so the picture fills what it gets.
    fn draw_preview(ui: &Ui, rect: Rect, preview: &[PreviewStrip], rows: usize, zoom: f32) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0 * zoom, theme::BG_DEEP);
        let unit = rect.height() / (rows.max(1) as f32 * 4.0 + 1.0);
        let (row_h, gap) = (3.0 * unit, unit);
        let inner = rect.shrink2(Vec2::new(2.0 * zoom, 0.0));
        for strip in preview {
            let y = rect.min.y + gap + strip.row as f32 * (row_h + gap);
            let n = strip.colors.len() as f32;
            let at = |f: f32| inner.min.x + (strip.start + (strip.end - strip.start) * f) * inner.width();
            for (i, c) in strip.colors.iter().enumerate() {
                let (x0, x1) = (at(i as f32 / n), at((i as f32 + 1.0) / n));
                let (lo, hi) = (x0.min(x1), x0.max(x1));
                // A fixture is a single cell with no span; keep it visible.
                let hi = hi.max(lo + 4.0 * zoom);
                painter.rect_filled(
                    Rect::from_min_max(egui::pos2(lo, y), egui::pos2(hi + 0.5, y + row_h)),
                    0.0,
                    Color32::from_rgb(c[0], c[1], c[2]),
                );
            }
        }
    }

    /// Whether the picture is empty and how many rows it has.
    fn picture_rows(&self) -> (bool, usize) {
        self.display().map(|d| (d.preview.is_empty(), d.rows)).unwrap_or((true, 0))
    }

    fn display(&self) -> Option<StackDisplaySnapshot> {
        let shared = self.shared.lock();
        shared.display.as_ref().and_then(|d| d.downcast_ref::<StackDisplay>()).map(|d| StackDisplaySnapshot {
            pixels: d.pixels,
            preview: d.preview.clone(),
            rows: d.rows,
            levels: d.levels.clone(),
            scenes: d.scenes.clone(),
        })
    }
}

impl NodeWidget for EffectStackWidget {
    fn shows_on_surfaces(&self) -> bool { true }
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        if let Some(data) = data
            && let Ok(config) = serde_json::from_value::<StackConfig>(data.clone())
        {
            self.set_config(config);
        }
    }

    node_identity!("Effect Stack");
    fn title(&self) -> &str { &self.config.name }
    fn description(&self) -> &'static str {
        "Blends the effects and stacks sent to it, bottom to top. A stack that is sent to no other stack writes the result to its groups; the others blend into the stack they are sent to. Its White setting is the level of fixtures set to a separate white, and only a stack that writes to groups uses it."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        vec![
            UiPortDef::from_def(&PortDef::new("amount", PortType::Untyped)),
            UiPortDef::from_def(&PortDef::new("scene", PortType::Untyped)),
            UiPortDef::from_def(&PortDef::new("fade", PortType::Phase)),
        ]
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> { vec![] }

    fn min_width(&self) -> f32 { 200.0 }
    /// The header, the picture and the list as the user gave it room: with
    /// the list at its natural height that is one row per layer, so the node
    /// grows with them; pulled down to nothing it is the picture alone.
    fn min_content_height(&self) -> f32 {
        let (empty, rows) = self.picture_rows();
        let picture = picture_min(empty, rows, false);
        let list = if self.config.folded {
            LINE
        } else {
            let want = self.config.list_height.unwrap_or_else(|| self.config.layers.len().max(1) as f32 * LINE);
            if want < LINE { 0.0 } else { want + HANDLE_H }
        };
        let warning = if self.conflicts.is_empty() { 0.0 } else { LINE };
        LINE + warning + picture + list
    }
    /// A wide cell with room for the picture's rows and the splitter; the
    /// list is not part of it, since on a surface it starts hidden.
    fn surface_size(&self) -> Vec2 {
        let (empty, rows) = self.picture_rows();
        let l = self.layout();
        let picture = picture_min(empty, rows, true) + HANDLE_H;
        Vec2::new(240.0 + l.gutter_left + l.gutter_right, l.title_h + picture.max(56.0) + l.bottom_pad)
    }
    fn resizable(&self) -> bool { true }

    fn accent_color(&self) -> Option<Color32> {
        Some(theme::link_color(&self.config.name))
    }
    fn link_key(&self) -> Option<String> {
        Some(format!("stack:{}", self.config.name))
    }
    fn stack_name(&self) -> Option<String> {
        Some(self.config.name.clone())
    }
    fn linked_stack(&self) -> Option<String> {
        (!self.is_root()).then(|| self.config.parent.clone())
    }
    fn effect_kind(&self) -> &'static str { "Stack" }
    fn root_groups(&self) -> Vec<u32> {
        // A network root only borrows the groups' geometry; it writes to no fixture here.
        if self.is_root() && self.config.output == StackOutput::Fixtures { self.config.group_ids.clone() } else { Vec::new() }
    }
    fn set_stack_conflicts(&mut self, others: Vec<String>) {
        self.conflicts = others;
    }
    fn break_stack_link(&mut self) {
        self.set_parent("");
    }
    fn rename_linked_stack(&mut self, from: &str, to: &str) {
        if self.config.parent == from {
            self.set_parent(to);
        }
    }

    fn take_stack_rename(&mut self) -> Option<(String, String)> {
        self.renamed_from.take().map(|from| (from, self.config.name.clone()))
    }

    fn set_link_peers(&mut self, peers: Vec<LinkedNode>) { self.links.set_peers(peers); }
    fn take_jump(&mut self) -> Option<NodeId> { self.links.take() }

    fn set_stack_members(&mut self, members: Vec<StackMember>) {
        let mut changed = self.refresh_targets();
        // Keep the order of effects already listed, drop the ones that left,
        // and put new ones on top.
        let before = self.config.layers.clone();
        self.config.layers.retain(|l| members.iter().any(|m| m.node_id.0 == l.node_id));
        for m in members.iter().rev() {
            if !self.config.layers.iter().any(|l| l.node_id == m.node_id.0) {
                self.config.layers.insert(0, LayerConfig::new(m.node_id.0));
            }
        }
        changed |= before != self.config.layers;
        self.members = members;
        if changed {
            self.push_config();
        }
    }

    fn set_surface(&mut self, on: bool) { self.on_surface = on; }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        let detail = Detail::of(zoom);
        let StackDisplaySnapshot { pixels, preview, rows, levels, scenes } =
            self.display().unwrap_or(StackDisplaySnapshot { pixels: 0, preview: Vec::new(), rows: 1, levels: Vec::new(), scenes: None });
        let scenes_mode = self.config.mode == StackMode::Scenes;
        let on_surface = self.on_surface;
        let mut changed = false;

        // Far away only the picture is left: the header, the warnings and the
        // layer list are text and small buttons. On a surface the picture is
        // the point and the cell's own title says whose it is.
        let headed = detail >= Detail::Reduced && !on_surface;
        if headed {
            ui.horizontal(|ui| {
                let icon = if self.config.folded { egui_phosphor::regular::CARET_RIGHT } else { egui_phosphor::regular::CARET_DOWN };
                if ui.small_button(icon).on_hover_text("Fold or unfold the layer list").clicked() {
                    self.config.folded = !self.config.folded;
                    changed = true;
                }
                if self.is_root() {
                    if self.config.group_ids.is_empty() {
                        ui.colored_label(theme::SEM_WARNING, "no group");
                    } else {
                        let sends = if self.config.output == StackOutput::Network { format!("{} to network  ·  ", egui_phosphor::regular::BROADCAST) } else { String::new() };
                        ui.colored_label(theme::TEXT_DIM, format!("{sends}{}  ·  {} px", self.config.group_names.join(", "), pixels));
                    }
                } else if self.names.lock().names.contains(&self.config.parent) {
                    ui.colored_label(theme::TEXT_DIM, format!("{} {}", egui_phosphor::regular::ARROW_BEND_DOWN_RIGHT, self.config.parent));
                } else {
                    ui.colored_label(theme::SEM_WARNING, format!("{} (not found)", self.config.parent));
                }
            });
            if !self.conflicts.is_empty() {
                ui.colored_label(
                    theme::SEM_DANGER,
                    format!("{} also writes to this group", self.conflicts.join(", ")),
                );
            }
        }

        // The rest of the node is cut by hand between the picture, the
        // splitter and the list, not left to the spacing between widgets.
        let area = ui.available_rect_before_wrap();
        if area.width() <= 0.0 || area.height() <= 0.0 {
            if changed { self.push_config(); }
            return;
        }
        let listed = detail == Detail::Full;
        let folded = self.config.folded && !on_surface;
        let min_preview = picture_min(preview.is_empty(), rows, on_surface);
        let want_list = if !listed {
            0.0
        } else if folded {
            LINE
        } else if on_surface {
            self.config.surface_list_height.unwrap_or(0.0)
        } else {
            self.config.list_height.unwrap_or_else(|| self.config.layers.len().max(1) as f32 * LINE)
        };
        let handle_h = if listed && !folded { HANDLE_H * zoom } else { 0.0 };
        let cut = split_layout(area, want_list * zoom, min_preview * zoom, LINE * zoom, handle_h);

        if !preview.is_empty() || on_surface {
            Self::draw_preview(ui, cut.preview, &preview, rows, zoom);
        }

        if let Some(handle) = cut.handle {
            let id = ui.id().with(("stack_split", self.id.0, on_surface));
            let resp = ui.interact(handle.expand2(Vec2::new(0.0, 2.0 * zoom)), id, Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::ResizeVertical)
                .on_hover_text("Drag to give the picture or the list more room. Double-click to reset.");
            let stored = if on_surface { &mut self.config.surface_list_height } else { &mut self.config.list_height };
            if resp.double_clicked() {
                *stored = None;
                changed = true;
            } else if resp.dragged()
                && let Some(pointer) = resp.interact_pointer_pos()
            {
                let room = max_list(area.height(), min_preview * zoom, handle_h);
                // By where the pointer is, not by its movement, so that a
                // limit reached does not leave the handle behind the pointer.
                let list = (area.bottom() - pointer.y - handle_h * 0.5).clamp(0.0, room);
                *stored = Some(list / zoom);
                changed = true;
            } else if resp.drag_stopped() && stored.is_some_and(|h| h < LINE) {
                *stored = Some(0.0);
                changed = true;
            }
            let lit = resp.hovered() || resp.dragged();
            let grip = Rect::from_center_size(handle.center(), Vec2::new(28.0 * zoom, 3.0 * zoom));
            ui.painter().rect_filled(grip, 1.5 * zoom, if lit { theme::TEXT } else { theme::TEXT_DIM });
        }

        if let Some(list_rect) = cut.list {
            if folded {
                ui.painter().text(
                    list_rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    format!("{} layers", self.config.layers.len()),
                    egui::TextStyle::Body.resolve(ui.style()),
                    theme::TEXT_DIM,
                );
            } else {
                let mut list_ui = ui.new_child(
                    egui::UiBuilder::new().max_rect(list_rect).layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                list_ui.set_clip_rect(list_rect.intersect(ui.clip_rect()));
                egui::ScrollArea::vertical()
                    .id_salt(("stack_list", self.id.0, on_surface))
                    .auto_shrink([false, false])
                    .show(&mut list_ui, |ui| {
            let layers = self.config.layers.clone();
            let mut moved: Option<(usize, usize)> = None;
            let mut mute_toggle: Option<usize> = None;
            let mut solo_toggle: Option<usize> = None;
            let mut select: Option<u64> = None;
            let mut grabbed: Option<u64> = None;

            if layers.is_empty() {
                ui.colored_label(theme::TEXT_DIM, "Nothing linked. Pick this stack in an effect's or a stack's inspector.");
            }
            for (i, layer) in layers.iter().enumerate() {
                let row_id = egui::Id::new(("stack_row", self.id.0, layer.node_id));
                let selected = self.selected == Some(layer.node_id);
                let level = levels.iter().find(|(n, _)| *n == layer.node_id).map(|(_, l)| *l).unwrap_or(0.0);
                // In scenes mode the bar shows how much of the scene is showing.
                let weight = scenes.as_ref().and_then(|(w, _)| w.iter().find(|(n, _)| *n == layer.node_id)).map(|(_, w)| *w);
                let asked = scenes.as_ref().is_some_and(|(_, target)| *target == i);

                // The whole row selects, not only the name. It has to be
                // asked for before the row's buttons are added so that they
                // stay on top of it, hence the rect of the last frame.
                let rect_id = row_id.with("rect");
                let row_click = ui.data(|d| d.get_temp::<egui::Rect>(rect_id))
                    .map(|rect| ui.interact(rect, row_id.with("select"), Sense::click()));
                if row_click.as_ref().is_some_and(|r| r.clicked()) {
                    select = Some(layer.node_id);
                }
                // By the pointer's place, not the row's own hover, which the
                // handle and the buttons on top of the row take away from it.
                let hovered = row_click.as_ref().is_some_and(|r| ui.rect_contains_pointer(r.rect));
                let background = ui.painter().add(egui::Shape::Noop);

                let (_, dropped) = ui.dnd_drop_zone::<usize, _>(egui::Frame::new(), |ui| {
                    let row = egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(2, 1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let handle = ui.dnd_drag_source(row_id, i, |ui| {
                                    let color = if selected { theme::SEM_PRIMARY } else { theme::TEXT_DIM };
                                    ui.label(egui::RichText::new(egui_phosphor::regular::DOTS_SIX_VERTICAL).color(color));
                                })
                                .response
                                .on_hover_text("Drag to reorder");
                                // Taking a layer by its handle selects it too
                                // (on the press, since a drag is never a click).
                                if handle.contains_pointer() && ui.input(|i| i.pointer.primary_pressed()) {
                                    grabbed = Some(layer.node_id);
                                }

                                let mute_text = if layer.muted { egui_phosphor::regular::EYE_SLASH } else { egui_phosphor::regular::EYE };
                                if ui.small_button(mute_text).on_hover_text("Mute").clicked() {
                                    mute_toggle = Some(i);
                                }
                                let solo_btn = egui::Button::new("S").fill(if layer.solo { theme::SEM_WARNING } else { theme::CLEAR });
                                if ui.add(solo_btn).on_hover_text("Solo").clicked() {
                                    solo_toggle = Some(i);
                                }

                                let color = if layer.muted {
                                    theme::TEXT_DIM
                                } else if asked {
                                    theme::SEM_PRIMARY
                                } else {
                                    theme::TEXT
                                };
                                let name = self.label_of(layer.node_id);
                                let name = if scenes_mode { format!("{}. {name}", i + 1) } else { name };
                                let name = if self.kind_of(layer.node_id) == "Stack" {
                                    format!("{} {name}", egui_phosphor::regular::STACK)
                                } else {
                                    name
                                };
                                // The row fills the node: activity and the jump stand
                                // at its right edge and the name takes what is between.
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    // Activity: lights up when the effect is drawing.
                                    let (r, p) = ui.allocate_painter(Vec2::new(18.0, 8.0), Sense::hover());
                                    p.rect_filled(r.rect, 1.0, theme::BG_DEEP);
                                    let mut bar = r.rect;
                                    bar.set_width(r.rect.width() * weight.unwrap_or(level).clamp(0.0, 1.0));
                                    p.rect_filled(bar, 1.0, theme::SEM_SUCCESS);
                                    if ui.small_button(egui_phosphor::regular::ARROW_SQUARE_OUT).on_hover_text("Go to this node").clicked() {
                                        self.links.request(NodeId(layer.node_id));
                                    }

                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        // One label, so that name and type are cut as one text.
                                        let font = egui::TextStyle::Body.resolve(ui.style());
                                        let mut text = egui::text::LayoutJob::default();
                                        text.append(&name, 0.0, egui::TextFormat::simple(font.clone(), color));
                                        if let Some(type_name) = self.type_beside(layer.node_id) {
                                            text.append(type_name, 6.0 * zoom, egui::TextFormat::simple(font, theme::TEXT_DIM));
                                        }
                                        let label = egui::Label::new(text)
                                            .sense(Sense::click())
                                            .truncate();
                                        if ui.add(label).clicked() {
                                            select = Some(layer.node_id);
                                        }
                                    });
                                });
                            });
                        });
                    let mut rect = row.response.rect;
                    rect.set_right(rect.right().max(ui.max_rect().right()));
                    ui.data_mut(|d| d.insert_temp(rect_id, rect));
                    if hovered {
                        ui.painter().set(background, egui::Shape::rect_filled(rect, 2.0 * zoom, theme::BG_HIGH));
                    }
                    // Drawn after the row, so that nothing in it covers the frame.
                    if selected {
                        ui.painter().rect_stroke(rect, 2.0 * zoom, egui::Stroke::new(1.5 * zoom, theme::SEM_PRIMARY), egui::StrokeKind::Inside);
                    }
                });
                if let Some(from) = dropped {
                    moved = Some((*from, i));
                }
            }

            if let Some((from, to)) = moved
                && from != to
                && from < self.config.layers.len()
                && to < self.config.layers.len()
            {
                let item = self.config.layers.remove(from);
                self.config.layers.insert(to, item);
                changed = true;
            }
            if let Some(i) = mute_toggle {
                self.config.layers[i].muted = !self.config.layers[i].muted;
                changed = true;
            }
            if let Some(i) = solo_toggle {
                self.config.layers[i].solo = !self.config.layers[i].solo;
                changed = true;
            }
            if let Some(n) = select.or(grabbed) {
                self.selected = Some(n);
            }
                    });
            }
        }
        ui.allocate_rect(area, Sense::hover());

        if changed {
            self.push_config();
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label("Name");
            // The name is what effects find the stack by, so it changes when
            // the typing is done, not with every letter: on the way to
            // "Shelf 2" the text is "Shelf", and were that another stack's
            // name this one would take over its effects.
            let buffer = ui.id().with(("stack_name", self.id.0));
            let pass = ui.ctx().cumulative_pass_nr();
            let mut text = ui
                .data(|d| d.get_temp::<(String, u64)>(buffer))
                // Left over from an edit that was never finished (another node got selected).
                .filter(|(_, drawn)| drawn + 1 >= pass)
                .map_or_else(|| self.config.name.clone(), |(text, _)| text);
            let response = ui.text_edit_singleline(&mut text);
            let verdict = name_verdict(&text, &self.config.name, &self.names.lock().names);
            if response.lost_focus() {
                ui.data_mut(|d| d.remove::<(String, u64)>(buffer));
                if verdict == NameVerdict::New {
                    self.rename(text.trim());
                }
            } else if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(buffer, (text, pass)));
            }
            if verdict == NameVerdict::Taken {
                ui.colored_label(theme::SEM_DANGER, "taken").on_hover_text("Another stack has this name. Effects find their stack by name, so every stack needs its own.");
            }
        });
        if setup_ui::choice_combo(ui, ("stack_mode", self.id.0), "Mode", &mut self.config.mode, &[
            (StackMode::Layers, "Layers", "Blend everything sent here, bottom to top"),
            (StackMode::Scenes, "Scenes", "Show one at a time; the scene input picks it (the first in the list is 0) and the fade input fades to it"),
        ]) {
            changed = true;
        }
        ui.horizontal(|ui| {
            ui.label("Send to");
            let choices = self.names.lock().parents_for(&self.config.name);
            let current = if self.is_root() { "(write to groups)".to_string() } else { self.config.parent.clone() };
            let mut picked: Option<String> = None;
            egui::ComboBox::from_id_salt(("stack_parent", self.id.0))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.is_root(), "(write to groups)").clicked() {
                        picked = Some(String::new());
                    }
                    for name in &choices {
                        if ui.selectable_label(&self.config.parent == name, name).clicked() {
                            picked = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = picked {
                self.config.parent = name;
                changed = true;
            }
        });

        self.show_tree(ui);

        if self.is_root() {
            if setup_ui::choice_combo(ui, ("stack_output", self.id.0), "Output", &mut self.config.output, &[
                (StackOutput::Fixtures, "Fixtures (this computer)", "Write the image to the fixtures of this computer's setup"),
                (StackOutput::Network, "Network", "Send the image to another LightBeat, where a Remote Layer shows it. Nothing is written to the fixtures here. Pick the host in View, Network."),
            ]) {
                changed = true;
            }
            if self.config.output == StackOutput::Network {
                ui.colored_label(
                    theme::TEXT_DIM,
                    "The groups below only give this stack the shape of the picture; both computers need the same setup and groups.",
                );
            }
            ui.horizontal(|ui| {
                ui.label("Blend");
                if blend_combo(ui, "stack_blend", &mut self.config.blend) {
                    changed = true;
                }
                ui.colored_label(theme::TEXT_DIM, "over other stacks on the same group");
            });
            if !self.conflicts.is_empty() {
                ui.colored_label(
                    theme::SEM_DANGER,
                    format!("{} also writes to the same group; they blend in the order they were made.", self.conflicts.join(", ")),
                );
            }

            ui.colored_label(
                theme::TEXT_DIM,
                "White (above) is the level of the white LEDs of fixtures set to \"Separate level\" in their fixture type.",
            );

            ui.add_space(4.0);
            setup_ui::section(ui, "Groups");
            let groups: Vec<(u32, String)> =
                self.group_ctx.lock().groups.iter().map(|g| (g.id, g.name.clone())).collect();
            for (gid, name) in &groups {
                let mut on = self.config.group_ids.contains(gid);
                if ui.checkbox(&mut on, name).changed() {
                    if on {
                        self.config.group_ids.push(*gid);
                    } else {
                        self.config.group_ids.retain(|id| id != gid);
                    }
                    self.refresh_targets();
                    changed = true;
                }
            }
        } else {
            ui.colored_label(theme::TEXT_DIM, format!("Writes to the groups of {}. Its White setting is ignored: the root's counts.", self.config.parent));
            self.links.show(ui, "Sent to");
        }

        ui.add_space(6.0);
        ui.separator();
        setup_ui::section(ui, "Selected layer");
        match self.selected.and_then(|n| self.config.layers.iter().position(|l| l.node_id == n)) {
            None => {
                ui.colored_label(theme::TEXT_DIM, "Click a layer on the stack node to edit its blend, opacity, mute and solo here.");
            }
            Some(i) => {
                let label = self.label_of(self.config.layers[i].node_id);
                let type_name = self.members.iter().find(|m| m.node_id.0 == self.config.layers[i].node_id).map(|m| m.type_name).unwrap_or("");
                if label == type_name {
                    ui.colored_label(theme::TEXT, label);
                } else {
                    ui.colored_label(theme::TEXT, format!("{label}  ({type_name})"));
                }
                if ui.button(format!("{} Go to it", egui_phosphor::regular::ARROW_SQUARE_OUT)).clicked() {
                    self.links.request(NodeId(self.config.layers[i].node_id));
                }
                let layer = &mut self.config.layers[i];
                ui.horizontal(|ui| {
                    ui.label("Blend");
                    if blend_combo(ui, ("layer_blend", i), &mut layer.blend) {
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Opacity");
                    if ui.add(egui::Slider::new(&mut layer.opacity, 0.0..=1.0).fixed_decimals(2)).changed() {
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut layer.muted, "Mute").changed();
                    changed |= ui.checkbox(&mut layer.solo, "Solo").changed();
                });
            }
        }

        if changed {
            self.push_config();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::group_context::new_shared_group_context;

    fn member(id: u64, label: &str) -> StackMember {
        StackMember { node_id: NodeId(id), label: label.into(), kind: "Burst", type_name: "Ripple Burst" }
    }

    fn stack() -> EffectStackWidget {
        EffectStackWidget::new(NodeId(7), new_shared_state(1, 0), new_shared_group_context(), crate::widgets::nodes::output::effect::new_shared_stack_names())
    }

    fn order(w: &EffectStackWidget) -> Vec<u64> {
        w.config().layers.iter().map(|l| l.node_id).collect()
    }

    #[test]
    fn new_effects_join_on_top_and_keep_the_order_of_the_old_ones() {
        let mut s = stack();
        s.set_stack_members(vec![member(1, "a"), member(2, "b")]);
        assert_eq!(order(&s), vec![1, 2]);

        // The user drags b above a.
        s.config.layers.swap(0, 1);
        s.set_stack_members(vec![member(1, "a"), member(2, "b"), member(3, "c")]);
        assert_eq!(order(&s), vec![3, 2, 1], "c arrives on top, b stays above a");

        s.set_stack_members(vec![member(3, "c"), member(1, "a")]);
        assert_eq!(order(&s), vec![3, 1], "b left the stack");
    }

    #[test]
    fn layer_settings_survive_membership_changes() {
        let mut s = stack();
        s.set_stack_members(vec![member(1, "a"), member(2, "b")]);
        s.config.layers[1].opacity = 0.25;
        s.config.layers[1].muted = true;
        s.set_stack_members(vec![member(1, "a"), member(2, "b"), member(3, "c")]);
        let b = s.config.layers.iter().find(|l| l.node_id == 2).unwrap();
        assert_eq!((b.opacity, b.muted), (0.25, true));
    }

    #[test]
    fn changes_reach_the_engine_but_a_quiet_frame_sends_nothing() {
        let mut s = stack();
        s.set_stack_members(vec![member(1, "a")]);
        assert!(s.shared.lock().pending_config.take().is_some());
        s.set_stack_members(vec![member(1, "a")]);
        assert!(s.shared.lock().pending_config.is_none());
    }

    #[test]
    fn a_typed_name_is_new_taken_or_nothing() {
        let all = ["Shelf".to_string(), "Floor".to_string()];
        assert_eq!(name_verdict("Floor", "Shelf", &all), NameVerdict::Taken);
        assert_eq!(name_verdict(" Wall ", "Shelf", &all), NameVerdict::New);
        assert_eq!(name_verdict("Shelf", "Shelf", &all), NameVerdict::Same);
        assert_eq!(name_verdict("  ", "Shelf", &all), NameVerdict::Same);
    }

    #[test]
    fn a_rename_is_reported_once_for_the_graph_to_follow() {
        let mut s = stack();
        s.renamed_from = Some("Stack 7".into());
        s.config.name = "Shelf".into();
        assert_eq!(s.take_stack_rename(), Some(("Stack 7".to_string(), "Shelf".to_string())));
        assert_eq!(s.take_stack_rename(), None);
    }

    fn area(h: f32) -> Rect {
        Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(200.0, h))
    }

    #[test]
    fn the_list_is_cut_from_the_bottom_and_the_picture_keeps_the_rest() {
        let cut = split_layout(area(200.0), 72.0, 40.0, 24.0, 6.0);
        let list = cut.list.unwrap();
        let handle = cut.handle.unwrap();
        assert_eq!(list.height(), 72.0);
        assert_eq!(list.max.y, 220.0);
        assert_eq!((handle.height(), handle.max.y), (6.0, list.min.y));
        assert_eq!(cut.preview.max.y, handle.min.y);
        assert_eq!(cut.preview.height(), 200.0 - 72.0 - 6.0);
        // Taller node, same list: the picture takes all of the growth.
        let taller = split_layout(area(300.0), 72.0, 40.0, 24.0, 6.0);
        assert_eq!(taller.list.unwrap().height(), 72.0);
        assert_eq!(taller.preview.height(), 300.0 - 72.0 - 6.0);
    }

    #[test]
    fn a_list_given_less_than_a_row_is_not_drawn_and_the_picture_has_everything() {
        for want in [0.0, 5.0, 23.9] {
            let cut = split_layout(area(120.0), want, 40.0, 24.0, 6.0);
            assert!(cut.list.is_none(), "{want}");
            assert_eq!(cut.preview, area(120.0));
            let handle = cut.handle.unwrap();
            assert_eq!(handle.max.y, cut.preview.max.y, "the grip lies over the bottom of the picture");
            assert_eq!(handle.height(), 6.0);
        }
    }

    #[test]
    fn the_picture_keeps_its_minimum_and_the_list_gives_way() {
        let cut = split_layout(area(100.0), 10_000.0, 40.0, 24.0, 6.0);
        assert_eq!(cut.preview.height(), 40.0);
        assert_eq!(cut.list.unwrap().height(), 100.0 - 6.0 - 40.0);
        // Not enough for a row after that: no list, whatever was asked.
        let cut = split_layout(area(60.0), 10_000.0, 40.0, 24.0, 6.0);
        assert!(cut.list.is_none());
        assert_eq!(cut.preview.height(), 60.0);
    }

    #[test]
    fn without_a_handle_there_is_no_grip_and_a_list_still_fits() {
        let cut = split_layout(area(100.0), 30.0, 20.0, 24.0, 0.0);
        assert!(cut.handle.is_none());
        assert_eq!(cut.preview.height(), 70.0);
        assert_eq!(cut.list.unwrap().height(), 30.0);
        assert!(split_layout(area(100.0), 0.0, 20.0, 24.0, 0.0).handle.is_none());
    }

    #[test]
    fn the_split_survives_save_and_load_and_a_file_without_it_means_the_old_layout() {
        let mut s = stack();
        s.config.list_height = Some(96.0);
        s.config.surface_list_height = Some(48.0);
        let saved = serde_json::to_value(&s.config).unwrap();
        let mut t = stack();
        t.restore_from_save(Some(&saved), &[]);
        assert_eq!(t.config().list_height, Some(96.0));
        assert_eq!(t.config().surface_list_height, Some(48.0));
        let mut old = saved.clone();
        old.as_object_mut().unwrap().remove("list_height");
        old.as_object_mut().unwrap().remove("surface_list_height");
        let mut u = stack();
        u.restore_from_save(Some(&old), &[]);
        assert_eq!((u.config().list_height, u.config().surface_list_height), (None, None));
    }

    #[test]
    fn a_hidden_list_makes_the_node_smaller_and_a_surface_cell_is_picture_shaped() {
        let mut s = stack();
        s.set_stack_members(vec![member(1, "a"), member(2, "b"), member(3, "c")]);
        let natural = s.min_content_height();
        s.config.list_height = Some(0.0);
        assert!(s.min_content_height() <= natural - 3.0 * LINE);
        let cell = s.surface_size();
        assert!(cell.x > cell.y, "wide: {cell:?}");
    }
}
