//! The parts of "Learn mapping" that many places on screen share: the request
//! a menu leaves for the app, what is being learned (for the pulsing frame),
//! the entries every context menu offers, the tag on a mapped control and the
//! setup names the labels are made from.
//!
//! The graph, the Desk and the inspector cannot reach the app, so they talk to
//! it through egui's memory, the way `help::request` does: a menu entry
//! leaves a `LearnRequest`, the app takes it in the same frame; the app in turn
//! publishes what it is learning for the drawing code to find.

use std::sync::Arc;

use egui::{Context, Id, Painter, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use egui_phosphor::regular as icon;

use crate::engine::mappings::labels::{SetupNames, source_label, targets_of};
use crate::engine::mappings::sources::SourceHub;
use crate::engine::mappings::{Mapping, Source, Target};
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

/// What a menu is about: the whole node, or one setting of it (its row in the
/// inspector, a setting pinned on the Desk).
#[derive(Debug, Clone, Copy)]
pub enum Scope<'a> {
    Node,
    Setting(&'a str),
}

/// Which entries a node gets. A node with exactly one control (a Fader, a
/// Button) has an obvious target; a setting's own menu has only that setting.
/// The cells of a group are not told apart (the widget does not say which one
/// was under the pointer), so a group offers its controls to choose from.
pub fn plan(offered: &[crate::engine::mappings::model::TargetInfo], scope: Scope) -> LearnEntries {
    if let Scope::Setting(name) = scope {
        return match offered.iter().find(|t| matches!(&t.target, Target::Setting { name: n } if n == name)) {
            Some(t) => LearnEntries::Direct { target: t.target.clone(), others: Vec::new() },
            None => LearnEntries::Nothing,
        };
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

/// The mappings of a node as menu rows: the source, optionally the target,
/// and a small X. Returns true when one was removed.
fn existing_rows(ui: &mut Ui, node: &SharedState, rows: &[&Mapping], names: &SetupNames, with_target: bool) -> bool {
    let mut removed = false;
    for m in rows {
        ui.horizontal(|ui| {
            ui.colored_label(theme::MAPPING, icon::PLUGS_CONNECTED);
            let label = source_label(&m.source, names);
            let color = if label.missing { theme::SEM_WARNING } else { theme::TEXT };
            let text = if with_target { format!("{}  {}  {}", label.text, icon::ARROW_RIGHT, m.target.name()) } else { label.text };
            ui.colored_label(color, text);
            if setup_ui::delete_button(ui, "Remove this mapping") {
                node.lock().remove_mapping(m.id);
                removed = true;
            }
        });
    }
    removed
}

/// The "Learn mapping" entries for one node, to be put into any menu. A
/// choice is carried out here (a request for the app, or a removal); the
/// result is true when the menu should close.
pub fn learn_entries(ui: &mut Ui, node: &SharedState, title: &str, scope: Scope) -> bool {
    let (offered, mappings) = {
        let shared = node.lock();
        (targets_of(&shared), shared.mappings.clone())
    };
    let names = names(ui.ctx());
    let mut done = false;
    let mut chosen: Option<Target> = None;
    match plan(&offered, scope) {
        LearnEntries::Nothing => {}
        LearnEntries::Direct { target, others } => {
            let own: Vec<&Mapping> = mappings.iter().filter(|m| m.target == target).collect();
            done |= existing_rows(ui, node, &own, &names, false);
            let caption = if own.is_empty() { "Learn mapping" } else { "Add another mapping" };
            if ui.button(caption).on_hover_text(learn_hover(&target)).clicked() {
                chosen = Some(target);
            }
            if !others.is_empty() {
                choose_from(ui, "Learn mapping for a setting", &[], &others, &mappings, &mut chosen);
            }
        }
        LearnEntries::Choose { hands, settings } => {
            let all: Vec<&Mapping> = mappings.iter().collect();
            done |= existing_rows(ui, node, &all, &names, true);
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

/// The glyph of a list of sources: a keyboard when every one is a key.
fn tag_glyph(mappings: &[Mapping]) -> &'static str {
    if mappings.iter().all(|m| matches!(m.source, Source::Key { .. })) { icon::KEYBOARD } else { icon::SLIDERS_HORIZONTAL }
}

/// A round tag in the top right corner of `rect` for a node that has
/// mappings (only those of `setting` when one is given), with the list of them
/// on hover. It is painted over the chrome and does not take any room, so it
/// never changes a node's size. `salt` keeps the hover area of one node
/// apart where it is drawn in several places.
pub fn paint_tag(ui: &Ui, painter: &Painter, rect: Rect, node: &SharedState, setting: Option<&str>, zoom: f32, salt: &str) {
    let mappings: Vec<Mapping> = {
        let shared = node.lock();
        if shared.mappings.is_empty() {
            return;
        }
        shared
            .mappings
            .iter()
            .filter(|m| setting.is_none_or(|s| matches!(&m.target, Target::Setting { name } if name == s)))
            .cloned()
            .collect()
    };
    if mappings.is_empty() {
        return;
    }
    let size = 15.0 * zoom;
    let tag = Rect::from_min_size(egui::pos2(rect.max.x - size - 3.0 * zoom, rect.min.y + 3.0 * zoom), Vec2::splat(size));
    painter.circle_filled(tag.center(), size * 0.5, theme::MAPPING);
    painter.text(
        tag.center(),
        egui::Align2::CENTER_CENTER,
        tag_glyph(&mappings),
        egui::FontId::proportional(size * 0.7),
        theme::MAPPING_ON,
    );
    let id = Id::new(("mapping_tag", salt, Arc::as_ptr(node) as usize, setting));
    ui.interact(tag, id, Sense::hover()).on_hover_ui(|ui| {
        let names = names(ui.ctx());
        for m in &mappings {
            let label = source_label(&m.source, &names);
            ui.horizontal(|ui| {
                ui.colored_label(if label.missing { theme::SEM_WARNING } else { theme::MAPPING }, icon::PLUGS_CONNECTED);
                ui.label(format!("{}  {}  {}", label.text, icon::ARROW_RIGHT, m.target.name()));
            });
        }
    });
}

/// A small lime plug next to a setting that has mappings; hovering names
/// their sources.
pub fn setting_marker(ui: &mut Ui, mappings: &[&Mapping]) {
    if mappings.is_empty() {
        return;
    }
    let names = names(ui.ctx());
    ui.colored_label(theme::MAPPING, icon::PLUGS_CONNECTED).on_hover_ui(|ui| {
        for m in mappings {
            let label = source_label(&m.source, &names);
            ui.colored_label(if label.missing { theme::SEM_WARNING } else { theme::TEXT }, format!("Driven by {}", label.text));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::model::{TargetInfo, TargetKind};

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
        publish_learning(&ctx, Some(Learning { node: node.clone(), target: Target::Setting { name: "Rate".into() } }));
        let l = learning(&ctx).expect("published");
        assert!(l.concerns(&node, None) && l.concerns(&node, Some("Rate")));
        assert!(!l.concerns(&node, Some("Other")) && !l.concerns(&other, None));
        publish_learning(&ctx, None);
        assert!(learning(&ctx).is_none());
    }

    #[test]
    fn a_hand_control_counts_as_the_whole_node() {
        let node = crate::engine::types::new_shared_state(0, 0);
        let l = Learning { node: node.clone(), target: Target::Hand { name: "value".into() } };
        assert!(l.concerns(&node, None));
        assert!(!l.concerns(&node, Some("value")), "a pinned setting cell is not a control");
    }
}
