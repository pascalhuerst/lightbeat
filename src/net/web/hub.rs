//! What the web Desk shares between the UI thread and the session threads.
//!
//! The UI thread describes the Desk (`Published`: the layout the page draws,
//! and for every control the node it belongs to) whenever someone is looking;
//! the session threads then read and write the nodes' shared state directly,
//! so a fader moves without a frame being drawn.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::controls::{Bind, Derived};
use super::protocol::{Control, Item, Layout, Page};
use super::tokens::Tokens;
use crate::engine::types::SharedState;

/// A browser that has not been heard from for this long is not counted.
const LIVE_FOR: Duration = Duration::from_secs(3);
/// A visitor who has loaded the page or logged in, and has no session yet,
/// still makes the UI describe the Desk for this long.
const CONNECTING_FOR: Duration = Duration::from_secs(10);
/// Sessions at once; more are told "busy".
pub const MAX_SESSIONS: usize = 16;

/// The Desk as the sessions see it. Control `i` of the layout is `bound[i]`.
pub struct Published {
    pub layout: Layout,
    pub bound: Vec<(SharedState, Bind)>,
}

/// One item the UI thread found on the Desk.
pub struct ItemSpec {
    pub page: u64,
    /// x, y, width, height in the Desk's unzoomed pixels.
    pub rect: [f32; 4],
    pub title: String,
    pub node: SharedState,
    pub derived: Derived,
}

/// Number the controls and put the items together.
pub fn assemble(name: &str, pages: Vec<Page>, items: Vec<ItemSpec>) -> Published {
    let mut bound = Vec::new();
    let mut out = Vec::with_capacity(items.len());
    for (n, spec) in items.into_iter().enumerate() {
        let mut controls: Vec<Control> = Vec::new();
        for (mut control, bind) in spec.derived.controls {
            control.id = bound.len() as u32;
            bound.push((spec.node.clone(), bind));
            controls.push(control);
        }
        let [x, y, w, h] = spec.rect;
        out.push(Item { id: n as u32, page: spec.page, x, y, w, h, title: spec.title, columns: spec.derived.columns, controls });
    }
    Published { layout: Layout { version: 0, name: name.to_string(), pages, items: out }, bound }
}

/// A connected browser, for the count.
pub struct SessionStamp {
    seen: Mutex<Instant>,
}

impl SessionStamp {
    pub fn touch(&self) {
        *self.seen.lock() = Instant::now();
    }
}

#[derive(Default)]
pub struct WebDesk {
    current: Mutex<Option<Arc<Published>>>,
    version: AtomicU64,
    tokens: Mutex<Tokens>,
    interest: Mutex<Option<Instant>>,
    sessions: Mutex<Vec<Arc<SessionStamp>>>,
}

impl WebDesk {
    /// The Desk the UI described last, if it has.
    pub fn current(&self) -> Option<Arc<Published>> {
        self.current.lock().clone()
    }

    /// Replace the description. The version moves only when the page would
    /// look different, so sessions are not sent the same layout again.
    pub fn publish(&self, mut published: Published) {
        let mut current = self.current.lock();
        let same = current.as_ref().is_some_and(|c| c.layout.signature() == published.layout.signature());
        let version = match (&*current, same) {
            (Some(c), true) => c.layout.version,
            _ => self.version.fetch_add(1, Ordering::Relaxed) + 1,
        };
        published.layout.version = version;
        *current = Some(Arc::new(published));
    }

    pub fn issue_token(&self, now: Instant) -> String {
        self.tokens.lock().issue(now)
    }

    pub fn token_ok(&self, token: &str, now: Instant) -> bool {
        self.tokens.lock().check(token, now)
    }

    /// The PIN changed.
    pub fn end_all_sessions(&self) {
        self.tokens.lock().clear();
    }

    /// Someone asked for the page or logged in: the UI should describe the
    /// Desk soon, a session is probably on its way.
    pub fn note_interest(&self) {
        *self.interest.lock() = Some(Instant::now());
    }

    /// Whether anyone is, or is about to be, looking: the UI builds the
    /// description only then.
    pub fn wanted(&self, now: Instant) -> bool {
        self.connected(now) > 0 || self.interest.lock().is_some_and(|t| now.duration_since(t) < CONNECTING_FOR)
    }

    /// Browsers heard from lately.
    pub fn connected(&self, now: Instant) -> usize {
        self.sessions.lock().iter().filter(|s| now.duration_since(*s.seen.lock()) < LIVE_FOR).count()
    }

    /// Register a session; `None` when there are too many.
    pub fn join(self: &Arc<Self>) -> Option<SessionGuard> {
        let mut sessions = self.sessions.lock();
        if sessions.len() >= MAX_SESSIONS {
            // A tablet that went to sleep never closed its socket; its thread
            // waits for a message that will not come. It stops being counted.
            let now = Instant::now();
            sessions.retain(|s| now.duration_since(*s.seen.lock()) < LIVE_FOR);
        }
        if sessions.len() >= MAX_SESSIONS {
            return None;
        }
        let stamp = Arc::new(SessionStamp { seen: Mutex::new(Instant::now()) });
        sessions.push(stamp.clone());
        Some(SessionGuard { hub: self.clone(), stamp })
    }
}

/// Leaving the list when the session thread ends.
pub struct SessionGuard {
    hub: Arc<WebDesk>,
    pub stamp: Arc<SessionStamp>,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.hub.sessions.lock().retain(|s| !Arc::ptr_eq(s, &self.stamp));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::HandControl;
    use crate::engine::types::new_shared_state;
    use crate::net::web::controls::{Facts, Part, derive};

    fn item(node: &SharedState, title: &str) -> ItemSpec {
        let derived = {
            let shared = node.lock();
            derive(&Facts { type_name: "Fader", part: Part::Node, setting_label: "", shared: &shared, shown: None })
        };
        ItemSpec { page: 1, rect: [20.0, 40.0, 80.0, 200.0], title: title.into(), node: node.clone(), derived }
    }

    fn fader_node() -> SharedState {
        let node = new_shared_state(0, 1);
        node.lock().hand_controls = vec![HandControl::level("value")];
        node
    }

    #[test]
    fn controls_are_numbered_across_items_and_bound_to_their_node() {
        let (a, b) = (fader_node(), fader_node());
        let p = assemble("Desk", vec![Page { id: 1, name: "One".into() }], vec![item(&a, "A"), item(&b, "B")]);
        let ids: Vec<u32> = p.layout.items.iter().flat_map(|i| i.controls.iter().map(|c| c.id)).collect();
        assert_eq!(ids, vec![0, 1]);
        assert_eq!(p.bound.len(), 2);
        assert!(Arc::ptr_eq(&p.bound[1].0, &b));
        assert_eq!((p.layout.items[1].x, p.layout.items[1].h), (20.0, 200.0));
    }

    #[test]
    fn the_version_moves_only_when_the_layout_changes() {
        let hub = WebDesk::default();
        let a = fader_node();
        let build = |title: &str| assemble("Desk", Vec::new(), vec![item(&a, title)]);
        hub.publish(build("A"));
        let v1 = hub.current().unwrap().layout.version;
        hub.publish(build("A"));
        assert_eq!(hub.current().unwrap().layout.version, v1);
        hub.publish(build("B"));
        assert!(hub.current().unwrap().layout.version > v1);
    }

    #[test]
    fn nobody_is_looking_until_a_visitor_or_a_session_shows_up() {
        let hub = Arc::new(WebDesk::default());
        let now = Instant::now();
        assert!(!hub.wanted(now));
        hub.note_interest();
        assert!(hub.wanted(Instant::now()));
        assert!(!hub.wanted(Instant::now() + CONNECTING_FOR + Duration::from_secs(1)));

        let guard = hub.join().unwrap();
        assert_eq!(hub.connected(Instant::now()), 1);
        assert!(hub.wanted(Instant::now()));
        assert_eq!(hub.connected(Instant::now() + LIVE_FOR + Duration::from_secs(1)), 0, "silent browsers drop out of the count");
        guard.stamp.touch();
        drop(guard);
        assert_eq!(hub.connected(Instant::now()), 0);
    }

    #[test]
    fn there_is_a_limit_to_sessions() {
        let hub = Arc::new(WebDesk::default());
        let guards: Vec<_> = (0..MAX_SESSIONS).map(|_| hub.join().unwrap()).collect();
        assert!(hub.join().is_none());
        drop(guards);
        assert!(hub.join().is_some());
    }
}
