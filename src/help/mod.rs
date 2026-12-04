//! Interactive help: texts in `help/*.txt` (embedded), the parser and lookup,
//! and the page model the view (`app/help.rs`) draws. See the "Help" section
//! of CLAUDE.md for the file format and the rules for new nodes.

#[cfg(test)]
mod coverage;
pub mod facts;
pub mod files;
pub mod markup;
pub mod page;
pub mod parse;

/// The "?" button of the inspector and the node menu cannot reach the app, so
/// they leave a note in egui's memory for it to find in the same frame.
const REQUEST_ID: &str = "help_for_selection";

pub fn request(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(REQUEST_ID), true));
}

pub fn take_request(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new(REQUEST_ID))).unwrap_or(false)
}
