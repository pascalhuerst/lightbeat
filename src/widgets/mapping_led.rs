//! The one indicator of a mapping: a tiny LED, like the activity light of a
//! MIDI interface.
//!
//! It sits in the top right corner of what is mapped (a node, a Desk item, a
//! front-panel cell, a cell of a fader or button group), next to a setting's
//! name in the inspector, and in the first column of the lists of mappings.
//! `state` decides what it shows from plain facts, `paint` draws it, `show`
//! and `inline` do both and take the hover and the click, so every place
//! looks and behaves the same.
//!
//! An LED is painted over the content and never takes room: it cannot change a
//! node's size or layout, which the zoom and Desk-cell tests rely on.
//!
//! What the drawing code cannot reach (the app's Map mode, whether LEDs are
//! switched off, which nodes have mappings) is published into egui's memory by
//! the app each frame, like the learn that waits (`mapping_ui::publish_learning`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{Align2, Context, Id, Key, Modifiers, Painter, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;

use crate::engine::mappings::labels::source_label;
use crate::engine::mappings::MappingLive;
use crate::engine::types::{NodeSharedState, SharedState};
use crate::theme;
use crate::widgets::mapping_ui::{self, LearnEntries, Scope};
use crate::widgets::nodes::node::Detail;

/// Diameter at zoom 1.
pub const SIZE: f32 = 7.0;
/// What a click or a hover has to hit, at least, whatever the zoom.
pub const HIT: f32 = 14.0;
/// How long the light takes to fall back to idle after the source did something.
pub const FADE_SECS: f32 = 0.3;

const GLOBAL_ID: &str = "mapping_led_global";
const INTERACTIVE_ID: &str = "mapping_led_interactive";
const HITS_ID: &str = "mapping_led_hits";
const ACTIVITY_ID: &str = "mapping_led_activity";
const POPOVER_ID: &str = "mapping_led_popover";

// ---------------------------------------------------------------------------
// What an LED shows
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Mapped. Dim, and bright while the source is doing something (`glow`).
    Idle,
    /// The source or the target of a mapping is missing: a hollow ring.
    Missing,
    /// A learn waits for this target: a pulsing ring.
    Learning,
    /// Map mode, and a control without a mapping: a thin ring to click.
    Mappable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Led {
    pub kind: Kind,
    /// 0 to 1, how bright an idle LED is above its resting level.
    pub glow: f32,
}

/// What decides the look of one LED.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Situation {
    /// The thing has mappings.
    pub mapped: bool,
    /// The source or the target of any of them is missing.
    pub missing: bool,
    /// A learn waits for this thing.
    pub learning: bool,
    /// Map mode is on and the thing can be mapped but has no mapping yet.
    pub mappable: bool,
    /// Seconds since the source of any of the mappings last did something.
    pub quiet_for: Option<f32>,
}

/// How bright an idle LED is `quiet_for` seconds after its source acted.
pub fn glow(quiet_for: Option<f32>) -> f32 {
    quiet_for.map_or(0.0, |s| (1.0 - s / FADE_SECS).clamp(0.0, 1.0))
}

/// The LED of a situation, or none when there is nothing to show.
pub fn state(s: &Situation) -> Option<Led> {
    if s.learning {
        return Some(Led { kind: Kind::Learning, glow: 0.0 });
    }
    if s.mapped {
        return Some(if s.missing {
            Led { kind: Kind::Missing, glow: 0.0 }
        } else {
            Led { kind: Kind::Idle, glow: glow(s.quiet_for) }
        });
    }
    s.mappable.then_some(Led { kind: Kind::Mappable, glow: 0.0 })
}

// ---------------------------------------------------------------------------
// Activity: when did a source last do something
// ---------------------------------------------------------------------------

type ActivityKey = (usize, u32);

/// Per mapping (node, id): the engine's event counter as last seen, and the
/// time it changed. Kept in egui's memory so that the canvas, the Desk, the
/// inspector and the window see the same moment and blink together.
#[derive(Default, Clone)]
struct Activity(HashMap<ActivityKey, (u32, Option<f64>)>);

/// Note the counter of a mapping and say how long ago it last changed. The
/// first sighting only remembers (a loaded project does not flash).
fn observe(map: &mut HashMap<ActivityKey, (u32, Option<f64>)>, key: ActivityKey, events: u32, now: f64) -> Option<f32> {
    // Mappings come and go; a project that churned through many is not kept.
    if map.len() > 4096 {
        map.clear();
    }
    let entry = map.entry(key).or_insert((events, None));
    if entry.0 != events {
        *entry = (events, Some(now));
    }
    entry.1.map(|at| (now - at) as f32)
}

fn ptr_of(node: &SharedState) -> usize {
    Arc::as_ptr(node) as usize
}

// ---------------------------------------------------------------------------
// What the app publishes
// ---------------------------------------------------------------------------

/// The app's side of what an LED needs, published once per frame.
#[derive(Clone)]
pub struct Global {
    /// View, "Show mapping LEDs": the LEDs on the canvas and the Desk.
    pub show: bool,
    pub map_mode: bool,
    /// The nodes that have any mapping, by address. `None` where nobody
    /// published it (tests): every node is then looked at.
    pub mapped: Option<Arc<HashSet<usize>>>,
    /// The node a learn waits for.
    pub learning: Option<usize>,
}

impl Default for Global {
    fn default() -> Self {
        Self { show: true, map_mode: false, mapped: None, learning: None }
    }
}

impl Global {
    /// Whether a node on the canvas or the Desk needs an LED looked at: it has
    /// mappings, is waiting for one, or Map mode wants to offer it. A node
    /// with none of those costs a set lookup.
    pub fn wants(&self, node: &SharedState) -> bool {
        if !self.show && !self.map_mode {
            return false;
        }
        self.map_mode || self.learning == Some(ptr_of(node)) || self.mapped.as_ref().is_none_or(|m| m.contains(&ptr_of(node)))
    }
}

pub fn publish(ctx: &Context, global: Global) {
    ctx.data_mut(|d| d.insert_temp(Id::new(GLOBAL_ID), global));
}

pub fn global(ctx: &Context) -> Global {
    ctx.data(|d| d.get_temp::<Global>(Id::new(GLOBAL_ID))).unwrap_or_default()
}

pub fn map_mode(ctx: &Context) -> bool {
    global(ctx).map_mode
}

/// Whether a click on an LED does something here: not on a locked Desk, not in
/// its full screen. Set by the graph for the view it draws.
pub fn set_interactive(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::new(INTERACTIVE_ID), on));
}

pub fn interactive(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::new(INTERACTIVE_ID))).unwrap_or(true)
}

/// Forget the LEDs of the last frame; the canvas calls it before drawing.
pub fn begin_frame(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(Id::new(HITS_ID), Vec::<Rect>::new()));
}

/// The hit areas of this frame's LEDs, for tests of where they sit.
#[cfg(test)]
pub fn hit_areas(ctx: &Context) -> Vec<Rect> {
    ctx.data(|d| d.get_temp::<Vec<Rect>>(Id::new(HITS_ID))).unwrap_or_default()
}

fn note_hit(ctx: &Context, rect: Rect) {
    ctx.data_mut(|d| {
        let hits = d.get_temp_mut_or_default::<Vec<Rect>>(Id::new(HITS_ID));
        // Frames that never call `begin_frame` (the help sheet) must not make it grow.
        if hits.len() < 4096 {
            hits.push(rect);
        }
    });
}

/// Whether `pos` is on an LED that takes clicks this frame. The canvas does its
/// own hit-testing of nodes, so it asks before it starts a selection or a drag.
pub fn over_led(ctx: &Context, pos: Pos2) -> bool {
    ctx.data(|d| d.get_temp::<Vec<Rect>>(Id::new(HITS_ID))).is_some_and(|hits| hits.iter().any(|r| r.contains(pos)))
}

// ---------------------------------------------------------------------------
// One LED
// ---------------------------------------------------------------------------

/// What an LED is about.
pub struct Spot<'a> {
    pub node: &'a SharedState,
    /// The node's name as the user sees it, for the banner and the popover.
    pub title: &'a str,
    pub scope: Scope<'a>,
    /// Keeps the egui ids apart where one node is drawn in several places.
    pub salt: &'a str,
}

/// Where and how an LED is drawn.
pub struct Place {
    pub center: Pos2,
    pub zoom: f32,
    /// What the hit area must stay inside (the node, the cell).
    pub bounds: Rect,
    pub interactive: bool,
}

/// Where the LED of a thing in `rect` sits: its top right corner, left of the
/// enable switch when the title bar has one (`title_h` is the bar's height
/// on screen, 0 for none). The inset keeps a whole hit area inside the corner.
pub fn corner(rect: Rect, title_h: f32, switch: bool, zoom: f32) -> Pos2 {
    let inset = (HIT * 0.5).max(6.0 * zoom);
    let x = if switch { rect.max.x - 19.0 * zoom - inset - 1.0 } else { rect.max.x - inset };
    let y = rect.min.y + if switch { (title_h * 0.5).max(inset) } else { inset };
    Pos2::new(x, y)
}

/// The facts of one LED. One lock of the node, then the activity memory.
fn situation(ctx: &Context, spot: &Spot, map_mode: bool) -> Situation {
    let learn = mapping_ui::learning(ctx).filter(|l| Arc::ptr_eq(&l.node, spot.node));
    let (rows, learning, mappable) = {
        let s = spot.node.lock();
        let hands = &s.hand_controls;
        let rows: Vec<(u32, Option<MappingLive>)> = s
            .mappings
            .iter()
            .filter(|m| spot.scope.covers(m, hands))
            .map(|m| (m.id, s.mapping_live.iter().find(|l| l.id == m.id).copied()))
            .collect();
        let learning = learn.is_some_and(|l| match spot.scope {
            Scope::One(id) => l.replace == Some(id),
            scope => scope.covers_target(&l.target, hands),
        });
        let mappable = map_mode && rows.is_empty() && is_mappable(&s, spot.scope);
        (rows, learning, mappable)
    };
    let now = ctx.input(|i| i.time);
    let ptr = ptr_of(spot.node);
    let quiet_for = if rows.is_empty() {
        None
    } else {
        ctx.data_mut(|d| {
            let activity = d.get_temp_mut_or_default::<Activity>(Id::new(ACTIVITY_ID));
            rows.iter()
                .filter_map(|(id, live)| observe(&mut activity.0, (ptr, *id), live.as_ref()?.events, now))
                .min_by(f32::total_cmp)
        })
    };
    Situation {
        mapped: !rows.is_empty(),
        missing: rows.iter().any(|(_, live)| live.is_some_and(|l| !l.source_exists || !l.target_exists)),
        learning,
        mappable,
        quiet_for,
    }
}

/// Whether Map mode has something to offer for a scope.
fn is_mappable(s: &NodeSharedState, scope: Scope) -> bool {
    match scope {
        Scope::One(_) => false,
        // A node as a whole is offered where it is a control; the settings of
        // the others are mapped from the inspector.
        Scope::Corner | Scope::Node => s.hand_controls.iter().any(|h| !h.cell),
        scope => mapping_ui::offered_for(s, scope).iter().any(|t| scope.covers_target(&t.target, &s.hand_controls)),
    }
}

/// The LED of a spot as it is now, `None` when it has nothing to show.
fn led_of(ctx: &Context, spot: &Spot, map_mode: bool) -> Option<Led> {
    state(&situation(ctx, spot, map_mode))
}

pub fn paint(ctx: &Context, painter: &Painter, center: Pos2, zoom: f32, led: Led) {
    let r = SIZE * 0.5 * zoom;
    let line = (1.5 * zoom).max(1.0);
    match led.kind {
        Kind::Idle => {
            let color = theme::MAPPING.linear_multiply(0.4).lerp_to_gamma(theme::MAPPING, led.glow);
            if led.glow > 0.0 {
                painter.circle_filled(center, r * (1.0 + 1.2 * led.glow), theme::MAPPING.linear_multiply(0.3 * led.glow));
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
            painter.circle_filled(center, r, color);
        }
        Kind::Missing => {
            painter.circle_stroke(center, r * 0.85, Stroke::new(line, theme::SEM_WARNING));
        }
        Kind::Learning => {
            let t = ctx.input(|i| i.time);
            let env = 0.5 + 0.5 * (t * 1.2 * std::f64::consts::TAU).sin() as f32;
            painter.circle_stroke(center, r * (1.0 + 0.5 * env), Stroke::new(line, theme::MAPPING.linear_multiply(0.4 + 0.6 * env)));
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        Kind::Mappable => {
            painter.circle_stroke(center, r * 0.85, Stroke::new(1.0_f32, theme::MAPPING.linear_multiply(0.8)));
        }
    }
}

/// Paint the LED of `spot` (if it has one) and take its hover and click. The
/// painter and the interaction are over whatever was drawn before, so the
/// click does not reach the control underneath. Returns whether it was drawn.
pub fn show(ui: &Ui, painter: &Painter, spot: &Spot, place: Place) -> bool {
    let ctx = ui.ctx();
    let Some(led) = led_of(ctx, spot, map_mode(ctx)) else { return false };
    paint(ctx, painter, place.center, place.zoom, led);
    let hit = Rect::from_center_size(place.center, Vec2::splat(HIT)).intersect(place.bounds);
    let id = ui.id().with(("mapping_led", spot.salt, ptr_of(spot.node), spot.scope));
    // A click and a drag both belong to the LED, or a control under it that
    // senses drags would still start one. Where clicks do nothing, they pass.
    let sense = if place.interactive { Sense::click_and_drag() } else { Sense::hover() };
    let response = ui.interact(hit, id, sense);
    if place.interactive {
        note_hit(ctx, hit);
    }
    respond(ctx, response, spot, led, place.interactive);
    true
}

/// Whether the cells of a group need their LEDs looked at; asked once before
/// the loop over the cells.
pub fn cells_wanted(ctx: &Context, node: &SharedState, zoom: f32) -> bool {
    Detail::of(zoom) != Detail::Minimal && global(ctx).wants(node)
}

/// The LED of one cell of a fader or button group:  is the cell's hand
/// control ("fader 3"). Painted over the cell, inside its rect, after the
/// cell's own widgets, so it neither takes room nor lets the cell see its click.
pub fn cell(ui: &Ui, node: &SharedState, title: &str, name: &str, rect: Rect, zoom: f32) {
    let spot = Spot { node, title, scope: Scope::Hand(name), salt: "cell" };
    let place = Place { center: corner(rect, 0.0, false, zoom), zoom, bounds: rect, interactive: interactive(ui.ctx()) };
    show(ui, &ui.painter_at(rect), &spot, place);
}

/// An LED that takes its own room in a row (the inspector, the lists).
pub fn inline(ui: &mut Ui, spot: &Spot) -> bool {
    let ctx = ui.ctx().clone();
    let Some(led) = led_of(&ctx, spot, map_mode(&ctx)) else { return false };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(HIT), Sense::click());
    paint(&ctx, ui.painter(), rect.center(), 1.0, led);
    respond(&ctx, response, spot, led, true);
    true
}

fn respond(ctx: &Context, response: Response, spot: &Spot, led: Led, interactive: bool) {
    if interactive && response.clicked() {
        activate(ctx, spot, led, response.id, response.rect);
    }
    response.on_hover_ui(|ui| tooltip(ui, spot, led.kind));
}

/// A click: in Map mode on a control that has one obvious target, learn it at
/// once; otherwise the popover.
fn activate(ctx: &Context, spot: &Spot, led: Led, id: Id, anchor: Rect) {
    if led.kind == Kind::Mappable {
        let offered = mapping_ui::offered_for(&spot.node.lock(), spot.scope);
        if let LearnEntries::Direct { target, .. } = mapping_ui::plan(&offered, spot.scope) {
            mapping_ui::request_learn(ctx, spot.node, spot.title, target);
            return;
        }
    }
    toggle_popover(ctx, Popover { id, node: spot.node.clone(), title: spot.title.to_string(), scope: OwnedScope::of(spot.scope), anchor });
}

fn tooltip(ui: &mut Ui, spot: &Spot, kind: Kind) {
    match kind {
        Kind::Learning => {
            ui.label("Waiting for a key, a controller or a DMX channel. Esc cancels.");
            return;
        }
        Kind::Mappable => {
            ui.label("Map mode: click to map this, then press a key or move a controller or a DMX channel.");
            return;
        }
        Kind::Idle | Kind::Missing => {}
    }
    let names = mapping_ui::names(ui.ctx());
    let lines: Vec<(String, bool)> = {
        let s = spot.node.lock();
        s.mappings
            .iter()
            .filter(|m| spot.scope.covers(m, &s.hand_controls))
            .map(|m| {
                let label = source_label(&m.source, &names);
                let live = s.mapping_live.iter().find(|l| l.id == m.id);
                let missing = label.missing || live.is_some_and(|l| !l.source_exists || !l.target_exists);
                (format!("{}  {}  {}{}", label.text, icon::ARROW_RIGHT, m.target.name(), if missing { " (missing)" } else { "" }), missing)
            })
            .collect()
    };
    for (text, missing) in lines {
        ui.colored_label(if missing { theme::SEM_WARNING } else { theme::TEXT }, text);
    }
    ui.colored_label(theme::TEXT_DIM, "Click to change.");
}

// ---------------------------------------------------------------------------
// The popover
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum OwnedScope {
    Node,
    Corner,
    Setting(String),
    Hand(String),
    One(u32),
}

impl OwnedScope {
    fn of(scope: Scope) -> Self {
        match scope {
            Scope::Node => Self::Node,
            Scope::Corner => Self::Corner,
            Scope::Setting(n) => Self::Setting(n.to_string()),
            Scope::Hand(n) => Self::Hand(n.to_string()),
            Scope::One(id) => Self::One(id),
        }
    }

    fn scope(&self) -> Scope<'_> {
        match self {
            Self::Node => Scope::Node,
            Self::Corner => Scope::Corner,
            Self::Setting(n) => Scope::Setting(n),
            Self::Hand(n) => Scope::Hand(n),
            Self::One(id) => Scope::One(*id),
        }
    }
}

/// The small window a click on an LED opens, anchored at the LED.
#[derive(Clone)]
struct Popover {
    id: Id,
    node: SharedState,
    title: String,
    scope: OwnedScope,
    anchor: Rect,
}

fn toggle_popover(ctx: &Context, popover: Popover) {
    ctx.data_mut(|d| {
        let key = Id::new(POPOVER_ID);
        if d.get_temp::<Popover>(key).is_some_and(|p| p.id == popover.id) {
            d.remove::<Popover>(key);
        } else {
            d.insert_temp(key, popover);
        }
    });
}

pub fn popover_open(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<Popover>(Id::new(POPOVER_ID))).is_some()
}

/// Draw the popover if one is open: once per frame, after everything that can
/// open it. It closes on a click outside it, on Esc, and after an entry was used.
pub fn show_popover(ctx: &Context) {
    let key = Id::new(POPOVER_ID);
    let Some(p) = ctx.data(|d| d.get_temp::<Popover>(key)) else { return };
    let mut close = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let heading = match p.scope.scope() {
        Scope::Setting(n) | Scope::Hand(n) => format!("{}: {n}", p.title),
        _ => p.title.clone(),
    };
    let area = egui::Area::new(Id::new("mapping_led_popover_area"))
        .order(egui::Order::Foreground)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(p.anchor.right_bottom() + Vec2::new(0.0, 3.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .show(ui, |ui| {
                    ui.set_min_width(200.0);
                    ui.colored_label(theme::TEXT_DIM, heading);
                    mapping_ui::popover_entries(ui, &p.node, &p.title, p.scope.scope())
                })
                .inner
        });
    if area.inner {
        close = true;
    }
    // The LED's own click toggles the popover, so a press on it is not "outside".
    if let Some(pos) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
        && !area.response.rect.contains(pos)
        && !p.anchor.contains(pos)
    {
        close = true;
    }
    if close {
        ctx.data_mut(|d| d.remove::<Popover>(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::{HandControl, Mapping, Source, Target};
    use crate::engine::mappings::model::TargetKind;

    fn idle() -> Situation {
        Situation { mapped: true, ..Default::default() }
    }

    #[test]
    fn a_thing_with_no_mapping_has_no_led_unless_map_mode_offers_it() {
        assert_eq!(state(&Situation::default()), None);
        assert_eq!(state(&Situation { mappable: true, ..Default::default() }), Some(Led { kind: Kind::Mappable, glow: 0.0 }));
    }

    #[test]
    fn a_mapped_thing_rests_dim_and_glows_after_activity() {
        assert_eq!(state(&idle()), Some(Led { kind: Kind::Idle, glow: 0.0 }));
        let just_now = state(&Situation { quiet_for: Some(0.0), ..idle() }).unwrap();
        assert_eq!((just_now.kind, just_now.glow), (Kind::Idle, 1.0));
    }

    #[test]
    fn the_glow_falls_back_over_the_fade_time_and_stays_down() {
        assert_eq!(glow(None), 0.0);
        assert!((glow(Some(FADE_SECS * 0.5)) - 0.5).abs() < 1e-6);
        assert_eq!(glow(Some(FADE_SECS)), 0.0);
        assert_eq!(glow(Some(10.0)), 0.0);
        assert_eq!(glow(Some(-0.1)), 1.0, "a clock that stepped back is not brighter than full");
    }

    #[test]
    fn a_missing_source_or_target_beats_activity_and_a_learn_beats_all() {
        let missing = Situation { missing: true, quiet_for: Some(0.0), ..idle() };
        assert_eq!(state(&missing), Some(Led { kind: Kind::Missing, glow: 0.0 }));
        let learning = Situation { learning: true, ..missing };
        assert_eq!(state(&learning).unwrap().kind, Kind::Learning);
        let unmapped_learning = Situation { learning: true, ..Default::default() };
        assert_eq!(state(&unmapped_learning).unwrap().kind, Kind::Learning, "a setting waiting for its first source shows it");
    }

    #[test]
    fn a_counter_that_moves_starts_the_fade_and_the_first_sighting_does_not() {
        let mut map = HashMap::new();
        assert_eq!(observe(&mut map, (1, 1), 7, 10.0), None, "a project that was just loaded does not flash");
        assert_eq!(observe(&mut map, (1, 1), 7, 11.0), None);
        assert_eq!(observe(&mut map, (1, 1), 8, 12.0), Some(0.0));
        assert_eq!(observe(&mut map, (1, 1), 8, 12.25), Some(0.25));
        assert_eq!(observe(&mut map, (1, 1), 10, 13.0), Some(0.0), "two events between two frames are one blink");
        assert_eq!(observe(&mut map, (1, 2), 0, 13.0), None, "another mapping has its own");
    }

    #[test]
    fn the_corner_leaves_room_for_the_enable_switch() {
        let rect = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(120.0, 80.0));
        let plain = corner(rect, 0.0, false, 1.0);
        assert_eq!(plain, Pos2::new(220.0 - 7.0, 50.0 + 7.0));
        let with_switch = corner(rect, 24.0, true, 1.0);
        let switch = Rect::from_center_size(Pos2::new(220.0 - 5.0 - 7.0, 50.0 + 12.0), Vec2::splat(14.0));
        let hit = Rect::from_center_size(with_switch, Vec2::splat(HIT));
        assert!(!hit.intersects(switch), "the hit area stays off the switch");
        let zoomed_out = corner(rect, 6.0, true, 0.5);
        let switch = Rect::from_center_size(Pos2::new(220.0 - 2.5 - 3.5, 50.0 + 3.0), Vec2::splat(7.0));
        assert!(!Rect::from_center_size(zoomed_out, Vec2::splat(HIT)).intersects(switch));
    }

    #[test]
    fn a_node_that_nobody_maps_costs_a_lookup_and_map_mode_wants_everything() {
        let a = crate::engine::types::new_shared_state(0, 0);
        let b = crate::engine::types::new_shared_state(0, 0);
        let mapped: HashSet<usize> = [ptr_of(&a)].into_iter().collect();
        let mut g = Global { mapped: Some(Arc::new(mapped)), ..Default::default() };
        assert!(g.wants(&a) && !g.wants(&b));
        g.learning = Some(ptr_of(&b));
        assert!(g.wants(&b), "a node that waits for its first mapping shows the ring");
        g.learning = None;
        g.show = false;
        assert!(!g.wants(&a), "hidden LEDs");
        g.map_mode = true;
        assert!(g.wants(&b), "Map mode shows them regardless");
    }

    fn cell_node() -> SharedState {
        let node = crate::engine::types::new_shared_state(0, 0);
        node.lock().hand_controls = vec![HandControl::level("fader 1").in_cell(), HandControl::level("fader 2").in_cell()];
        node
    }

    fn map(node: &SharedState, target: Target) -> u32 {
        let mut s = node.lock();
        let id = Mapping::next_id(&s.mappings);
        s.mappings.push(Mapping::new(id, Source::Key { key: "Q".into(), shift: false }, target, TargetKind::Level));
        id
    }

    #[test]
    fn the_corner_leaves_the_cells_of_a_group_to_their_own_leds() {
        let node = cell_node();
        let cell = map(&node, Target::Hand { name: "fader 2".into() });
        let ctx = Context::default();
        let corner = Spot { node: &node, title: "Faders", scope: Scope::Corner, salt: "t" };
        let first = Spot { node: &node, title: "Faders", scope: Scope::Hand("fader 1"), salt: "t" };
        let second = Spot { node: &node, title: "Faders", scope: Scope::Hand("fader 2"), salt: "t" };
        let one = Spot { node: &node, title: "Faders", scope: Scope::One(cell), salt: "t" };
        assert!(!situation(&ctx, &corner, false).mapped, "only a cell is mapped: no LED in the corner");
        assert!(!situation(&ctx, &first, false).mapped);
        assert!(situation(&ctx, &second, false).mapped);
        assert!(situation(&ctx, &one, false).mapped);
        map(&node, Target::Setting { name: "Rows".into() });
        assert!(situation(&ctx, &corner, false).mapped, "a setting is not visible on the body: the corner has it");
    }

    #[test]
    fn map_mode_rings_the_unmapped_cells_and_control_nodes_but_not_a_group_as_a_whole() {
        let node = cell_node();
        let ctx = Context::default();
        let corner = Spot { node: &node, title: "Faders", scope: Scope::Corner, salt: "t" };
        let first = Spot { node: &node, title: "Faders", scope: Scope::Hand("fader 1"), salt: "t" };
        assert!(situation(&ctx, &first, true).mappable);
        assert!(!situation(&ctx, &first, false).mappable, "only in Map mode");
        assert!(!situation(&ctx, &corner, true).mappable, "the cells carry the rings");
        map(&node, Target::Hand { name: "fader 1".into() });
        assert!(!situation(&ctx, &first, true).mappable, "a mapped cell shows its LED instead");

        let fader = crate::engine::types::new_shared_state(0, 0);
        fader.lock().hand_controls = vec![HandControl::level("value")];
        let spot = Spot { node: &fader, title: "Fader", scope: Scope::Corner, salt: "t" };
        assert!(situation(&ctx, &spot, true).mappable);
        let nothing = crate::engine::types::new_shared_state(0, 0);
        let spot = Spot { node: &nothing, title: "Math", scope: Scope::Corner, salt: "t" };
        assert!(!situation(&ctx, &spot, true).mappable, "a node without controls is mapped from the inspector");
    }

    #[test]
    fn a_missing_target_and_a_waiting_learn_reach_the_led() {
        let node = cell_node();
        let id = map(&node, Target::Hand { name: "fader 1".into() });
        node.lock().mapping_live = vec![MappingLive { id, value: None, events: 0, source_exists: true, target_exists: false }];
        let ctx = Context::default();
        let first = Spot { node: &node, title: "Faders", scope: Scope::Hand("fader 1"), salt: "t" };
        assert_eq!(led_of(&ctx, &first, false).unwrap().kind, Kind::Missing);
        mapping_ui::publish_learning(&ctx, Some(mapping_ui::Learning { node: node.clone(), target: Target::Hand { name: "fader 1".into() }, replace: None }));
        assert_eq!(led_of(&ctx, &first, false).unwrap().kind, Kind::Learning);
        let second = Spot { node: &node, title: "Faders", scope: Scope::Hand("fader 2"), salt: "t" };
        assert_eq!(led_of(&ctx, &second, false), None, "another cell is not what waits");
    }

    #[test]
    fn a_source_that_acts_makes_the_led_glow_everywhere_at_once() {
        let node = cell_node();
        let id = map(&node, Target::Hand { name: "fader 1".into() });
        let live = |events| vec![MappingLive { id, value: Some(0.5), events, source_exists: true, target_exists: true }];
        node.lock().mapping_live = live(3);
        let ctx = Context::default();
        let cell = Spot { node: &node, title: "Faders", scope: Scope::Hand("fader 1"), salt: "t" };
        let row = Spot { node: &node, title: "Faders", scope: Scope::One(id), salt: "window" };
        let at = |time: f64| {
            let raw = egui::RawInput { time: Some(time), ..Default::default() };
            let mut out = (None, None);
            let _ = ctx.run(raw, |ctx| out = (led_of(ctx, &cell, false), led_of(ctx, &row, false)));
            out
        };
        let (a, b) = at(1.0);
        assert_eq!((a.unwrap().glow, b.unwrap().glow), (0.0, 0.0));
        node.lock().mapping_live = live(4);
        let (a, b) = at(2.0);
        assert_eq!((a.unwrap().glow, b.unwrap().glow), (1.0, 1.0), "the canvas cell and the window row blink together");
        let (a, _) = at(2.15);
        assert!((a.unwrap().glow - 0.5).abs() < 0.01);
        let (a, _) = at(2.5);
        assert_eq!(a.unwrap().glow, 0.0);
    }
}
