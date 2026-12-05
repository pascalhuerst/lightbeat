//! The messages of the web Desk, defined once. The page (`web/desk.html`)
//! speaks this JSON and nothing else.
//!
//! WebSocket at `/ws?token=T` (T from `POST /api/login {"pin":"123456"}`,
//! answered `{"token":"..."}`). Every message is one JSON text frame with a
//! `"t"` tag.
//!
//! Client to server (the client polls: the server cannot write while it waits
//! to read, see `session.rs`):
//! - `{"t":"sync"}`: sent about 30 times a second. The answer is a `layout`
//!   when the client does not have the current one (always the first time),
//!   then a `values` with what changed since the last one sent.
//! - `{"t":"set","l":N,"id":C,"v":0.5,"w":0.2}`: control C goes to `v` (and
//!   `w` for the second axis of a pad). A fader and a pad send 0..1, a slider
//!   its value in its own units, a toggle 0 or 1, a select or a snapshot row
//!   the index of the option.
//! - `{"t":"press","l":N,"id":C}` and `{"t":"release","l":N,"id":C}`: a button
//!   goes down and up. `l` is the layout version the ids are from; a message
//!   of another version is dropped.
//!
//! Server to client:
//! - `{"t":"layout","version":N,"name":"..","pages":[{"id":1,"name":".."}],
//!   "items":[{"id":0,"page":1,"x":0,"y":0,"w":200,"h":120,"title":"..",
//!   "columns":0,"controls":[{"id":0,"kind":"fader","label":"..",...}]}]}`:
//!   x, y, w, h are the Desk's own pixels. Control kinds: `fader`, `button`,
//!   `pad`, `slider`, `toggle`, `select`, `swatch`, `snapshots`, `readout`
//!   (see `Control` for the optional fields).
//! - `{"t":"values","v":[{"id":C,"v":0.5,"w":0,"on":false,"fires":0,"text":""}]}`:
//!   only controls whose reading changed (all of them after a layout).
//!   Zero, false and empty fields are left out.
//! - `{"t":"bye","why":"token"|"locked"|"busy"}`: the session ends.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Fader,
    Button,
    Pad,
    Slider,
    Toggle,
    Select,
    Swatch,
    Snapshots,
    #[default]
    Readout,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// One thing the visitor can play or read.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Control {
    /// Index into the layout's flat control list; what the messages name.
    pub id: u32,
    pub kind: Kind,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// A fader that is a column and not a row.
    #[serde(skip_serializing_if = "is_false")]
    pub vertical: bool,
    /// A fader or slider that is centred on zero.
    #[serde(skip_serializing_if = "is_false")]
    pub bipolar: bool,
    /// A button that latches (shown lit) and not one that fires.
    #[serde(skip_serializing_if = "is_false")]
    pub latching: bool,
    /// Range of a slider, in its own units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// The choices of a select, the names of a snapshot row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// Where a double tap puts the control, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<f32>,
    /// Said by a readout that has nothing to show.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl Control {
    pub fn new(kind: Kind, label: impl Into<String>) -> Self {
        Self { kind, label: label.into(), ..Self::default() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Item {
    pub id: u32,
    pub page: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub title: String,
    /// Controls per row for a group; 0 lets the page decide.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub columns: u32,
    pub controls: Vec<Control>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Page {
    pub id: u64,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Layout {
    pub version: u64,
    pub name: String,
    pub pages: Vec<Page>,
    pub items: Vec<Item>,
}

impl Layout {
    /// What the version stands for: equal while nothing the page draws has
    /// changed, whatever the version says.
    pub fn signature(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        let text = serde_json::to_string(&(&self.name, &self.pages, &self.items)).unwrap_or_default();
        text.hash(&mut hasher);
        hasher.finish()
    }
}

/// The state of one control. Compared with the one sent before, so that only
/// what moved goes out.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Reading {
    pub id: u32,
    pub v: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub w: f32,
    #[serde(skip_serializing_if = "is_false")]
    pub on: bool,
    /// Trigger counter of a button; the page flashes when it moves.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub fires: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ServerMsg {
    Layout(Layout),
    Values { v: Vec<Reading> },
    Bye { why: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ClientMsg {
    Sync,
    Set {
        l: u64,
        id: u32,
        v: f32,
        #[serde(default)]
        w: f32,
    },
    Press { l: u64, id: u32 },
    Release { l: u64, id: u32 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_messages_read_what_the_page_writes() {
        let set: ClientMsg = serde_json::from_str(r#"{"t":"set","l":3,"id":7,"v":0.25}"#).unwrap();
        assert_eq!(set, ClientMsg::Set { l: 3, id: 7, v: 0.25, w: 0.0 });
        let sync: ClientMsg = serde_json::from_str(r#"{"t":"sync"}"#).unwrap();
        assert_eq!(sync, ClientMsg::Sync);
        let press: ClientMsg = serde_json::from_str(r#"{"t":"press","l":1,"id":2}"#).unwrap();
        assert_eq!(press, ClientMsg::Press { l: 1, id: 2 });
        assert!(serde_json::from_str::<ClientMsg>(r#"{"t":"nonsense"}"#).is_err());
        assert!(serde_json::from_str::<ClientMsg>("[1]").is_err());
    }

    #[test]
    fn server_messages_are_tagged_and_leave_out_what_is_empty() {
        let values = ServerMsg::Values { v: vec![Reading { id: 4, v: 0.5, ..Reading::default() }] };
        assert_eq!(serde_json::to_string(&values).unwrap(), r#"{"t":"values","v":[{"id":4,"v":0.5}]}"#);
        let bye = ServerMsg::Bye { why: "token".into() };
        assert_eq!(serde_json::to_string(&bye).unwrap(), r#"{"t":"bye","why":"token"}"#);

        let mut fader = Control::new(Kind::Fader, "value");
        fader.vertical = true;
        let layout = Layout {
            version: 2,
            name: "Desk".into(),
            pages: vec![Page { id: 1, name: "Page 1".into() }],
            items: vec![Item { id: 0, page: 1, w: 80.0, h: 200.0, controls: vec![fader], ..Item::default() }],
        };
        let text = serde_json::to_string(&ServerMsg::Layout(layout.clone())).unwrap();
        assert!(text.starts_with(r#"{"t":"layout","version":2,"name":"Desk""#), "{text}");
        assert!(text.contains(r#""kind":"fader","label":"value","vertical":true}"#), "{text}");
        let back: ServerMsg = serde_json::from_str(&text).unwrap();
        assert_eq!(back, ServerMsg::Layout(layout));
    }

    #[test]
    fn the_signature_ignores_the_version_and_follows_everything_drawn() {
        let a = Layout { version: 1, name: "x".into(), ..Layout::default() };
        let mut b = a.clone();
        b.version = 9;
        assert_eq!(a.signature(), b.signature());
        b.items.push(Item { title: "Fader".into(), ..Item::default() });
        assert_ne!(a.signature(), b.signature());
    }
}
