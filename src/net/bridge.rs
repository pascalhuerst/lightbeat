//! How the network threads ask the UI thread something. The project and the
//! setup live on the UI thread, so a server thread posts a `UiRequest` here,
//! wakes the UI with a repaint and waits (with a timeout) for the answer that
//! `app/network.rs` gives at the start of the next frame.
//!
//! To add a kind of question: a variant of `UiRequest`, an arm in
//! `LightBeatApp::answer_network_requests`, and the route that asks it.

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use parking_lot::Mutex;

/// What a network thread wants from the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiRequest {
    /// The setup as a save would write it, for sharing.
    Setup,
    /// The project (root level) as a save would write it.
    Project,
}

/// The answer: a JSON body, or the reason there is none.
pub type UiReply = Result<String, String>;

#[derive(Debug, PartialEq, Eq)]
pub enum AskError {
    /// The UI did not get to it in time (window hidden, app busy).
    Timeout,
    /// The app is gone.
    Closed,
    Failed(String),
}

pub struct Pending {
    pub request: UiRequest,
    reply: Sender<UiReply>,
}

impl Pending {
    pub fn answer(self, reply: UiReply) {
        // The asker may have given up already.
        let _ = self.reply.send(reply);
    }
}

pub struct UiBridge {
    tx: Sender<Pending>,
    rx: Receiver<Pending>,
    ctx: Mutex<Option<egui::Context>>,
}

impl UiBridge {
    pub fn new() -> Arc<Self> {
        let (tx, rx) = unbounded();
        Arc::new(Self { tx, rx, ctx: Mutex::new(None) })
    }

    /// Where to ask for a frame when a request is posted.
    pub fn set_context(&self, ctx: egui::Context) {
        *self.ctx.lock() = Some(ctx);
    }

    /// Called from a network thread. Blocks up to `timeout`.
    pub fn ask(&self, request: UiRequest, timeout: Duration) -> Result<String, AskError> {
        let (reply, answer) = bounded(1);
        self.tx.send(Pending { request, reply }).map_err(|_| AskError::Closed)?;
        if let Some(ctx) = self.ctx.lock().as_ref() {
            ctx.request_repaint();
        }
        match answer.recv_timeout(timeout) {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(why)) => Err(AskError::Failed(why)),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => Err(AskError::Timeout),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => Err(AskError::Closed),
        }
    }

    /// Called by the UI thread once a frame: what has been asked since.
    pub fn take_pending(&self) -> Vec<Pending> {
        self.rx.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_reaches_the_asker() {
        let bridge = UiBridge::new();
        let b = bridge.clone();
        let asker = std::thread::spawn(move || b.ask(UiRequest::Setup, Duration::from_secs(2)));
        loop {
            let mut pending = bridge.take_pending();
            if let Some(p) = pending.pop() {
                assert_eq!(p.request, UiRequest::Setup);
                p.answer(Ok("{}".into()));
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(asker.join().unwrap(), Ok("{}".to_string()));
    }

    #[test]
    fn no_answer_is_a_timeout() {
        let bridge = UiBridge::new();
        assert_eq!(bridge.ask(UiRequest::Project, Duration::from_millis(30)), Err(AskError::Timeout));
    }
}
