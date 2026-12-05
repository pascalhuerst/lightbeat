use crate::LightBeatApp;
use crate::theme;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

pub(crate) const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
pub(crate) const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
pub(crate) const QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
pub(crate) const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
pub(crate) const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
pub(crate) const BACK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft);
pub(crate) const FORWARD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight);
pub(crate) const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);

/// Ctrl+1..9 goes to a bookmark, Ctrl+Shift+1..9 stores the view in it.
/// Returns the slot (0 to 8) and whether it is to be stored. The physical key
/// counts too: with Shift held, the key of a layout that types "!" or a quote
/// on it arrives under another name.
pub(crate) fn bookmark_key(events: &[egui::Event]) -> Option<(usize, bool)> {
    const DIGITS: [Key; 9] =
        [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    events.iter().find_map(|e| {
        let egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers, .. } = e else { return None };
        if !modifiers.command || modifiers.alt {
            return None;
        }
        let slot = DIGITS.iter().position(|d| d == key || Some(*d) == *physical_key)?;
        Some((slot, modifiers.shift))
    })
}

/// The plain keys (no Ctrl, Alt or Command) the patch and the app react to, and
/// what each does. A key some mapping has as its source is taken from the
/// shortcut (`app::mappings`), which the learn says. Tab, F1 and Esc are not
/// here: they cannot be learned at all.
const PLAIN_KEYS: [(Key, &str); 17] = [
    (Key::F, "fit the view"),
    (Key::Home, "fit the view"),
    (Key::M, "show or hide the minimap"),
    (Key::H, "hide or show unused ports"),
    (Key::Delete, "delete the selection"),
    (Key::Backspace, "delete the selection"),
    (Key::Space, "pan with Space and drag"),
    (Key::F11, "full screen"),
    (Key::Num0, "connect ports in a row while drawing a wire"),
    (Key::Num2, "connect ports in a row while drawing a wire"),
    (Key::Num3, "connect ports in a row while drawing a wire"),
    (Key::Num4, "connect ports in a row while drawing a wire"),
    (Key::Num5, "connect ports in a row while drawing a wire"),
    (Key::Num6, "connect ports in a row while drawing a wire"),
    (Key::Num7, "connect ports in a row while drawing a wire"),
    (Key::Num8, "connect ports in a row while drawing a wire"),
    (Key::Num9, "connect ports in a row while drawing a wire"),
];

/// What the key does as a shortcut, by egui's name for it. Shift does not
/// change it: the shortcuts read the key whatever Shift says.
pub(crate) fn plain_shortcut(key: &str, _shift: bool) -> Option<&'static str> {
    PLAIN_KEYS.iter().find(|(k, _)| k.name() == key).map(|(_, what)| *what)
}

enum Keys {
    Shortcut(KeyboardShortcut),
    Text(&'static str),
}

const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const CTRL_D: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
const CTRL_C: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
const CTRL_V: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::V);

/// Only what the code does; keep in step with `widgets/nodes/graph/{mod,interact}.rs`.
fn sections() -> Vec<(&'static str, Vec<(Keys, &'static str)>)> {
    use Keys::{Shortcut, Text};
    vec![
        (
            "Application",
            vec![
                (Shortcut(SAVE), "Save the project and the setup"),
                (Shortcut(OPEN), "Open a project"),
                (Shortcut(QUIT), "Quit"),
                (Shortcut(UNDO), "Undo (project or setup, whichever changed last)"),
                (Shortcut(REDO), "Redo"),
                (Shortcut(REDO_Y), "Redo"),
                (Shortcut(FIND), "Find a node, frame, portal or stack on any level and jump to it"),
                (Text("Tab"), "Switch between the Patch and the Desk (not while typing)"),
                (Text("F1"), "Help for the selected node, live, with every port and setting explained; the topic index when no node is selected. F1 or Esc closes it"),
                (Text("F11"), "Full screen on or off"),
            ],
        ),
        (
            "Desk",
            vec![
                (Text("Lock (top bar of the Desk)"), "Only play: no moving, resizing or editing, and the side panels go away"),
                (Text("Click an item's title or frame"), "Select it; Ctrl or Shift adds it to the selection or takes it out"),
                (Text("Drag on empty Desk space"), "Select every item the band touches (Ctrl or Shift adds)"),
                (Text("Drag an item's title"), "Move it, or the whole selection if it is selected (snaps to the grid)"),
                (Text("Ctrl+A, Esc, Delete, arrow keys"), "On the Desk: select all items, clear the selection, take the selected items off the Desk, nudge them one grid cell"),
                (Text("Drag an item's corner"), "Resize it"),
                (Text("Double-click a page tab"), "Rename the page"),
                (Text("Right-click an item"), "Show it in the patch, fit it to its content, remove it from the Desk, or learn a mapping for it"),
            ],
        ),
        (
            "Canvas: view",
            vec![
                (Text("Mouse wheel"), "Zoom at the pointer"),
                (Text("Trackpad scroll"), "Pan"),
                (Text("Ctrl+scroll or pinch"), "Zoom"),
                (Text("Middle drag, Shift+drag or Space+drag"), "Pan"),
                (Text("F or Home"), "Fit the view to the selection, or to everything"),
                (Text("M"), "Show or hide the minimap"),
                (Text("Double-click empty canvas"), "Leave a subgraph"),
                (Text("Ctrl+1 to 9"), "Go to bookmark 1 to 9 (View, Bookmarks)"),
                (Text("Ctrl+Shift+1 to 9"), "Store the current level and view as that bookmark"),
                (Shortcut(BACK), "Back to the previous place (level and view); the mouse's back button too"),
                (Shortcut(FORWARD), "Forward again; the mouse's forward button too"),
            ],
        ),
        (
            "Canvas: nodes",
            vec![
                (Text("Click or drag in Add nodes"), "Add a node (a click adds it at the centre of the view)"),
                (Text("Right-click empty canvas"), "Quick add: type to find a node, Up/Down to choose, Enter to add"),
                (Text("Drag on empty canvas"), "Select; dragging left selects everything touched, right only what is fully inside"),
                (Text("Ctrl+click or Shift+click"), "Add to or remove from the selection"),
                (Text("Delete or Backspace"), "Delete the selection"),
                (Shortcut(CTRL_D), "Duplicate the selected nodes (a subgraph becomes another instance of the same definition)"),
                (Text("Ctrl+Shift+D"), "Duplicate with subgraphs as unique copies"),
                (Shortcut(CTRL_C), "Copy the selected nodes"),
                (Shortcut(CTRL_V), "Paste at the pointer"),
                (Text("H"), "Hide or show unused ports of the selected nodes"),
                (Text("Double-click a subgraph"), "Open it"),
                (Text("Double-click a Portal Receive"), "Go to its Portal Send"),
                (Text("Right-click a selected node or a port"), "More actions, among them Learn mapping: then press a key, move a controller or a DMX channel, or flip an MQTT switch (Esc cancels)"),
                (Text("Click the LED of a mapped node"), "Its mappings: learn again, remove, add another"),
                (Text("Map mode (View menu or status bar)"), "A ring on every control without a mapping: click one, then press a key or move a controller (Esc leaves)"),
            ],
        ),
        (
            "Canvas: wires",
            vec![
                (Text("Drag from a port"), "Draw a wire"),
                (Text("2 to 9, 0 while drawing"), "Connect that many ports in a row (0 = 10)"),
                (Text("Esc while drawing"), "Back to a single wire"),
            ],
        ),
    ]
}

impl LightBeatApp {
    pub(crate) fn show_shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = true;
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (title, rows) in sections() {
                        ui.add_space(4.0);
                        ui.colored_label(theme::TEXT_DIM, egui::RichText::new(title).strong());
                        egui::Grid::new(("shortcuts", title)).num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
                            for (keys, what) in rows {
                                let keys = match keys {
                                    Keys::Shortcut(s) => ctx.format_shortcut(&s),
                                    Keys::Text(t) => t.to_string(),
                                };
                                ui.label(egui::RichText::new(keys).monospace());
                                ui.label(what);
                                ui.end_row();
                            }
                        });
                    }
                });
            });
        self.show_shortcuts = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, physical: Option<Key>, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: physical, pressed: true, repeat: false, modifiers }
    }

    #[test]
    fn the_plain_keys_of_the_patch_are_named_for_the_learn_notice() {
        assert_eq!(plain_shortcut("F", false), Some("fit the view"));
        assert_eq!(plain_shortcut(Key::Num3.name(), false), Some("connect ports in a row while drawing a wire"));
        assert_eq!(plain_shortcut("Q", false), None);
        assert_eq!(plain_shortcut(Key::Tab.name(), false), None, "Tab cannot be learned, so it is not listed");
    }

    #[test]
    fn ctrl_digit_goes_and_ctrl_shift_digit_stores() {
        let ctrl = Modifiers::COMMAND;
        assert_eq!(bookmark_key(&[key(Key::Num3, None, ctrl)]), Some((2, false)));
        assert_eq!(bookmark_key(&[key(Key::Num9, None, ctrl.plus(Modifiers::SHIFT))]), Some((8, true)));
    }

    #[test]
    fn the_physical_key_counts_when_shift_renames_the_key() {
        let both = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        assert_eq!(bookmark_key(&[key(Key::Exclamationmark, Some(Key::Num1), both)]), Some((0, true)));
    }

    #[test]
    fn a_plain_digit_or_alt_is_not_a_bookmark() {
        assert_eq!(bookmark_key(&[key(Key::Num1, None, Modifiers::NONE)]), None);
        assert_eq!(bookmark_key(&[key(Key::Num1, None, Modifiers::COMMAND.plus(Modifiers::ALT))]), None);
        assert_eq!(bookmark_key(&[key(Key::Num0, None, Modifiers::COMMAND)]), None);
    }
}
