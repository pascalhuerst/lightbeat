//! The app's side of mappings that is not drawing a node: publishing the keys
//! the UI sees to the engine, keeping mapped keys away from the shortcuts, and
//! running a "Learn mapping" session with its banner.
//!
//! `update_mappings` runs first in every frame. A menu entry anywhere (the
//! canvas, the Desk, the inspector) leaves a `LearnRequest` in egui's memory
//! (`widgets::mapping_ui`) and the app takes it from there; the result of a
//! session lands in the node's mapping list (`NodeSharedState::add_mapping`)
//! and in a note on the banner.

use std::collections::HashSet;

use eframe::egui;

use crate::LightBeatApp;
use crate::app::shortcuts;
use crate::app::view::View;
use crate::engine::mappings::labels::{SetupNames, source_label};
use crate::engine::mappings::learn::{KeyPress, Learn};
use crate::engine::mappings::sources::KeyboardState;
use crate::engine::mappings::{Source, Target};
use crate::engine::types::SharedState;
use crate::theme;
use crate::widgets::mapping_ui::{self, LearnRequest, Learning};
use crate::widgets::mapping_led;

/// How long the banner stays on what was just mapped.
const NOTE_SECS: f64 = 2.5;

/// A learn waiting for the user: which node and target the result is for.
pub(crate) struct LearnSession {
    learn: Learn,
    node: SharedState,
    /// What the user calls the node, for the banner.
    title: String,
    target: Target,
    /// A mapping whose source this learn replaces.
    replace: Option<u32>,
    /// The last thing pressed that cannot be a source, and why.
    rejected: Option<String>,
}

/// A session for a request, looking at the controllers and the DMX inputs as
/// they are now.
fn begin_session(
    request: LearnRequest,
    controllers: &crate::input_controller::SharedControllers,
    dmx: &crate::dmx_input::DmxInputHub,
    mqtt: &crate::mqtt::MqttHub,
) -> LearnSession {
    LearnSession {
        learn: Learn::start(controllers, dmx, mqtt),
        node: request.node,
        title: request.title,
        target: request.target,
        replace: request.replace,
        rejected: None,
    }
}

/// Put what was learned into the node: a new mapping, or the new source of
/// the one that is being learned again (its options stay). `None` when the
/// node no longer offers the target.
fn apply_learned(session: &LearnSession, source: &Source) -> Option<u32> {
    let mut shared = session.node.lock();
    match session.replace.filter(|r| shared.mappings.iter().any(|m| m.id == *r)) {
        Some(id) => {
            shared.edit_mapping(id, |m| m.source = source.clone());
            Some(id)
        }
        None => shared.add_mapping(source.clone(), session.target.clone()),
    }
}

/// What the banner says after a mapping was made, until `until` (egui time).
pub(crate) struct MappingNote {
    text: String,
    until: f64,
}

/// Hand this frame's key events to the engine and return the presses (the
/// ones a learn may take: no repeats, no Ctrl, Alt or Command shortcuts). A
/// text field that has the keyboard, or a window without focus, means keys
/// are not for the mappings and every key counts as released.
pub(crate) fn publish_keys(keyboard: &KeyboardState, ctx: &egui::Context) -> Vec<KeyPress> {
    let typing = ctx.wants_keyboard_input();
    ctx.input(|i| {
        if !i.focused || typing {
            keyboard.release_all();
            return Vec::new();
        }
        let mut presses = Vec::new();
        for event in &i.events {
            let egui::Event::Key { key, pressed, repeat, modifiers, .. } = event else { continue };
            if !*pressed {
                keyboard.release(key.name());
            } else if !*repeat && !modifiers.ctrl && !modifiers.alt && !modifiers.command {
                keyboard.press(key.name(), modifiers.shift);
                presses.push(KeyPress { key: key.name().to_string(), shift: modifiers.shift });
            }
        }
        presses
    })
}

/// Whether a key event belongs to the mappings and so must not reach the
/// shortcuts: any plain key while a learn waits (it is the answer), otherwise
/// the keys some mapping has as its source, with the same Shift state. Ctrl,
/// Alt and Command combinations are never mappable and stay shortcuts.
pub(crate) fn belongs_to_mappings(key: egui::Key, modifiers: &egui::Modifiers, learning: bool, mapped: &HashSet<(String, bool)>) -> bool {
    if modifiers.ctrl || modifiers.alt || modifiers.command {
        return false;
    }
    learning || mapped.contains(&(key.name().to_string(), modifiers.shift))
}

/// Take those key events out of this frame's input, so that every widget and
/// shortcut that reads it afterwards never sees them.
fn hold_back_keys(ctx: &egui::Context, learning: bool, mapped: &HashSet<(String, bool)>) {
    if !learning && mapped.is_empty() {
        return;
    }
    ctx.input_mut(|i| {
        let mut taken = Vec::new();
        i.events.retain(|e| match e {
            egui::Event::Key { key, modifiers, .. } if belongs_to_mappings(*key, modifiers, learning, mapped) => {
                taken.push(*key);
                false
            }
            _ => true,
        });
        for key in taken {
            i.keys_down.remove(&key);
        }
    });
}

/// "Ctrl+Shift+Q": a key with the modifiers of a press.
fn describe_press(key: egui::Key, m: &egui::Modifiers) -> String {
    let mut text = String::new();
    for (on, name) in [(m.ctrl || m.command, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift")] {
        if on {
            text.push_str(name);
            text.push('+');
        }
    }
    text + key.name()
}

/// Why the first press of a frame cannot be a source, if it cannot: a
/// combination with Ctrl, Alt or Command is a shortcut; F1, Tab and Esc keep
/// their meaning.
pub(crate) fn rejection(events: &[egui::Event]) -> Option<String> {
    events.iter().find_map(|e| {
        let egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } = e else { return None };
        if modifiers.ctrl || modifiers.alt || modifiers.command {
            return Some(format!("{} is a shortcut and cannot be a source. Plain keys and Shift with a key can.", describe_press(*key, modifiers)));
        }
        match key {
            egui::Key::F1 => Some("F1 opens the help and cannot be a source.".to_string()),
            egui::Key::Tab => Some("Tab switches between the Patch and the Desk and cannot be a source.".to_string()),
            _ => None,
        }
    })
}

/// What the banner says in Map mode while nothing waits.
const MAP_MODE_TEXT: &str = "Map mode. Click a ring on a control or a setting, then press a key, move a controller or a DMX channel, or flip an MQTT switch. Esc leaves.";

/// Said next to the banner on a locked Desk, where the rings do nothing.
const UNLOCK_TEXT: &str = "Unlock the Desk to map.";

/// "Learning Master: value. Press a key, move a controller or a DMX channel, or flip an MQTT switch. Esc cancels."
/// In Map mode it starts with "Map mode." and the next control can be clicked after.
pub(crate) fn banner_text(title: &str, target: &Target, map_mode: bool) -> String {
    let lead = if map_mode { "Map mode. " } else { "" };
    format!("{lead}Learning {title}: {}. Press a key, move a controller or a DMX channel, or flip an MQTT switch. Esc cancels.", target.name())
}

/// What the banner says when a mapping was made. `also` are the other
/// targets the same source already drives ("Master: value"); `shortcut` is
/// what a key took over from the app.
pub(crate) fn learned_text(title: &str, target: &Target, source: &str, also: &[String], shortcut: Option<&str>) -> String {
    let mut text = format!("Mapped {source} to {title}: {}", target.name());
    if !also.is_empty() {
        text.push_str(&format!(". {source} also drives {}", also.join(", ")));
    }
    if let Some(what) = shortcut {
        text.push_str(&format!(". This key no longer does \"{what}\" in this project"));
    }
    text.push('.');
    text
}

impl LightBeatApp {
    /// Once per frame, before anything reacts to keys.
    pub(crate) fn update_mappings(&mut self, ctx: &egui::Context) {
        mapping_ui::publish_learning(
            ctx,
            self.mapping_learn.as_ref().map(|s| Learning { node: s.node.clone(), target: s.target.clone(), replace: s.replace }),
        );
        if let Some(request) = mapping_ui::take_learn_request(ctx) {
            self.start_learn(request);
        }
        // Esc leaves Map mode when it is not already doing something else: a
        // learn that waits takes it, and so does an LED's popover.
        if self.map_mode
            && self.mapping_learn.is_none()
            && !mapping_led::popover_open(ctx)
            && !ctx.wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.map_mode = false;
        }
        let mut presses = publish_keys(&self.sources.keyboard, ctx);
        let typing = ctx.wants_keyboard_input();
        let learning = self.mapping_learn.is_some() && !typing;
        // The keys some mapping owns are kept from the shortcuts, and the LEDs
        // learn which nodes have mappings at all. The index is cached in the
        // graph against a fingerprint, so this frame only pays for the fingerprint.
        let index = self.graph.mapping_index();
        let mapped = if typing { HashSet::new() } else { index.keys.clone() };
        mapping_led::publish(
            ctx,
            mapping_led::Global {
                show: self.config.show_mapping_tags,
                map_mode: self.map_mode,
                mapped: Some(index.mapped.clone()),
                learning: self.mapping_learn.as_ref().map(|s| std::sync::Arc::as_ptr(&s.node) as usize),
            },
        );
        let problem = learning.then(|| ctx.input(|i| rejection(&i.events))).flatten();
        hold_back_keys(ctx, learning, &mapped);

        let Some(session) = self.mapping_learn.as_mut() else { return };
        if !self.graph.has_node_state(&session.node) {
            // The project was closed or replaced (open, new, undo): there is
            // nothing left to map to.
            self.mapping_learn = None;
            return;
        }
        if presses.iter().any(|p| p.key == egui::Key::Escape.name()) {
            self.mapping_learn = None;
            return;
        }
        presses.retain(|p| p.key != egui::Key::F1.name() && p.key != egui::Key::Tab.name());
        if problem.is_some() {
            session.rejected = problem;
        }
        // A learn waits for something to move on a device: keep looking even
        // when nothing is happening on screen.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        let Some(found) = session.learn.poll(&presses, &mut self.input_controllers, &self.dmx_inputs, &self.mqtt) else { return };
        let session = self.mapping_learn.take().expect("polled just now");
        let id = apply_learned(&session, &found.source);
        if found.setup_changed {
            // The setup is saved when the undo snapshot step notices a change,
            // which it only looks for shortly after input from the user.
            self.last_interaction_time = ctx.input(|i| i.time);
        }
        let now = ctx.input(|i| i.time);
        let text = match id {
            None => format!("{} no longer offers {}. Nothing was mapped.", session.title, session.target.name()),
            Some(id) => self.describe_learned(&session, &found.source, id),
        };
        self.mapping_note = Some(MappingNote { text, until: now + NOTE_SECS });
        self.graph.select_node_state(&session.node);
    }

    /// The words for a mapping that was just made, with what else its source
    /// drives and which shortcut it took over.
    fn describe_learned(&mut self, session: &LearnSession, source: &Source, id: u32) -> String {
        // Taken afresh: a controller input learned a moment ago has a name now.
        let names = SetupNames::capture(&self.sources);
        let label = source_label(source, &names).text;
        let also: Vec<String> = self
            .graph
            .mapping_index()
            .rows
            .iter()
            .filter(|r| r.mapping.source == *source && !(std::sync::Arc::ptr_eq(&r.shared, &session.node) && r.mapping.id == id))
            .map(|r| format!("{}: {}", r.node_title, r.mapping.target.name()))
            .collect();
        let shortcut = match source {
            Source::Key { key, shift } => shortcuts::plain_shortcut(key, *shift),
            _ => None,
        };
        learned_text(&session.title, &session.target, &label, &also, shortcut)
    }

    /// Wait for a key, a controller, a DMX channel or an MQTT topic, and map it to the
    /// request's target. Replaces a learn that was already waiting.
    pub(crate) fn start_learn(&mut self, request: LearnRequest) {
        self.mapping_note = None;
        self.mapping_learn = Some(begin_session(request, &self.input_controllers.shared, &self.dmx_inputs, &self.mqtt));
    }

    pub(crate) fn cancel_learn(&mut self) {
        self.mapping_learn = None;
    }

    /// The banner over the canvas or the Desk while a learn waits, and for a
    /// moment after it made a mapping. `area` is where the canvas is.
    pub(crate) fn show_mapping_banner(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let now = ctx.input(|i| i.time);
        if self.mapping_note.as_ref().is_some_and(|n| n.until <= now) {
            self.mapping_note = None;
        }
        let map_mode = self.map_mode;
        let waiting = self.mapping_learn.as_ref().map(|s| (banner_text(&s.title, &s.target, map_mode), s.rejected.clone()));
        let note = self.mapping_note.as_ref().map(|n| (n.text.clone(), n.until));
        if waiting.is_none() && note.is_none() && !map_mode {
            return;
        }
        let locked = map_mode && self.view == View::Desk && self.graph.desk().locked;
        let mut leave_map_mode = false;
        let mut cancel = false;
        egui::Area::new(egui::Id::new("mapping_banner"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(egui::pos2(area.center().x, area.min.y + 8.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::OVERLAY_BG)
                    .stroke(egui::Stroke::new(1.5_f32, theme::MAPPING))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width((area.width() - 48.0).max(240.0));
                        if let Some((text, rejected)) = &waiting {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(theme::MAPPING, egui_phosphor::regular::PLUGS_CONNECTED);
                                ui.label(text);
                                if ui.button("Cancel").clicked() {
                                    cancel = true;
                                }
                            });
                            if let Some(why) = rejected {
                                ui.colored_label(theme::SEM_WARNING, why);
                            }
                        } else if let Some((text, until)) = &note {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(theme::MAPPING, egui_phosphor::regular::CHECK_CIRCLE);
                                ui.label(text);
                            });
                            ctx.request_repaint_after(std::time::Duration::from_secs_f64((until - now).max(0.0)));
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(theme::MAPPING, egui_phosphor::regular::PLUGS_CONNECTED);
                                ui.label(MAP_MODE_TEXT);
                            });
                        }
                        if map_mode {
                            ui.horizontal(|ui| {
                                if locked {
                                    ui.colored_label(theme::SEM_WARNING, UNLOCK_TEXT);
                                }
                                if ui.button("Leave Map mode").clicked() {
                                    leave_map_mode = true;
                                }
                            });
                        }
                    });
            });
        if cancel {
            self.cancel_learn();
        }
        if leave_map_mode {
            self.map_mode = false;
        }
    }

    /// Map mode on or off. Switching it on opens the Mappings window, so that
    /// what is being made can be seen; switching it off leaves it open.
    pub(crate) fn set_map_mode(&mut self, on: bool) {
        if on && !self.map_mode {
            self.mappings_window.open = true;
        }
        self.map_mode = on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers};

    fn key_event(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn mapped(keys: &[(&str, bool)]) -> HashSet<(String, bool)> {
        keys.iter().map(|(k, s)| (k.to_string(), *s)).collect()
    }

    /// One frame of egui with `events`, the keys held back as the app does,
    /// and what the shortcuts of that frame would see.
    fn frame(events: Vec<Event>, learning: bool, mapped: &HashSet<(String, bool)>, keys: &[Key]) -> Vec<bool> {
        let ctx = egui::Context::default();
        let raw = egui::RawInput { events, focused: true, ..Default::default() };
        let mut seen = Vec::new();
        let _ = ctx.run(raw, |ctx| {
            hold_back_keys(ctx, learning, mapped);
            seen = keys.iter().map(|k| ctx.input(|i| i.key_pressed(*k))).collect();
        });
        seen
    }

    #[test]
    fn a_mapped_key_does_not_reach_its_shortcut() {
        let m = mapped(&[("F", false), ("H", false)]);
        let seen = frame(vec![key_event(Key::F, Modifiers::NONE)], false, &m, &[Key::F, Key::M]);
        assert_eq!(seen, [false, false], "F is the mapping's now");
        let seen = frame(vec![key_event(Key::M, Modifiers::NONE)], false, &m, &[Key::F, Key::M]);
        assert_eq!(seen, [false, true], "M is nobody's: the shortcut works");
    }

    #[test]
    fn the_shift_state_must_match() {
        let m = mapped(&[("F", true)]);
        assert_eq!(frame(vec![key_event(Key::F, Modifiers::NONE)], false, &m, &[Key::F]), [true]);
        assert_eq!(frame(vec![key_event(Key::F, Modifiers::SHIFT)], false, &m, &[Key::F]), [false]);
    }

    #[test]
    fn combinations_with_ctrl_alt_or_command_are_never_held_back() {
        let m = mapped(&[("D", false), ("S", false)]);
        for modifiers in [Modifiers::CTRL, Modifiers::ALT, Modifiers::COMMAND] {
            assert_eq!(frame(vec![key_event(Key::D, modifiers)], false, &m, &[Key::D]), [true]);
        }
    }

    #[test]
    fn while_a_learn_waits_every_plain_key_is_the_answer_and_no_shortcut() {
        let none = HashSet::new();
        assert_eq!(frame(vec![key_event(Key::H, Modifiers::NONE)], true, &none, &[Key::H]), [false]);
        assert_eq!(frame(vec![key_event(Key::Delete, Modifiers::NONE)], true, &none, &[Key::Delete]), [false]);
        assert_eq!(frame(vec![key_event(Key::S, Modifiers::COMMAND)], true, &none, &[Key::S]), [true], "Ctrl+S still saves");
    }

    #[test]
    fn a_held_mapped_key_is_not_down_for_the_pan_shortcut_either() {
        let ctx = egui::Context::default();
        let m = mapped(&[("Space", false)]);
        let raw = egui::RawInput { events: vec![key_event(Key::Space, Modifiers::NONE)], focused: true, ..Default::default() };
        let mut down = true;
        let _ = ctx.run(raw, |ctx| {
            hold_back_keys(ctx, false, &m);
            down = ctx.input(|i| i.key_down(Key::Space));
        });
        assert!(!down);
    }

    fn fader_state() -> SharedState {
        let node = crate::engine::types::new_shared_state(1, 1);
        node.lock().hand_controls = vec![crate::engine::mappings::HandControl::level("value")];
        node
    }

    fn session_for(node: &SharedState, replace: Option<u32>) -> LearnSession {
        let ctx = egui::Context::default();
        let mut request = LearnRequest { node: node.clone(), title: "Fader 1".into(), target: Target::Hand { name: "value".into() }, replace };
        // The way a menu leaves it and the app picks it up.
        mapping_ui::request_learn(&ctx, &request.node, &request.title, request.target.clone());
        let taken = mapping_ui::take_learn_request(&ctx).expect("left by the menu");
        request.replace = replace;
        assert!(std::sync::Arc::ptr_eq(&taken.node, &request.node) && taken.target == request.target);
        begin_session(request, &Default::default(), &crate::dmx_input::DmxInputHub::idle(), &crate::mqtt::MqttHub::idle())
    }

    #[test]
    fn a_request_from_a_menu_becomes_a_session_for_that_node_and_target() {
        let node = fader_state();
        let session = session_for(&node, None);
        assert!(std::sync::Arc::ptr_eq(&session.node, &node));
        assert_eq!((session.title.as_str(), session.target.name()), ("Fader 1", "value"));
    }

    #[test]
    fn what_is_learned_is_added_or_replaces_the_source_and_keeps_the_options() {
        let node = fader_state();
        let q = Source::Key { key: "Q".into(), shift: false };
        let w = Source::Key { key: "W".into(), shift: false };
        let id = apply_learned(&session_for(&node, None), &q).expect("offered");
        node.lock().edit_mapping(id, |m| {
            m.min = 0.25;
            m.max = 0.75;
        });
        assert_eq!(apply_learned(&session_for(&node, Some(id)), &w), Some(id));
        let list = node.lock().mappings.clone();
        assert_eq!(list.len(), 1, "replaced, not added");
        assert_eq!((list[0].source.clone(), list[0].min, list[0].max), (w.clone(), 0.25, 0.75));
        // The mapping it was to replace is gone: it becomes a new one.
        assert_ne!(apply_learned(&session_for(&node, Some(99)), &q), Some(99));
        assert_eq!(node.lock().mappings.len(), 2);
    }

    #[test]
    fn what_cannot_be_a_source_says_why() {
        let combo = rejection(&[key_event(Key::Q, Modifiers::CTRL | Modifiers::SHIFT)]).expect("a combination");
        assert!(combo.starts_with("Ctrl+Shift+Q is a shortcut"), "{combo}");
        assert!(rejection(&[key_event(Key::F1, Modifiers::NONE)]).unwrap().contains("help"));
        assert!(rejection(&[key_event(Key::Tab, Modifiers::NONE)]).unwrap().contains("Desk"));
        assert!(rejection(&[key_event(Key::Q, Modifiers::NONE)]).is_none());
        assert!(rejection(&[key_event(Key::Q, Modifiers::SHIFT)]).is_none());
    }

    #[test]
    fn the_banner_and_the_note_say_what_happened() {
        let target = Target::Hand { name: "value".into() };
        assert_eq!(
            banner_text("Fader 1", &target, false),
            "Learning Fader 1: value. Press a key, move a controller or a DMX channel, or flip an MQTT switch. Esc cancels."
        );
        assert_eq!(
            banner_text("Fader 1", &target, true),
            "Map mode. Learning Fader 1: value. Press a key, move a controller or a DMX channel, or flip an MQTT switch. Esc cancels."
        );
        assert_eq!(learned_text("Fader 1", &target, "Key Q", &[], None), "Mapped Key Q to Fader 1: value.");
        assert_eq!(
            learned_text("Fader 1", &target, "Key F", &["Master: value".into()], Some("fit the view")),
            "Mapped Key F to Fader 1: value. Key F also drives Master: value. This key no longer does \"fit the view\" in this project."
        );
    }
}
