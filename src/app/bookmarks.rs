//! View, Bookmarks: the menu and the window that renames one.

use crate::LightBeatApp;
use crate::theme;
use eframe::egui;

impl LightBeatApp {
    pub(crate) fn bookmarks_menu(&mut self, ui: &mut egui::Ui) {
        let patch = self.view == super::view::View::Patch;
        for slot in 0..crate::widgets::nodes::bookmarks::SLOTS {
            let number = slot + 1;
            match self.graph.bookmark_label(slot) {
                Some(label) => {
                    let available = self.graph.bookmark_available(slot);
                    ui.horizontal(|ui| {
                        let go = ui.add_enabled(
                            patch && available,
                            egui::Button::new(format!("{number}  {label}")).min_size(egui::vec2(170.0, 0.0)),
                        );
                        let go = if available { go } else { go.on_disabled_hover_text("The level this was taken on is gone") };
                        if go.clicked() {
                            ui.close_menu();
                            self.graph.go_bookmark(slot);
                        }
                        if ui.small_button("Rename").clicked() {
                            ui.close_menu();
                            self.bookmark_rename = Some((slot, self.graph.bookmark_name(slot)));
                        }
                        if ui.small_button("Clear").clicked() {
                            self.graph.clear_bookmark(slot);
                        }
                        ui.colored_label(theme::TEXT_DIM, format!("Ctrl+{number}"));
                    });
                }
                None => {
                    let text = format!("{number}  Set to this view");
                    if ui.add_enabled(patch, egui::Button::new(text)).clicked() {
                        ui.close_menu();
                        self.graph.store_bookmark(slot);
                    }
                }
            }
        }
        ui.separator();
        ui.colored_label(theme::TEXT_DIM, "Ctrl+Shift+1 to 9 stores the view in a slot");
    }

    pub(crate) fn show_bookmark_rename(&mut self, ctx: &egui::Context) {
        let Some((slot, mut text)) = self.bookmark_rename.take() else { return };
        let mut done = false;
        let mut keep = true;
        egui::Window::new(format!("Rename bookmark {}", slot + 1))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let id = egui::Id::new("bookmark_rename_edit");
                let edit = ui.add(egui::TextEdit::singleline(&mut text).id(id).hint_text("name of the level"));
                if !edit.has_focus() && !edit.lost_focus() {
                    edit.request_focus();
                }
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || enter {
                        done = true;
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        keep = false;
                    }
                });
            });
        if done {
            self.graph.rename_bookmark(slot, &text);
        } else if keep {
            self.bookmark_rename = Some((slot, text));
        }
    }
}
