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
