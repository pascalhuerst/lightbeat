//! The app's side of mappings that is not drawing: publishing the keys the UI
//! sees to the engine, and running a "Learn mapping" session.
//!
//! `update_mappings` runs first in every frame. `start_learn` is what a menu
//! entry or button calls; the result of the session lands in the node's mapping
//! list (`NodeSharedState::add_mapping`) without anyone drawing anything.

use eframe::egui;

use crate::LightBeatApp;
use crate::engine::mappings::Target;
use crate::engine::mappings::learn::{KeyPress, Learn};
use crate::engine::mappings::sources::KeyboardState;
use crate::engine::types::SharedState;

/// A learn waiting for the user: which node and target the result is for.
pub(crate) struct LearnSession {
    learn: Learn,
    node: SharedState,
    target: Target,
}

impl LearnSession {
    pub(crate) fn target(&self) -> &Target {
        &self.target
    }

    pub(crate) fn node(&self) -> &SharedState {
        &self.node
    }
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

impl LightBeatApp {
    /// Once per frame, before anything reacts to keys.
    pub(crate) fn update_mappings(&mut self, ctx: &egui::Context) {
        let presses = publish_keys(&self.sources.keyboard, ctx);
        let Some(session) = self.mapping_learn.as_mut() else { return };
        if presses.iter().any(|p| p.key == egui::Key::Escape.name()) {
            self.mapping_learn = None;
            return;
        }
        // A learn waits for something to move on a device: keep looking even
        // when nothing is happening on screen.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        let Some(found) = session.learn.poll(&presses, &mut self.input_controllers, &self.dmx_inputs) else { return };
        let session = self.mapping_learn.take().expect("polled just now");
        session.node.lock().add_mapping(found.source, session.target);
        if found.setup_changed {
            // The setup is saved when the undo snapshot step notices a change,
            // which it only looks for shortly after input from the user.
            self.last_interaction_time = ctx.input(|i| i.time);
        }
    }

    /// Wait for a key, a controller or a DMX channel, and map it to `target`
    /// of `node`. Replaces a learn that was already waiting.
    pub(crate) fn start_learn(&mut self, node: SharedState, target: Target) {
        let learn = Learn::start(&self.input_controllers.shared, &self.dmx_inputs);
        self.mapping_learn = Some(LearnSession { learn, node, target });
    }

    pub(crate) fn cancel_learn(&mut self) {
        self.mapping_learn = None;
    }
}
