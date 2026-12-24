//! The web Desk: the Desk's pages played from a browser (phone, tablet,
//! another laptop). See CLAUDE.md section 3h.
//!
//! - `protocol`: the JSON both ends speak, defined once.
//! - `controls`: what a node offers (the one place that knows node types) and
//!   how a control is read and written.
//! - `hub`: what the UI thread publishes and the sessions read; the count.
//! - `session`: one browser's thread.
//! - `tokens`: the session tokens made from the PIN.
//! - `web/desk.html` (repository root) is the page: one file, no build step.

pub mod controls;
pub mod hub;
pub mod protocol;
pub mod session;
pub mod tokens;

use crate::theme;

const PAGE: &str = include_str!("../../../web/desk.html");

fn hex(c: egui::Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// The page, with the app's colours as CSS variables, so that the page has no
/// colour constants of its own and the login screen is themed too.
pub fn page() -> String {
    let vars: String = [
        ("bg", theme::BG_DEEP),
        ("panel", theme::BG),
        ("raised", theme::BG_HIGH),
        ("stroke", theme::STROKE),
        ("text", theme::TEXT),
        ("dim", theme::TEXT_DIM),
        ("accent", theme::SEM_PRIMARY),
        ("fill", theme::FADER_FILL),
        ("active", theme::FADER_ACTIVE),
        ("ok", theme::SEM_SUCCESS),
        ("warn", theme::SEM_WARNING),
        ("danger", theme::SEM_DANGER),
        ("on-accent", theme::ON_LIGHT),
    ]
    .iter()
    .map(|(name, color)| format!("--{name}:{};", hex(*color)))
    .collect();
    PAGE.replace("/*THEME*/", &format!(":root{{{vars}}}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_gets_its_colours_from_the_theme() {
        let page = page();
        assert!(!page.contains("/*THEME*/"));
        assert!(page.contains("--bg:#161616;"), "BG_DEEP is gray 22");
        assert!(page.contains("--accent:#64a0ff;"));
    }

    #[test]
    fn the_page_has_no_colour_constants_of_its_own() {
        // A hex colour in the source would be a second palette.
        let mut rest = PAGE;
        while let Some(at) = rest.find('#') {
            let tail = &rest[at + 1..];
            let digits = tail.chars().take_while(char::is_ascii_hexdigit).count();
            assert!(!(digits == 3 || digits == 6), "a hex colour in desk.html: #{}", &tail[..digits]);
            rest = tail;
        }
    }
}
