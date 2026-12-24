//! One browser connected to the web Desk: a thread that reads the page's
//! messages and answers them.
//!
//! The session is driven by the client: the page sends `sync` about 30 times a
//! second and every `sync` is answered with what changed. That is not the
//! design one would draw first (the server pushing at 30 Hz) but the stream
//! `tiny_http` hands over cannot be split or given a timeout, so a thread
//! that waits for a message cannot write in the meantime. A page that goes
//! quiet (a sleeping tablet) leaves its thread waiting until the socket
//! breaks; it stops being counted after `hub::LIVE_FOR`.
//!
//! Writing a control takes the node's shared-state lock for an instant, like
//! the inspector does; the engine picks it up at its next tick.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Instant;

use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::controls::{self, Bind};
use super::hub::{Published, SessionGuard, WebDesk};
use super::protocol::{ClientMsg, Reading, ServerMsg};
use crate::engine::types::SharedState;

/// The page sends tiny messages; anything bigger is not the page.
pub fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(16 * 1024)).max_frame_size(Some(16 * 1024))
}

/// What a session knows between two messages.
struct State {
    /// The layout the client was sent, which its ids refer to.
    sent: Option<Arc<Published>>,
    /// The readings last sent, to send only what moved.
    last: HashMap<u32, Reading>,
    /// Buttons that are down: released when the client lets go, the layout
    /// changes or the session ends, so no node is left with a held press.
    held: Vec<(u32, SharedState, Bind)>,
}

impl State {
    fn release_all(&mut self) {
        for (_, node, bind) in self.held.drain(..) {
            controls::press(&mut node.lock(), &bind, false);
        }
    }
}

/// Tell the client why it is not let in, and close.
pub fn refuse<S: Read + Write>(mut ws: WebSocket<S>, why: &str) {
    let _ = send(&mut ws, &ServerMsg::Bye { why: why.to_string() });
    let _ = ws.close(None);
    let _ = ws.flush();
}

fn send<S: Read + Write>(ws: &mut WebSocket<S>, msg: &ServerMsg) -> Result<(), tungstenite::Error> {
    let text = serde_json::to_string(msg).unwrap_or_default();
    ws.send(Message::text(text))
}

/// Run a session until the client or the server ends it.
pub fn run<S: Read + Write>(mut ws: WebSocket<S>, hub: &Arc<WebDesk>, token: &str, guard: &SessionGuard) {
    let mut state = State { sent: None, last: HashMap::new(), held: Vec::new() };
    loop {
        let Ok(message) = ws.read() else { break };
        let Message::Text(text) = message else {
            if message.is_close() {
                break;
            }
            continue;
        };
        guard.stamp.touch();
        // A new PIN ends every session at its next message.
        if !hub.token_ok(token, Instant::now()) {
            let _ = send(&mut ws, &ServerMsg::Bye { why: "token".to_string() });
            break;
        }
        let Ok(msg) = serde_json::from_str::<ClientMsg>(text.as_str()) else { continue };
        let ok = match msg {
            ClientMsg::Sync => answer_sync(&mut ws, hub, &mut state),
            other => {
                apply(&mut state, other);
                true
            }
        };
        if !ok {
            break;
        }
    }
    state.release_all();
    let _ = ws.close(None);
    let _ = ws.flush();
}

fn answer_sync<S: Read + Write>(ws: &mut WebSocket<S>, hub: &WebDesk, state: &mut State) -> bool {
    let Some(current) = hub.current() else { return true };
    if state.sent.as_ref().map(|p| p.layout.version) != Some(current.layout.version) {
        // New ids: whatever was held under the old ones is let go first, and
        // the client gets every reading again.
        state.release_all();
        state.last.clear();
        state.sent = Some(current.clone());
        if send(ws, &ServerMsg::Layout(current.layout.clone())).is_err() {
            return false;
        }
    }
    let Some(published) = state.sent.clone() else { return true };
    let mut changed = Vec::new();
    for (id, (node, bind)) in published.bound.iter().enumerate() {
        let reading = controls::read(&node.lock(), bind, id as u32);
        if state.last.get(&(id as u32)) != Some(&reading) {
            state.last.insert(id as u32, reading.clone());
            changed.push(reading);
        }
    }
    changed.is_empty() || send(ws, &ServerMsg::Values { v: changed }).is_ok()
}

/// A control message, against the layout the client was sent.
fn apply(state: &mut State, msg: ClientMsg) {
    let Some(published) = state.sent.clone() else { return };
    let (l, id) = match msg {
        ClientMsg::Set { l, id, .. } | ClientMsg::Press { l, id } | ClientMsg::Release { l, id } => (l, id),
        ClientMsg::Sync => return,
    };
    if l != published.layout.version {
        // A release that no longer finds its button must not leave it down.
        if matches!(msg, ClientMsg::Release { .. }) {
            state.release_all();
        }
        return;
    }
    let Some((node, bind)) = published.bound.get(id as usize) else { return };
    match msg {
        ClientMsg::Set { v, w, .. } if v.is_finite() && w.is_finite() => controls::set(&mut node.lock(), bind, v, w),
        ClientMsg::Press { .. } => {
            if controls::press(&mut node.lock(), bind, true) {
                state.held.push((id, node.clone(), bind.clone()));
            }
        }
        ClientMsg::Release { .. } => {
            if let Some(at) = state.held.iter().position(|(held, _, _)| *held == id) {
                let (_, node, bind) = state.held.remove(at);
                controls::press(&mut node.lock(), &bind, false);
            }
        }
        _ => {}
    }
}
