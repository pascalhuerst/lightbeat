//! The Space picture of a group, the main editor of a group's layout: strips
//! as bars along the 0..1 axis at their height, fixtures as dots, all draggable.
//! What is drawn comes from `Geometry::target_specs` and `Geometry::heights`,
//! the same functions the effects use, so the picture is what they see.

use egui::{Align2, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::engine::effects::Geometry;
use crate::engine::effects::TargetSpec;
use crate::engine::effects::geometry::even_position;
use crate::objects::channel::ChannelKind;
use crate::objects::group::{FixturePlacement, Group, StripLayout};
use crate::objects::object::Object;
use crate::theme;
use crate::widgets::identify::{Identify, Target};
use crate::widgets::setup_ui;

/// How far from a strip's end the pointer still grabs the end, in points.
const HANDLE_R: f32 = 9.0;
/// How far from a strip's line the pointer still grabs its body.
const BODY_BAND: f32 = 8.0;
/// How far from a fixture's centre the pointer still grabs it.
const DOT_R: f32 = 10.0;
/// How close, in points, a dragged value has to come to a mark to snap to it.
const SNAP_PX: f32 = 6.0;
/// Room inside the picture's rect for the axis labels and item names.
const MARGIN_LEFT: f32 = 30.0;
const MARGIN_RIGHT: f32 = 18.0;
const MARGIN_TOP: f32 = 24.0;
const MARGIN_BOTTOM: f32 = 20.0;

// ---------------------------------------------------------------------------
// Pure helpers: hit-testing, snapping, drag arithmetic
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
    Body,
    Start,
    End,
}

/// What an item looks like on screen, for finding it under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// `a` is LED 0 (the strip's start), `b` its last LED.
    Strip { a: Pos2, b: Pos2 },
    Dot(Pos2),
}

fn segment_distance(a: Pos2, b: Pos2, p: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 <= f32::EPSILON {
        return a.distance(p);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

/// The item under `p` and the part of it. A dot or an end of a strip wins over
/// a strip's body, so an end can be pulled out of a crowd; later items are
/// drawn on top and win among equals. On a strip with no length the end wins,
/// so it can be pulled out.
pub fn hit_test(shapes: &[Shape], p: Pos2) -> Option<(usize, Grab)> {
    let mut best: Option<((u8, f32), usize, Grab)> = None;
    let mut consider = |rank: u8, dist: f32, limit: f32, index: usize, grab: Grab| {
        if dist > limit {
            return;
        }
        if best.as_ref().is_none_or(|(k, ..)| (rank, dist) < *k) {
            best = Some(((rank, dist), index, grab));
        }
    };
    for (i, shape) in shapes.iter().enumerate().rev() {
        match shape {
            Shape::Dot(c) => consider(0, c.distance(p), DOT_R, i, Grab::Body),
            Shape::Strip { a, b } => {
                consider(1, b.distance(p), HANDLE_R, i, Grab::End);
                consider(1, a.distance(p), HANDLE_R, i, Grab::Start);
                consider(2, segment_distance(*a, *b, p), BODY_BAND, i, Grab::Body);
            }
        }
    }
    best.map(|(_, i, g)| (i, g))
}

/// `v`, or the nearest of `marks` when one is within `threshold`.
pub fn snap_value(v: f32, marks: &[f32], threshold: f32) -> f32 {
    marks
        .iter()
        .copied()
        .filter(|m| (m - v).abs() <= threshold)
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or(v)
}

/// How far to shift a group of points (the two ends of a strip) so that the
/// one that comes closest lands on a mark; 0 when none is within `threshold`.
pub fn snap_shift(points: &[f32], marks: &[f32], threshold: f32) -> f32 {
    points
        .iter()
        .flat_map(|p| marks.iter().map(move |m| m - p))
        .filter(|d| d.abs() <= threshold)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0)
}

/// The marks a drag snaps to, in the space's units, on each axis.
pub struct Snap {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub tx: f32,
    pub ty: f32,
}

impl Snap {
    /// 0, the middle and 1 of both axes, plus what the other items stand on.
    pub fn new(others: &[Item], tx: f32, ty: f32) -> Self {
        let mut xs = vec![0.0, 0.5, 1.0];
        let mut ys = vec![0.0, 0.5, 1.0];
        for item in others {
            match item.shape {
                ItemShape::Strip { start, end } => xs.extend([start, end]),
                ItemShape::Fixture { x } => xs.push(x),
            }
            ys.push(item.y);
        }
        Self { xs, ys, tx, ty }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripGeom {
    pub start: f32,
    pub end: f32,
    pub y: f32,
}

/// A strip dragged by `dx`, `dy` (in the space's units) from where the grab
/// began. The body moves both ends and the height; an end moves alone and may
/// pass the other, which reverses the strip.
pub fn drag_strip(grab: Grab, orig: StripGeom, dx: f32, dy: f32, snap: Option<&Snap>) -> StripGeom {
    let snap_x = |v: f32| snap.map_or(v, |s| snap_value(v, &s.xs, s.tx));
    match grab {
        Grab::Start => StripGeom { start: snap_x((orig.start + dx).clamp(0.0, 1.0)), ..orig },
        Grab::End => StripGeom { end: snap_x((orig.end + dx).clamp(0.0, 1.0)), ..orig },
        Grab::Body => {
            let (lo, hi) = (orig.start.min(orig.end), orig.start.max(orig.end));
            let mut dx = dx.clamp(-lo, 1.0 - hi);
            if let Some(s) = snap {
                dx += snap_shift(&[lo + dx, hi + dx], &s.xs, s.tx);
                dx = dx.clamp(-lo, 1.0 - hi);
            }
            let y = (orig.y + dy).clamp(0.0, 1.0);
            let y = snap.map_or(y, |s| snap_value(y, &s.ys, s.ty));
            StripGeom { start: orig.start + dx, end: orig.end + dx, y }
        }
    }
}

/// A fixture dragged by `dx`, `dy` from `orig` (x, y).
pub fn drag_dot(orig: (f32, f32), dx: f32, dy: f32, snap: Option<&Snap>) -> (f32, f32) {
    let x = (orig.0 + dx).clamp(0.0, 1.0);
    let y = (orig.1 + dy).clamp(0.0, 1.0);
    match snap {
        Some(s) => (snap_value(x, &s.xs, s.tx), snap_value(y, &s.ys, s.ty)),
        None => (x, y),
    }
}

/// Space (0..1 both ways, y from the top) to a point on screen.
pub fn to_screen(inner: Rect, x: f32, y: f32) -> Pos2 {
    Pos2::new(inner.min.x + x * inner.width(), inner.min.y + y * inner.height())
}

/// A displacement on screen in the space's units.
pub fn to_units(inner: Rect, delta: Vec2) -> (f32, f32) {
    (delta.x / inner.width().max(1.0), delta.y / inner.height().max(1.0))
}

// ---------------------------------------------------------------------------
// The group's items and their data
// ---------------------------------------------------------------------------

fn is_strip(o: &Object) -> bool {
    o.channels.iter().any(|c| matches!(c.kind, ChannelKind::LedStrip { .. }))
}

fn is_fixture(o: &Object) -> bool {
    Geometry::is_point(o)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ItemShape {
    Strip { start: f32, end: f32 },
    Fixture { x: f32 },
}

/// One thing in the picture, with the position the effects will use.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u32,
    pub name: String,
    pub shape: ItemShape,
    pub y: f32,
    /// A height (strip) or a place (fixture) was set by hand.
    pub explicit: bool,
}

pub fn collect_items(group: &Group, objects: &[Object]) -> Vec<Item> {
    let specs = Geometry::target_specs(group, objects);
    let ys = Geometry::heights(&specs);
    let name_of = |id: u32| objects.iter().find(|o| o.id == id).map_or(setup_ui::MISSING.to_string(), |o| o.name.clone());
    specs
        .iter()
        .zip(&ys)
        .map(|(spec, y)| match spec {
            TargetSpec::Strip { object_id, logical_start, logical_end, y: set } => Item {
                id: *object_id,
                name: name_of(*object_id),
                shape: ItemShape::Strip { start: *logical_start, end: *logical_end },
                y: *y,
                explicit: set.is_some(),
            },
            TargetSpec::Fixture { object_id, position, y: set } => Item {
                id: *object_id,
                name: name_of(*object_id),
                shape: ItemShape::Fixture { x: *position },
                y: *y,
                explicit: set.is_some(),
            },
        })
        .collect()
}

/// The layout entry of a strip, made on the first touch: the whole axis,
/// height automatic.
pub fn strip_entry_mut(group: &mut Group, id: u32) -> &mut StripLayout {
    let i = match group.strip_layout.iter().position(|l| l.object_id == id) {
        Some(i) => i,
        None => {
            group.strip_layout.push(StripLayout { object_id: id, logical_start: 0.0, logical_end: 1.0, y: None });
            group.strip_layout.len() - 1
        }
    };
    &mut group.strip_layout[i]
}

pub fn place_fixture(group: &mut Group, id: u32, x: f32, y: f32) {
    match group.fixture_layout.iter_mut().find(|f| f.object_id == id) {
        Some(f) => {
            f.x = x;
            f.y = y;
        }
        None => group.fixture_layout.push(FixturePlacement { object_id: id, x, y }),
    }
}

/// Back to what an untouched group has: every strip over the whole axis in
/// rows by its order, the fixtures spread by their order.
pub fn reset_layout(group: &mut Group, objects: &[Object]) {
    group.strip_layout.clear();
    group.fixture_layout.clear();
    let strips: Vec<u32> =
        group.object_ids.iter().filter(|id| objects.iter().any(|o| o.id == **id && is_strip(o))).copied().collect();
    for id in strips {
        strip_entry_mut(group, id);
    }
}

/// Places the fixtures evenly along the axis in member order, each keeping the
/// height it has now.
pub fn spread_fixtures(group: &mut Group, items: &[Item]) {
    let fixtures: Vec<&Item> = {
        let mut f: Vec<&Item> = items.iter().filter(|i| matches!(i.shape, ItemShape::Fixture { .. })).collect();
        f.sort_by_key(|i| group.object_ids.iter().position(|id| *id == i.id));
        f
    };
    let n = fixtures.len();
    let placed: Vec<(u32, f32, f32)> =
        fixtures.iter().enumerate().map(|(k, i)| (i.id, even_position(k, n), i.y)).collect();
    for (id, x, y) in placed {
        place_fixture(group, id, x, y);
    }
}

/// Turns the fixtures' arrangement by a quarter: what ran left to right runs
/// top to bottom, and back. Strips lie along the axis and stay as they are.
pub fn swap_fixture_axes(group: &mut Group, items: &[Item]) {
    let swapped: Vec<(u32, f32, f32)> = items
        .iter()
        .filter_map(|i| match i.shape {
            ItemShape::Fixture { x } => Some((i.id, i.y, x)),
            ItemShape::Strip { .. } => None,
        })
        .collect();
    for (id, x, y) in swapped {
        place_fixture(group, id, x, y);
    }
}

/// Drops layout entries of objects that left the group. True when any went.
pub fn prune_layout(group: &mut Group, objects: &[Object]) -> bool {
    let member = |id: u32, pred: fn(&Object) -> bool| {
        group.object_ids.contains(&id) && objects.iter().any(|o| o.id == id && pred(o))
    };
    let strips: Vec<u32> = group.strip_layout.iter().map(|l| l.object_id).filter(|id| member(*id, is_strip)).collect();
    let fixtures: Vec<u32> = group.fixture_layout.iter().map(|f| f.object_id).filter(|id| member(*id, is_fixture)).collect();
    let before = (group.strip_layout.len(), group.fixture_layout.len());
    group.strip_layout.retain(|l| strips.contains(&l.object_id));
    group.fixture_layout.retain(|f| fixtures.contains(&f.object_id));
    before != (group.strip_layout.len(), group.fixture_layout.len())
}

/// What is in a group, for its collapsed header: "6 strips, 948 LEDs, 2 fixtures".
pub fn contents_summary(group: &Group, objects: &[Object]) -> String {
    let members: Vec<&Object> = group.object_ids.iter().filter_map(|id| objects.iter().find(|o| o.id == *id)).collect();
    let strips = members.iter().filter(|o| is_strip(o)).count();
    let leds: usize = members.iter().flat_map(|o| o.channels.iter()).map(|c| c.pixel_count()).sum();
    let others = members.len() - strips;
    let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = Vec::new();
    if strips > 0 {
        parts.push(plural(strips, "strip", "strips"));
        parts.push(plural(leds, "LED", "LEDs"));
    }
    if others > 0 {
        parts.push(plural(others, "fixture", "fixtures"));
    }
    if parts.is_empty() { "empty".to_string() } else { parts.join(", ") }
}

// ---------------------------------------------------------------------------
// Selection and drag state (kept in egui's temp memory, per group)
// ---------------------------------------------------------------------------

fn selection_id(group_id: u32) -> egui::Id {
    egui::Id::new(("group_space_selection", group_id))
}

pub fn selected(ui: &Ui, group_id: u32) -> Option<u32> {
    ui.data(|d| d.get_temp::<Option<u32>>(selection_id(group_id))).flatten()
}

pub fn select(ui: &Ui, group_id: u32, id: Option<u32>) {
    ui.data_mut(|d| d.insert_temp(selection_id(group_id), id));
}

#[derive(Clone)]
struct Drag {
    id: u32,
    grab: Grab,
    press: Pos2,
    /// Where the item was when grabbed: start, end, y (a fixture: x, x, y).
    from: StripGeom,
    strip: bool,
}

// ---------------------------------------------------------------------------
// The picture
// ---------------------------------------------------------------------------

/// Height of the picture: about half of what the window shows, never small.
fn picture_height(ui: &Ui) -> f32 {
    (ui.clip_rect().height() * 0.5).clamp(260.0, 560.0)
}

/// What the picture's Identify button needs from its caller: why it would
/// show nothing (Blackout, Bypass) and the identify state it toggles.
pub struct IdentifyAsk<'a> {
    pub blocked: Option<&'a str>,
    pub identify: &'a mut Identify,
}

/// Draws and edits the picture and the row of numbers of the selected item.
/// True when the group changed.
pub fn show(ui: &mut Ui, group: &mut Group, objects: &[Object], identify: &mut IdentifyAsk) -> bool {
    let mut changed = false;
    let mut items = collect_items(group, objects);
    if selected(ui, group.id).is_some_and(|s| !items.iter().any(|i| i.id == s)) {
        select(ui, group.id, None);
    }

    let size = Vec2::new(ui.available_width().max(240.0), picture_height(ui));
    let (_, rect) = ui.allocate_space(size);
    let id = ui.id().with(("group_space", group.id));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let inner = Rect::from_min_max(
        rect.min + Vec2::new(MARGIN_LEFT, MARGIN_TOP),
        rect.max - Vec2::new(MARGIN_RIGHT, MARGIN_BOTTOM),
    );
    let shapes_of = |items: &[Item]| -> Vec<Shape> {
        items
            .iter()
            .map(|i| match i.shape {
                ItemShape::Strip { start, end } => {
                    Shape::Strip { a: to_screen(inner, start, i.y), b: to_screen(inner, end, i.y) }
                }
                ItemShape::Fixture { x } => Shape::Dot(to_screen(inner, x, i.y)),
            })
            .collect()
    };
    let mut shapes = shapes_of(&items);

    let drag_id = id.with("drag");
    if resp.drag_started()
        && let Some(press) = ui.input(|i| i.pointer.press_origin())
    {
        if let Some((k, grab)) = hit_test(&shapes, press) {
            let item = &items[k];
            select(ui, group.id, Some(item.id));
            let (start, end, strip) = match item.shape {
                ItemShape::Strip { start, end } => (start, end, true),
                ItemShape::Fixture { x } => (x, x, false),
            };
            ui.data_mut(|d| {
                d.insert_temp(drag_id, Some(Drag { id: item.id, grab, press, from: StripGeom { start, end, y: item.y }, strip }))
            });
        } else {
            ui.data_mut(|d| d.insert_temp::<Option<Drag>>(drag_id, None));
        }
    }
    if resp.dragged()
        && let Some(drag) = ui.data(|d| d.get_temp::<Option<Drag>>(drag_id).flatten())
    {
        let now = ui.input(|i| i.pointer.latest_pos()).unwrap_or(drag.press);
        let (dx, dy) = to_units(inner, now - drag.press);
        // Shift drags freely: Alt is taken by many window managers for moving windows.
        let free = ui.input(|i| i.modifiers.shift);
        let others: Vec<Item> = items.iter().filter(|i| i.id != drag.id).cloned().collect();
        let snap = (!free).then(|| Snap::new(&others, SNAP_PX / inner.width().max(1.0), SNAP_PX / inner.height().max(1.0)));
        if drag.strip {
            let g = drag_strip(drag.grab, drag.from, dx, dy, snap.as_ref());
            let e = strip_entry_mut(group, drag.id);
            e.logical_start = g.start;
            e.logical_end = g.end;
            if drag.grab == Grab::Body {
                e.y = Some(g.y);
            }
        } else {
            let (x, y) = drag_dot((drag.from.start, drag.from.y), dx, dy, snap.as_ref());
            place_fixture(group, drag.id, x, y);
        }
        changed = true;
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.insert_temp::<Option<Drag>>(drag_id, None));
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        select(ui, group.id, hit_test(&shapes, p).map(|(k, _)| items[k].id));
    }
    if changed {
        items = collect_items(group, objects);
        shapes = shapes_of(&items);
    }

    let hovered = resp.hover_pos().and_then(|p| hit_test(&shapes, p));
    if !resp.dragged()
        && let Some((_, grab)) = hovered
    {
        ui.ctx().set_cursor_icon(if grab == Grab::Body { CursorIcon::Grab } else { CursorIcon::ResizeHorizontal });
    }

    let sel = selected(ui, group.id);
    paint(ui, rect, inner, &items, hovered.map(|(k, _)| k), sel, identify.identify.ids());

    changed |= selected_row(ui, group, &items, objects, sel, identify);
    changed
}

fn paint(ui: &Ui, rect: Rect, inner: Rect, items: &[Item], hovered: Option<usize>, sel: Option<u32>, identified: &[u32]) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme::BG_DEEP);
    for k in 0..=4 {
        let f = k as f32 / 4.0;
        let stroke = Stroke::new(1.0_f32, if k % 2 == 0 { theme::STROKE } else { theme::BG_GRID });
        painter.line_segment([to_screen(inner, 0.0, f), to_screen(inner, 1.0, f)], stroke);
        painter.line_segment([to_screen(inner, f, 0.0), to_screen(inner, f, 1.0)], stroke);
    }
    let label = FontId::proportional(10.0);
    for (x, text) in [(0.0, "0"), (0.5, "0.5"), (1.0, "1")] {
        painter.text(to_screen(inner, x, 1.0) + Vec2::new(0.0, 4.0), Align2::CENTER_TOP, text, label.clone(), theme::TEXT_DIM);
    }
    for (y, text) in [(0.0, "0"), (1.0, "1")] {
        painter.text(to_screen(inner, 0.0, y) - Vec2::new(6.0, 0.0), Align2::RIGHT_CENTER, text, label.clone(), theme::TEXT_DIM);
    }
    painter.text(rect.left_top() + Vec2::new(4.0, 4.0), Align2::LEFT_TOP, "left to right along the axis, top to bottom by height", label.clone(), theme::TEXT_DIM);

    for (k, item) in items.iter().enumerate() {
        let lit = hovered == Some(k);
        let chosen = sel == Some(item.id);
        match item.shape {
            ItemShape::Strip { start, end } => {
                let (a, b) = (to_screen(inner, start, item.y), to_screen(inner, end, item.y));
                let glowing = identified.contains(&item.id);
                let color = if glowing {
                    theme::IDENTIFY
                } else if lit {
                    theme::TEXT
                } else {
                    theme::TEXT_MUTED
                };
                painter.line_segment([a, b], Stroke::new(6.0_f32, color));
                // The last LED end gets an arrowhead, LED 0 a dot: which way it runs.
                let dir = (b - a).normalized();
                if (b - a).length() > 12.0 {
                    let side = Vec2::new(-dir.y, dir.x);
                    let tip = b + dir * 7.0;
                    painter.add(egui::Shape::convex_polygon(
                        vec![tip, b - dir * 3.0 + side * 6.0, b - dir * 3.0 - side * 6.0],
                        color,
                        Stroke::NONE,
                    ));
                }
                painter.circle_filled(a, 5.0, theme::SEM_WARNING);
                if chosen {
                    painter.rect_stroke(
                        Rect::from_two_pos(a, b).expand2(Vec2::new(12.0, 10.0)),
                        4.0,
                        Stroke::new(1.5_f32, theme::SEM_PRIMARY),
                        StrokeKind::Outside,
                    );
                }
                let text = item.name.clone();
                let at = Pos2::new(a.x.min(b.x).clamp(inner.min.x, inner.max.x - 20.0), a.y - 12.0);
                painter.text(at, Align2::LEFT_BOTTOM, text, label.clone(), theme::TEXT_MUTED);
            }
            ItemShape::Fixture { x } => {
                let p = to_screen(inner, x, item.y);
                if identified.contains(&item.id) {
                    painter.circle_stroke(p, 9.0, Stroke::new(2.0_f32, theme::IDENTIFY));
                }
                let fill = if identified.contains(&item.id) { theme::IDENTIFY } else { theme::TYPE_COLOR };
                painter.circle_filled(p, if lit { 7.0 } else { 6.0 }, fill);
                if chosen {
                    painter.circle_stroke(p, 10.0, Stroke::new(1.5_f32, theme::SEM_PRIMARY));
                }
                painter.text(p + Vec2::new(10.0, -3.0), Align2::LEFT_BOTTOM, &item.name, label.clone(), theme::TEXT_MUTED);
            }
        }
    }
}

fn unit_drag(v: &mut f32) -> egui::DragValue<'_> {
    egui::DragValue::new(v).range(0.0..=1.0).speed(0.005).fixed_decimals(3)
}

/// The numbers of the selected item, under the picture. True when changed.
fn selected_row(ui: &mut Ui, group: &mut Group, items: &[Item], objects: &[Object], sel: Option<u32>, identify: &mut IdentifyAsk) -> bool {
    let mut changed = false;
    let Some(item) = sel.and_then(|s| items.iter().find(|i| i.id == s)) else {
        ui.colored_label(
            theme::TEXT_DIM,
            "Click a strip or fixture to see its numbers. Drag to place it, Shift to drag without snapping.",
        );
        return false;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(&item.name).strong().color(theme::SEM_PRIMARY));
        match item.shape {
            ItemShape::Strip { start, end } => {
                {
                    let (mut s, mut e) = (start, end);
                    let a = ui.add(unit_drag(&mut s).prefix("Start "));
                    let b = ui.add(unit_drag(&mut e).prefix("End "));
                    let reverse = ui.button("Reverse").on_hover_text("Swap start and end: LED 0 goes to the other end").clicked();
                    if reverse {
                        std::mem::swap(&mut s, &mut e);
                    }
                    if a.changed() || b.changed() || reverse {
                        let l = strip_entry_mut(group, item.id);
                        l.logical_start = s;
                        l.logical_end = e;
                        changed = true;
                    }

                    let mut by_hand = item.explicit;
                    if ui
                        .checkbox(&mut by_hand, "Height")
                        .on_hover_text("Off: the strip is put in a row by its order and span")
                        .changed()
                    {
                        strip_entry_mut(group, item.id).y = by_hand.then_some(item.y);
                        changed = true;
                    }
                    let mut y = item.y;
                    let drag_y = ui.add_enabled(by_hand, unit_drag(&mut y));
                    if drag_y.changed() {
                        strip_entry_mut(group, item.id).y = Some(y);
                        changed = true;
                    }
                }
            }
            ItemShape::Fixture { x } => {
                let (mut nx, mut ny) = (x, item.y);
                let a = ui.add(unit_drag(&mut nx).prefix("X "));
                let b = ui.add(unit_drag(&mut ny).prefix("Y "));
                if a.changed() || b.changed() {
                    place_fixture(group, item.id, nx, ny);
                    changed = true;
                }
                if item.explicit
                    && ui.button("Automatic").on_hover_text("Back to the even spread by order").clicked()
                {
                    group.fixture_layout.retain(|f| f.object_id != item.id);
                    changed = true;
                }
            }
        }
        let sends = objects.iter().any(|o| o.id == item.id && o.interface_id != 0);
        let target = Target::Member { group: group.id, object: item.id };
        let on = identify.identify.is_on(&target);
        let hover = if sends {
            setup_ui::identify_hover(&item.name, on, identify.blocked)
        } else {
            "Identify needs a DMX output: this one is not sent anywhere".to_string()
        };
        if setup_ui::identify_toggle_captioned(ui, "Identify", on, sends, &hover) {
            identify.identify.toggle(target);
        }
        if ui.button("Remove from group").clicked() {
            group.object_ids.retain(|id| *id != item.id);
            changed = true;
        }
    });
    changed
}

/// The buttons that act on the whole layout. True when the group changed.
pub fn actions(ui: &mut Ui, group: &mut Group, objects: &[Object]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        if setup_ui::confirm_button(
            ui,
            ("reset_layout", group.id),
            "Reset layout",
            "Click again to reset",
            "Every strip over the whole axis in rows by its order, the fixtures spread by their order",
        ) {
            reset_layout(group, objects);
            changed = true;
        }
        let items = collect_items(group, objects);
        let fixtures = items.iter().filter(|i| matches!(i.shape, ItemShape::Fixture { .. })).count();
        if fixtures > 1
            && ui
                .button("Spread evenly")
                .on_hover_text("Fixtures evenly along the axis in the order of the member list, each at its height")
                .clicked()
        {
            spread_fixtures(group, &items);
            changed = true;
        }
        if fixtures > 0
            && ui
                .button("Swap X / Y")
                .on_hover_text("Each fixture's place across and its height change roles: a row becomes a column and back. Strips stay.")
                .clicked()
        {
            swap_fixture_axes(group, &items);
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::channel::{Channel, ColorMode, PixelFormat};
    use crate::objects::fixture::{DmxAddress, Fixture};

    fn p(x: f32, y: f32) -> Pos2 {
        Pos2::new(x, y)
    }

    #[test]
    fn an_end_wins_over_the_body_and_the_far_end_is_not_hit() {
        let shapes = [Shape::Strip { a: p(0.0, 50.0), b: p(100.0, 50.0) }];
        assert_eq!(hit_test(&shapes, p(3.0, 52.0)), Some((0, Grab::Start)));
        assert_eq!(hit_test(&shapes, p(98.0, 49.0)), Some((0, Grab::End)));
        assert_eq!(hit_test(&shapes, p(50.0, 55.0)), Some((0, Grab::Body)));
        assert_eq!(hit_test(&shapes, p(50.0, 70.0)), None);
        assert_eq!(hit_test(&shapes, p(150.0, 50.0)), None);
    }

    #[test]
    fn a_strip_with_no_length_can_be_pulled_out_by_its_end() {
        let shapes = [Shape::Strip { a: p(10.0, 10.0), b: p(10.0, 10.0) }];
        assert_eq!(hit_test(&shapes, p(10.0, 10.0)), Some((0, Grab::End)));
    }

    #[test]
    fn a_dot_beats_a_strip_under_it_and_the_later_item_beats_an_equal() {
        let shapes = [Shape::Strip { a: p(0.0, 50.0), b: p(100.0, 50.0) }, Shape::Dot(p(50.0, 50.0))];
        assert_eq!(hit_test(&shapes, p(50.0, 50.0)), Some((1, Grab::Body)));
        let two = [Shape::Dot(p(20.0, 20.0)), Shape::Dot(p(20.0, 20.0))];
        assert_eq!(hit_test(&two, p(20.0, 20.0)), Some((1, Grab::Body)));
    }

    #[test]
    fn values_snap_to_the_nearest_mark_within_the_threshold_only() {
        let marks = [0.0, 0.5, 1.0];
        assert_eq!(snap_value(0.52, &marks, 0.03), 0.5);
        assert_eq!(snap_value(0.6, &marks, 0.03), 0.6);
        assert_eq!(snap_value(0.97, &[0.96, 1.0], 0.05), 0.96);
        assert_eq!(snap_value(0.3, &[], 0.5), 0.3);
    }

    #[test]
    fn a_span_snaps_by_whichever_end_is_closer() {
        let marks = [0.0, 0.5, 1.0];
        let shift = snap_shift(&[0.2, 0.48], &marks, 0.03);
        assert!((shift - 0.02).abs() < 1e-6);
        assert_eq!(snap_shift(&[0.2, 0.4], &marks, 0.03), 0.0);
    }

    fn snap() -> Snap {
        Snap { xs: vec![0.0, 0.5, 1.0], ys: vec![0.0, 0.5, 1.0], tx: 0.02, ty: 0.02 }
    }

    #[test]
    fn dragging_an_end_past_the_other_reverses_the_strip() {
        let orig = StripGeom { start: 0.2, end: 0.6, y: 0.5 };
        let g = drag_strip(Grab::Start, orig, 0.6, 0.3, None);
        assert_eq!((g.start, g.end, g.y), (0.8, 0.6, 0.5));
        assert!(g.end < g.start);
    }

    #[test]
    fn an_end_stays_on_the_axis_and_snaps() {
        let orig = StripGeom { start: 0.2, end: 0.6, y: 0.5 };
        assert_eq!(drag_strip(Grab::End, orig, 0.9, 0.0, None).end, 1.0);
        assert_eq!(drag_strip(Grab::End, orig, -0.09, 0.0, Some(&snap())).end, 0.5);
        assert_eq!(drag_strip(Grab::End, orig, -0.09, 0.0, None).end, 0.6 - 0.09);
    }

    #[test]
    fn the_body_keeps_its_length_stops_at_the_edges_and_snaps_by_an_end() {
        let orig = StripGeom { start: 0.6, end: 0.2, y: 0.4 };
        let g = drag_strip(Grab::Body, orig, 0.9, 0.0, None);
        assert!((g.start - 1.0).abs() < 1e-6 && (g.end - 0.6).abs() < 1e-6);
        let g = drag_strip(Grab::Body, orig, -0.19, 0.11, Some(&snap()));
        assert!(g.end.abs() < 1e-6, "the low end of the reversed strip comes to 0.01 and snaps to 0");
        assert!((g.start - g.end - 0.4).abs() < 1e-6, "length kept");
        assert_eq!(g.y, 0.5);
    }

    #[test]
    fn a_dot_snaps_on_both_axes_and_shift_leaves_it_free() {
        assert_eq!(drag_dot((0.3, 0.3), 0.21, 0.19, Some(&snap())), (0.5, 0.5));
        let free = drag_dot((0.3, 0.3), 0.21, 0.19, None);
        assert!((free.0 - 0.51).abs() < 1e-6 && (free.1 - 0.49).abs() < 1e-6);
        assert_eq!(drag_dot((0.9, 0.9), 0.5, 0.5, None), (1.0, 1.0));
    }

    #[test]
    fn screen_and_space_agree() {
        let inner = Rect::from_min_max(p(10.0, 20.0), p(210.0, 120.0));
        assert_eq!(to_screen(inner, 0.5, 0.5), p(110.0, 70.0));
        assert_eq!(to_screen(inner, 1.0, 0.0), p(210.0, 20.0));
        assert_eq!(to_units(inner, Vec2::new(100.0, 50.0)), (0.5, 0.5));
    }

    fn strip_object(id: u32, name: &str, count: usize) -> Object {
        let mut f = Fixture::new(1, "Strip");
        f.add_channel(Channel::led_strip("Pixels", count, PixelFormat::rgb()));
        Object::new(id, name, &f, DmxAddress::default())
    }

    fn color_object(id: u32, name: &str) -> Object {
        let mut f = Fixture::new(2, "Par");
        f.add_channel(Channel::color("Color", ColorMode::Leds(PixelFormat::rgb())));
        Object::new(id, name, &f, DmxAddress::default())
    }

    fn dimmer_object(id: u32, name: &str) -> Object {
        let mut f = Fixture::new(3, "Lamp");
        f.add_channel(Channel::dimmer("Dimmer"));
        Object::new(id, name, &f, DmxAddress::default())
    }

    #[test]
    fn a_lamp_with_only_a_dimmer_is_placed_like_a_colour_fixture() {
        let objects = vec![color_object(1, "Par"), dimmer_object(2, "Lamp")];
        let mut g = Group::new(1, "G");
        g.object_ids = vec![1, 2];
        let specs = Geometry::target_specs(&g, &objects);
        assert_eq!(specs.len(), 2);
        assert!(matches!(specs[1], TargetSpec::Fixture { object_id: 2, position, y: None } if position == 1.0));

        place_fixture(&mut g, 2, 0.25, 0.75);
        assert!(!prune_layout(&mut g, &objects), "the placement of a dimmer is not thrown away");
        let specs = Geometry::target_specs(&g, &objects);
        assert_eq!(specs[1], TargetSpec::Fixture { object_id: 2, position: 0.25, y: Some(0.75) });
    }

    #[test]
    fn the_header_says_what_is_inside() {
        let objects = vec![strip_object(1, "A", 158), strip_object(2, "B", 158), color_object(3, "P")];
        let mut g = Group::new(1, "G");
        assert_eq!(contents_summary(&g, &objects), "empty");
        g.object_ids = vec![1];
        assert_eq!(contents_summary(&g, &objects), "1 strip, 158 LEDs");
        g.object_ids = vec![1, 2, 3];
        assert_eq!(contents_summary(&g, &objects), "2 strips, 316 LEDs, 1 fixture");
        g.object_ids = vec![3];
        assert_eq!(contents_summary(&g, &objects), "1 fixture");
    }

    #[test]
    fn the_picture_lists_what_the_effects_see() {
        let objects = vec![strip_object(1, "A", 10), strip_object(2, "B", 10), color_object(3, "P"), color_object(4, "Q")];
        let mut g = Group::new(1, "G");
        g.object_ids = vec![1, 2, 3, 4];
        strip_entry_mut(&mut g, 1);
        let items = collect_items(&g, &objects);
        assert_eq!(items.len(), 4);
        let unplaced = items.iter().find(|i| i.id == 2).unwrap();
        assert_eq!(unplaced.shape, ItemShape::Strip { start: 0.0, end: 1.0 }, "a strip nobody placed spans the axis");
        let fixtures: Vec<f32> = items
            .iter()
            .filter_map(|i| match i.shape {
                ItemShape::Fixture { x } => Some(x),
                _ => None,
            })
            .collect();
        assert_eq!(fixtures, vec![0.0, 1.0], "an untouched fixture stands where the effects spread it");
    }

    #[test]
    fn reset_keeps_every_strip_visible_to_effects_and_clears_placements() {
        let objects = vec![strip_object(1, "A", 10), color_object(3, "P")];
        let mut g = Group::new(1, "G");
        g.object_ids = vec![1, 3];
        strip_entry_mut(&mut g, 1).y = Some(0.2);
        place_fixture(&mut g, 3, 0.1, 0.9);
        reset_layout(&mut g, &objects);
        assert_eq!(g.strip_layout, vec![StripLayout { object_id: 1, logical_start: 0.0, logical_end: 1.0, y: None }]);
        assert!(g.fixture_layout.is_empty());
    }

    #[test]
    fn spreading_places_in_member_order_and_keeps_the_height() {
        let objects = vec![color_object(3, "P"), color_object(4, "Q"), color_object(5, "R")];
        let mut g = Group::new(1, "G");
        g.object_ids = vec![5, 3, 4];
        place_fixture(&mut g, 3, 0.9, 0.2);
        let items = collect_items(&g, &objects);
        spread_fixtures(&mut g, &items);
        let at = |id: u32| g.fixture_layout.iter().find(|f| f.object_id == id).map(|f| (f.x, f.y)).unwrap();
        assert_eq!(at(5).0, 0.0);
        assert_eq!(at(3), (0.5, 0.2));
        assert_eq!(at(4).0, 1.0);
    }

    #[test]
    fn swapping_turns_a_row_of_fixtures_into_a_column_and_back() {
        let objects = vec![strip_object(1, "A", 10), color_object(3, "P"), color_object(4, "Q")];
        let mut g = Group::new(1, "G");
        g.object_ids = vec![1, 3, 4];
        let before = collect_items(&g, &objects);
        swap_fixture_axes(&mut g, &before);
        let at = |g: &Group, id: u32| g.fixture_layout.iter().find(|f| f.object_id == id).map(|f| (f.x, f.y)).unwrap();
        // Automatic places: spread along the axis on the middle line.
        assert_eq!((at(&g, 3), at(&g, 4)), ((0.5, 0.0), (0.5, 1.0)));
        assert!(g.strip_layout.is_empty());
        let turned = collect_items(&g, &objects);
        swap_fixture_axes(&mut g, &turned);
        assert_eq!((at(&g, 3), at(&g, 4)), ((0.0, 0.5), (1.0, 0.5)));
    }

    #[test]
    fn leaving_the_group_drops_the_layout_entry() {
        let objects = vec![strip_object(1, "A", 10), color_object(3, "P")];
        let mut g = Group::new(1, "G");
        g.object_ids = vec![1, 3];
        strip_entry_mut(&mut g, 1);
        place_fixture(&mut g, 3, 0.1, 0.1);
        assert!(!prune_layout(&mut g, &objects));
        g.object_ids = vec![1];
        assert!(prune_layout(&mut g, &objects));
        assert!(g.fixture_layout.is_empty() && g.strip_layout.len() == 1);
    }
}
