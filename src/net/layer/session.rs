//! The receiving end of one guest: a thread that reads its frames into the
//! `LayerHub`. It only reads; the guest is told "bye" with a reason when it is
//! refused or sends something that is not a frame.

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::frame::{self, MAX_MESSAGE};
use super::hub::LayerHub;

/// The first message of a guest.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Hello {
    /// The guest's instance name, which the Remote Layer picks it by.
    pub name: String,
    pub instance_id: String,
}

#[derive(Serialize)]
struct Bye<'a> {
    bye: &'a str,
}

/// A frame is the biggest thing a guest may send; a hello is tiny.
pub fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE + 64)).max_frame_size(Some(MAX_MESSAGE + 64))
}

/// Tell the guest why it is not let in, and close.
pub fn refuse<S: Read + Write>(mut ws: WebSocket<S>, why: &str) {
    let text = serde_json::to_string(&Bye { bye: why }).unwrap_or_default();
    let _ = ws.send(Message::text(text));
    let _ = ws.close(None);
    let _ = ws.flush();
}

/// Run a session until the guest or the server ends it. `token_ok` is asked
/// at every message, so a new PIN ends the session.
pub fn run<S: Read + Write>(mut ws: WebSocket<S>, hub: &Arc<LayerHub>, token_ok: impl Fn() -> bool) {
    let hello = match ws.read() {
        Ok(Message::Text(text)) => serde_json::from_str::<Hello>(text.as_str()).ok(),
        _ => None,
    };
    let Some(hello) = hello.filter(|h| !h.name.trim().is_empty() && !h.instance_id.is_empty() && h.instance_id.len() <= 64) else {
        return refuse(ws, "hello");
    };
    let name: String = hello.name.trim().chars().take(frame::MAX_NAME).collect();
    let Some(guard) = hub.join(&hello.instance_id, &name) else { return refuse(ws, "busy") };
    loop {
        let Ok(message) = ws.read() else { break };
        if !token_ok() {
            let text = serde_json::to_string(&Bye { bye: "token" }).unwrap_or_default();
            let _ = ws.send(Message::text(text));
            break;
        }
        match message {
            Message::Binary(bytes) => match frame::decode(&bytes) {
                Ok(f) => {
                    guard.offer(f, Instant::now());
                }
                Err(_) => {
                    let text = serde_json::to_string(&Bye { bye: "frame" }).unwrap_or_default();
                    let _ = ws.send(Message::text(text));
                    break;
                }
            },
            m if m.is_close() => break,
            _ => {}
        }
        // The same guest has connected again.
        if !guard.is_current() {
            break;
        }
    }
    drop(guard);
    let _ = ws.close(None);
    let _ = ws.flush();
}
