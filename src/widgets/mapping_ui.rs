//! The parts of "Learn mapping" that many places on screen share: the request
//! a menu leaves for the app, what is being learned (for the pulsing frame),
//! the entries every context menu and every LED popover offers, and the setup
//! names the labels are made from. The LED itself is `mapping_led`.
//!
//! The graph, the Desk and the inspector cannot reach the app, so they talk to
//! it through egui's memory, the way `help::request` does: a menu entry
//! leaves a `LearnRequest`, the app takes it in the same frame; the app in turn
//! publishes what it is learning for the drawing code to find.

use std::sync::Arc;

use egui::{Context, Id, Painter, Rect, Stroke, StrokeKind, Ui};
use egui_phosphor::regular as icon;

use crate::engine::mappings::labels::{SetupNames, source_label, targets_of};
use crate::engine::mappings::model::TargetInfo;
use crate::engine::mappings::sources::SourceHub;
use crate::engine::mappings::{HandControl, Mapping, Target};
use crate::engine::types::SharedState;
use crate::theme;
use crate::widgets::setup_ui;

const REQUEST_ID: &str = "mapping_learn_request";
const LEARNING_ID: &str = "mapping_learning";
const HUB_ID: &str = "mapping_source_hub";
const NAMES_ID: &str = "mapping_setup_names";

// ---------------------------------------------------------------------------
// Requests and what is being learned
// ---------------------------------------------------------------------------

/// "Learn this target of this node", left by a menu entry.
#[derive(Clone)]
pub struct LearnRequest {
    pub node: SharedState,
    /// The node's name as the user sees it, for the banner.
    pub title: String,
    pub target: Target,
    /// A mapping whose source is to be replaced (its options stay), not added.
    pub replace: Option<u32>,
}

pub fn request_learn(ctx: &Context, node: &SharedState, title: &str, target: Target) {
    let request = LearnRequest { node: node.clone(), title: title.to_string(), target, replace: None };
    ctx.data_mut(|d| d.insert_temp(Id::new(REQUEST_ID), request));
}

/// Learn a new source for the mapping `id`, keeping its range and options.
pub fn request_relearn(ctx: &Context, node: &SharedState, title: &str, id: u32, target: Target) {
    let request = LearnRequest { node: node.clone(), title: title.to_string(), target, replace: Some(id) };
    ctx.data_mut(|d| d.insert_temp(Id::new(REQUEST_ID), request));
}

pub fn take_learn_request(ctx: &Context) -> Option<LearnRequest> {
    ctx.data_mut(|d| {
        let id = Id::new(REQUEST_ID);
        let request = d.get_temp::<LearnRequest>(id);
        d.remove::<LearnRequest>(id);
        request
    })
}

/// The learn that waits, as the drawing code needs to know it.
#[derive(Clone)]
pub struct Learning {
    pub node: SharedState,
    pub target: Target,
    /// The mapping whose source is being replaced, when it is a re-learn.
    pub replace: Option<u32>,
}

impl Learning {
    /// Whether drawing `setting` of `node` (or the whole node when `None`) is
    /// drawing what is being learned.
    pub fn concerns(&self, node: &SharedState, setting: Option<&str>) -> bool {
        Arc::ptr_eq(&self.node, node)
            && match setting {
                None => true,
                Some(name) => matches!(&self.target, Target::Setting { name: n } if n == name),
            }
    }
}

/// The app says every frame what it is learning (nothing when it is not).
pub fn publish_learning(ctx: &Context, learning: Option<Learning>) {
    let id = Id::new(LEARNING_ID);
    ctx.data_mut(|d| match learning {
        Some(l) => d.insert_temp(id, l),
        None => {
            d.remove::<Learning>(id);
        }
    });
}

pub fn learning(ctx: &Context) -> Option<Learning> {
    ctx.data(|d| d.get_temp::<Learning>(Id::new(LEARNING_ID)))
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// Hand the sources to egui's memory once, so a list far from the app can ask
/// for the names of what drives a setting.
pub fn install_sources(ctx: &Context, hub: SourceHub) {
    ctx.data_mut(|d| d.insert_temp(Id::new(HUB_ID), hub));
}

/// What the setup calls the controllers and DMX inputs, captured at most once
/// per pass (it locks the controllers and the DMX hub). Without installed
/// sources, which is the case in tests, nothing has a name.
pub fn names(ctx: &Context) -> Arc<SetupNames> {
    let pass = ctx.cumulative_pass_nr();
    let id = Id::new(NAMES_ID);
    if let Some((at, names)) = ctx.data(|d| d.get_temp::<(u64, Arc<SetupNames>)>(id))
        && at == pass
    {
        return names;
    }
    let names = Arc::new(ctx.data(|d| d.get_temp::<SourceHub>(Id::new(HUB_ID))).map(|hub| SetupNames::capture(&hub)).unwrap_or_default());
    ctx.data_mut(|d| d.insert_temp(id, (pass, names.clone())));
    names
}

// ---------------------------------------------------------------------------
// The context-menu entries
// ---------------------------------------------------------------------------

/// What a node's "Learn mapping" menu offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LearnEntries {
    Nothing,
    /// One obvious target: a plain "Learn mapping". `others` are its other
    /// settings, offered below.
    Direct { target: Target, others: Vec<Target> },
    /// Several targets: hand controls first, then settings.
    Choose { hands: Vec<Target>, settings: Vec<Target> },
}

/// What a menu or an LED is about: the whole node, what its corner stands for,
/// one setting (its row in the inspector, a setting pinned on the Desk), one
/// hand control (a cell of a group) or one mapping (a row of a list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope<'a> {
    /// Everything the node offers: the context menus.
    Node,
    /// Its settings and the hand controls whose cell has no LED of its own.
    Corner,
    Setting(&'a str),
    Hand(&'a str),
    One(u32),
}

/// A hand control that is drawn as a cell with an LED of its own.
fn is_cell(target: &Target, hands: &[HandControl]) -> bool {
    matches!(target, Target::Hand { name } if hands.iter().any(|h| h.cell && h.name == *name))
}

impl Scope<'_> {
    /// Whether a target belongs to what the scope is about (`One` goes by the
    /// mapping's id instead, see `covers`).
    pub fn covers_target(&self, target: &Target, hands: &[HandControl]) -> bool {
        match self {
            Scope::Node => true,
            Scope::Corner => !is_cell(target, hands),
            Scope::Setting(name) => matches!(target, Target::Setting { name: n } if n == name),
            Scope::Hand(name) => matches!(target, Target::Hand { name: n } if n == name),
            Scope::One(_) => false,
        }
    }

    pub fn covers(&self, m: &Mapping, hands: &[HandControl]) -> bool {
        match self {
            Scope::One(id) => m.id == *id,
            _ => self.covers_target(&m.target, hands),
        }
    }
}

/// What a node offers that a scope is about.
pub fn offered_for(shared: &crate::engine::types::NodeSharedState, scope: Scope) -> Vec<TargetInfo> {
    let mut offered = targets_of(shared);
    offered.retain(|t| !matches!(scope, Scope::Corner) || !is_cell(&t.target, &shared.hand_controls));
    offered
}

/// Which entries a node gets. A node with exactly one control (a Fader, a
/// Button) has an obvious target; a setting's or a cell's own menu has only
/// that. A menu of the whole node cannot tell which cell of a group was under
/// the pointer, so there a group offers its controls to choose from; a cell's
/// LED knows which one it is.
pub fn plan(offered: &[TargetInfo], scope: Scope) -> LearnEntries {
    if let Scope::Setting(_) | Scope::Hand(_) = scope {
        return match offered.iter().find(|t| scope.covers_target(&t.target, &[])) {
            Some(t) => LearnEntries::Direct { target: t.target.clone(), others: Vec::new() },
            None => LearnEntries::Nothing,
        };
    }
    // A mapping's scope is turned into its target's by `entries` first.
    if let Scope::One(_) = scope {
        return LearnEntries::Nothing;
    }
    let (hands, settings): (Vec<Target>, Vec<Target>) =
        offered.iter().map(|t| t.target.clone()).partition(|t| matches!(t, Target::Hand { .. }));
    match (hands.len(), settings.len()) {
        (0, 0) => LearnEntries::Nothing,
        (1, _) => LearnEntries::Direct { target: hands[0].clone(), others: settings },
        _ => LearnEntries::Choose { hands, settings },
    }
}

fn learn_hover(target: &Target) -> String {
    format!("Press a key, move a controller or a DMX channel to drive {}. Esc cancels.", target.name())
}

/// The mappings of a node as menu rows: the source, optionally the target, a
/// "learn again" and a small X. Returns true when one was acted on.
fn existing_rows(ui: &mut Ui, node: &SharedState, title: &str, rows: &[&Mapping], names: &SetupNames, with_target: bool) -> bool {
    let mut done = false;
    for m in rows {
        ui.horizontal(|ui| {
            ui.colored_label(theme::MAPPING, icon::PLUGS_CONNECTED);
            let label = source_label(&m.source, names);
            let color = if label.missing { theme::SEM_WARNING } else { theme::TEXT };
            let text = if with_target { format!("{}  {}  {}", label.text, icon::ARROW_RIGHT, m.target.name()) } else { label.text };
            ui.colored_label(color, text);
            if ui.small_button(icon::ARROWS_CLOCKWISE).on_hover_text("Learn another source for this mapping; the range and options stay").clicked() {
                request_relearn(ui.ctx(), node, title, m.id, m.target.clone());
                done = true;
            }
            if setup_ui::delete_button(ui, "Remove this mapping") {
                node.lock().remove_mapping(m.id);
                done = true;
            }
        });
    }
    done
}

/// The "Learn mapping" entries for one node, to be put into any menu. A
/// choice is carried out here (a request for the app, or a removal); the
/// result is true when the menu should close.
pub fn learn_entries(ui: &mut Ui, node: &SharedState, title: &str, scope: Scope) -> bool {
    entries(ui, node, title, scope, false)
}

/// The same entries for an LED's popover, which lists every mapping the LED
/// stands for (a context menu lists only those of the target it offers).
pub fn popover_entries(ui: &mut Ui, node: &SharedState, title: &str, scope: Scope) -> bool {
    entries(ui, node, title, scope, true)
}

fn entries(ui: &mut Ui, node: &SharedState, title: &str, scope: Scope, all_rows: bool) -> bool {
    let (offered, mappings, hands) = {
        let shared = node.lock();
        (offered_for(&shared, scope), shared.mappings.clone(), shared.hand_controls.clone())
    };
    // A row's own scope is about its mapping, and offers its target again.
    let only = if let Scope::One(id) = scope { Some(id) } else { None };
    let own_target = only.and_then(|id| mappings.iter().find(|m| m.id == id)).map(|m| m.target.clone());
    let scope = match &own_target {
        Some(Target::Setting { name }) => Scope::Setting(name),
        Some(Target::Hand { name }) => Scope::Hand(name),
        None => scope,
    };
    let plan = plan(&offered, scope);
    let rows: Vec<&Mapping> = mappings
        .iter()
        .filter(|m| match (only, all_rows, &plan) {
            (Some(id), _, _) => m.id == id,
            (None, true, _) => scope.covers(m, &hands),
            (None, false, LearnEntries::Direct { target, .. }) => m.target == *target,
            (None, false, LearnEntries::Choose { .. }) => true,
            (None, false, LearnEntries::Nothing) => false,
        })
        .collect();
    let with_target = match scope {
        Scope::Setting(_) | Scope::Hand(_) | Scope::One(_) => false,
        Scope::Node | Scope::Corner => all_rows || !matches!(plan, LearnEntries::Direct { .. }),
    };
    let names = names(ui.ctx());
    let mut done = existing_rows(ui, node, title, &rows, &names, with_target);
    let mut chosen: Option<Target> = None;
    match plan {
        LearnEntries::Nothing => {}
        LearnEntries::Direct { target, others } => {
            let caption = if mappings.iter().any(|m| m.target == target) { "Add another mapping" } else { "Learn mapping" };
            if ui.button(caption).on_hover_text(learn_hover(&target)).clicked() {
                chosen = Some(target);
            }
            if !others.is_empty() {
                choose_from(ui, "Learn mapping for a setting", &[], &others, &mappings, &mut chosen);
            }
        }
        LearnEntries::Choose { hands, settings } => {
            choose_from(ui, "Learn mapping", &hands, &settings, &mappings, &mut chosen);
        }
    }
    if let Some(target) = chosen {
        request_learn(ui.ctx(), node, title, target);
        done = true;
    }
    done
}

/// An inline, collapsed list of targets: not a pop-up menu, because the
/// canvas's own menus close when a click lands outside them.
fn choose_from(
    ui: &mut Ui,
    caption: &str,
    hands: &[Target],
    settings: &[Target],
    mappings: &[Mapping],
    chosen: &mut Option<Target>,
) {
    egui::CollapsingHeader::new(caption).id_salt(("learn_targets", caption)).default_open(false).show(ui, |ui| {
        for (n, group) in [hands, settings].into_iter().enumerate() {
            if n == 1 && !hands.is_empty() && !group.is_empty() {
                ui.separator();
            }
            for target in group {
                let count = mappings.iter().filter(|m| m.target == *target).count();
                let text = if count == 0 { target.name().to_string() } else { format!("{} ({count} mapped)", target.name()) };
                if ui.button(text).on_hover_text(learn_hover(target)).clicked() {
                    *chosen = Some(target.clone());
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// A pulsing frame around the thing that waits for its source. It breathes at
/// about 1.2 Hz and asks for repaints, so it keeps moving on an idle canvas.
pub fn paint_pulse(ctx: &Context, painter: &Painter, rect: Rect, radius: f32, zoom: f32) {
    let t = ctx.input(|i| i.time);
    let env = 0.5 + 0.5 * (t * 1.2 * std::f64::consts::TAU).sin() as f32;
    let outer = rect.expand((3.0 + 4.0 * env) * zoom.max(0.5));
    painter.rect_filled(outer, radius + 4.0, theme::MAPPING.linear_multiply(0.06 + 0.16 * env));
    painter.rect_stroke(
        outer,
        radius + 4.0,
        Stroke::new(2.0_f32 * zoom.max(0.75), theme::MAPPING.linear_multiply(0.45 + 0.55 * env)),
        StrokeKind::Outside,
    );
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::model::TargetKind;
    use egui::Vec2;

    fn setting(name: &str) -> TargetInfo {
        TargetInfo { target: Target::Setting { name: name.into() }, kind: TargetKind::Float }
    }

    fn hand(name: &str) -> TargetInfo {
        TargetInfo { target: Target::Hand { name: name.into() }, kind: TargetKind::Level }
    }

    #[test]
    fn a_node_with_one_control_has_a_direct_entry_and_keeps_its_settings_below() {
        let offered = [setting("Rate"), hand("value")];
        assert_eq!(
            plan(&offered, Scope::Node),
            LearnEntries::Direct {
                target: Target::Hand { name: "value".into() },
                others: vec![Target::Setting { name: "Rate".into() }]
            }
        );
    }

    #[test]
    fn a_group_offers_its_controls_before_its_settings() {
        let offered = [setting("Rate"), hand("fader 1"), hand("fader 2")];
        match plan(&offered, Scope::Node) {
            LearnEntries::Choose { hands, settings } => {
                assert_eq!(hands.len(), 2);
                assert_eq!(settings, vec![Target::Setting { name: "Rate".into() }]);
            }
            other => panic!("expected a choice, got {other:?}"),
        }
    }

    #[test]
    fn a_node_with_only_settings_lets_the_user_choose() {
        assert!(matches!(plan(&[setting("A")], Scope::Node), LearnEntries::Choose { .. }));
        assert_eq!(plan(&[], Scope::Node), LearnEntries::Nothing);
    }

    #[test]
    fn a_pinned_setting_is_the_obvious_target_and_one_the_node_lacks_is_not() {
        let offered = [setting("Rate"), hand("fader 1"), hand("fader 2")];
        let rate = Target::Setting { name: "Rate".into() };
        assert_eq!(plan(&offered, Scope::Setting("Rate")), LearnEntries::Direct { target: rate, others: Vec::new() });
        assert_eq!(plan(&offered, Scope::Setting("Gone")), LearnEntries::Nothing);
    }

    #[test]
    fn a_request_left_in_memory_is_taken_once() {
        let ctx = Context::default();
        let node = crate::engine::types::new_shared_state(0, 0);
        request_learn(&ctx, &node, "Master", Target::Hand { name: "value".into() });
        let got = take_learn_request(&ctx).expect("a request");
        assert!(Arc::ptr_eq(&got.node, &node));
        assert_eq!((got.title.as_str(), got.target.name(), got.replace), ("Master", "value", None));
        request_relearn(&ctx, &node, "Master", 4, Target::Hand { name: "value".into() });
        assert_eq!(take_learn_request(&ctx).expect("a request").replace, Some(4));
        assert!(take_learn_request(&ctx).is_none());
    }

    /// Click at `at` over three frames of a panel that holds the menu entries
    /// of `node`, and say whether the menu asked to close.
    fn click_entries(ctx: &Context, node: &SharedState, at: egui::Pos2) -> bool {
        let mut closed = false;
        let events = [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            vec![],
        ];
        for events in events {
            let raw = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0))), ..Default::default() };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    closed |= learn_entries(ui, node, "Fader 1", Scope::Node);
                });
            });
        }
        closed
    }

    #[test]
    fn clicking_learn_mapping_in_a_menu_leaves_a_request_for_the_app() {
        let ctx = Context::default();
        let node = crate::engine::types::new_shared_state(0, 0);
        node.lock().hand_controls = vec![crate::engine::mappings::HandControl::level("value")];
        assert!(click_entries(&ctx, &node, egui::pos2(30.0, 20.0)), "the menu closes");
        let request = take_learn_request(&ctx).expect("the entry asked the app to learn");
        assert!(Arc::ptr_eq(&request.node, &node));
        assert_eq!((request.title.as_str(), request.target.name()), ("Fader 1", "value"));
    }

    #[test]
    fn what_is_learned_reaches_the_drawing_code_and_matches_by_node_and_setting() {
        let ctx = Context::default();
        let node = crate::engine::types::new_shared_state(0, 0);
        let other = crate::engine::types::new_shared_state(0, 0);
        assert!(learning(&ctx).is_none());
        publish_learning(&ctx, Some(Learning { node: node.clone(), target: Target::Setting { name: "Rate".into() }, replace: None }));
        let l = learning(&ctx).expect("published");
        assert!(l.concerns(&node, None) && l.concerns(&node, Some("Rate")));
        assert!(!l.concerns(&node, Some("Other")) && !l.concerns(&other, None));
        publish_learning(&ctx, None);
        assert!(learning(&ctx).is_none());
    }

    #[test]
    fn a_hand_control_counts_as_the_whole_node() {
        let node = crate::engine::types::new_shared_state(0, 0);
        let l = Learning { node: node.clone(), target: Target::Hand { name: "value".into() }, replace: None };
        assert!(l.concerns(&node, None));
        assert!(!l.concerns(&node, Some("value")), "a pinned setting cell is not a control");
    }

    fn group_node() -> SharedState {
        let node = crate::engine::types::new_shared_state(0, 0);
        node.lock().hand_controls = vec![HandControl::level("fader 1").in_cell(), HandControl::level("fader 2").in_cell()];
        node
    }

    #[test]
    fn a_cell_is_the_obvious_target_of_its_own_scope_where_the_whole_group_must_choose() {
        let offered = [setting("Rows"), hand("fader 1"), hand("fader 2")];
        let second = Target::Hand { name: "fader 2".into() };
        assert_eq!(plan(&offered, Scope::Hand("fader 2")), LearnEntries::Direct { target: second, others: Vec::new() });
        assert_eq!(plan(&offered, Scope::Hand("fader 9")), LearnEntries::Nothing);
        assert!(matches!(plan(&offered, Scope::Node), LearnEntries::Choose { .. }));
    }

    #[test]
    fn the_corner_stands_for_settings_and_plain_controls_but_not_for_cells() {
        let node = group_node();
        node.lock().current_params = vec![crate::engine::types::ParamDef::Int { name: "Rows".into(), value: 1, min: 1, max: 4 }];
        let hands = node.lock().hand_controls.clone();
        let rows = Target::Setting { name: "Rows".into() };
        let cell = Target::Hand { name: "fader 1".into() };
        assert!(Scope::Corner.covers_target(&rows, &hands) && !Scope::Corner.covers_target(&cell, &hands));
        assert!(Scope::Node.covers_target(&cell, &hands) && Scope::Hand("fader 1").covers_target(&cell, &hands));
        assert!(!Scope::Hand("fader 2").covers_target(&cell, &hands));
        let names: Vec<String> = offered_for(&node.lock(), Scope::Corner).into_iter().map(|t| t.target.name().to_string()).collect();
        assert_eq!(names, ["Rows"]);
        assert_eq!(offered_for(&node.lock(), Scope::Node).len(), 3);
    }

    /// Click at  in a panel holding the popover entries of the cell "fader 2"
    /// of a group whose two cells are mapped; the request that left, if any.
    fn click_popover_at(at: egui::Pos2) -> Option<LearnRequest> {
        let ctx = Context::default();
        let node = group_node();
        let q = crate::engine::mappings::Source::Key { key: "Q".into(), shift: false };
        node.lock().add_mapping(q.clone(), Target::Hand { name: "fader 1".into() });
        node.lock().add_mapping(q, Target::Hand { name: "fader 2".into() });
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0));
        let event = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(at)], vec![event(true)], vec![event(false)], vec![]] {
            let _ = ctx.run(egui::RawInput { events, screen_rect: Some(screen), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    popover_entries(ui, &node, "Faders", Scope::Hand("fader 2"));
                });
            });
        }
        take_learn_request(&ctx)
    }

    #[test]
    fn the_popover_of_a_cell_re_learns_the_mapping_of_that_cell_and_not_the_other() {
        // The row's buttons sit somewhere along the first line: find what a click there does.
        let requests: Vec<LearnRequest> = (0..120).filter_map(|x| click_popover_at(egui::pos2(8.0 + 2.0 * x as f32, 14.0))).collect();
        assert!(!requests.is_empty(), "a button of the row asked for something");
        assert!(requests.iter().all(|r| r.target.name() == "fader 2"), "only the cell's own mapping is in the popover");
        assert!(requests.iter().any(|r| r.replace == Some(2)), "Learn again keeps the mapping's id");
    }
}
