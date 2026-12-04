//! The help texts compiled into the program: the one list of files. A new
//! file in `help/` is not read until it is listed here.

use std::sync::OnceLock;

use super::parse::{Library, ParseError};

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../../help/", $name)))),*]
    };
}

/// (name, text) of every help file. One per node category, named after
/// `CATEGORIES` in `app/registry.rs`, plus the topics and the shared texts.
pub const FILES: &[(&str, &str)] = files![
    "common.txt",
    "topics.txt",
    "nodes-input.txt",
    "nodes-output.txt",
    "nodes-clock.txt",
    "nodes-signal.txt",
    "nodes-trigger.txt",
    "nodes-math.txt",
    "nodes-compare.txt",
    "nodes-logic.txt",
    "nodes-color.txt",
    "nodes-position.txt",
    "nodes-route.txt",
    "nodes-portal.txt",
    "nodes-display.txt",
    "nodes-effect.txt",
];

pub fn build() -> (Library, Vec<ParseError>) {
    Library::build(FILES)
}

/// The library of the running program. A file with a mistake does not take
/// the window down: what parsed is used and the mistakes are printed once
/// (the tests make sure there are none).
pub fn library() -> &'static Library {
    static LIBRARY: OnceLock<Library> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        let (library, errors) = build();
        for e in &errors {
            eprintln!("help: {e}");
        }
        library
    })
}
