//! What the receiving end shares between its session threads (which write)
//! and the engine's Remote Layer nodes and the Network window (which read):
//! the latest frame of every layer of every guest.
//!
//! Time is passed in, so the rules (silence, listing, the rate) are pure.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::frame::{Frame, Sample};

/// A layer that has sent nothing (no frame, no keep-alive) for this long is
/// transparent and its node says "waiting".
pub const SILENT_AFTER: Duration = Duration::from_secs(1);
/// A layer name stays on offer in the pickers this long after it was last heard.
const LISTED_FOR: Duration = Duration::from_secs(5);
/// Guests at once; a ninth is told "busy".
pub const MAX_GUESTS: usize = 8;
/// Layers one guest may send; the rest are ignored.
pub const MAX_LAYERS: usize = 8;
/// The window over which the message rate is measured.
const RATE_WINDOW: Duration = Duration::from_secs(1);

struct Slot {
    name: String,
    /// The latest pixels; empty when none have come, or the count changed
    /// under a keep-alive.
    pixels: Vec<Sample>,
    /// What the sender says the image has: pixels or keep-alive.
    count: usize,
    last: Instant,
    window_start: Instant,
    window_count: u32,
    rate: f32,
}

struct Guest {
    id: u64,
    instance_id: String,
    name: String,
    layers: Vec<Slot>,
}

#[derive(Default)]
pub struct LayerHub {
    guests: Mutex<Vec<Guest>>,
    next_id: AtomicU64,
}

/// What a reader finds for one (guest, layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// No guest of that name is connected.
    NoGuest,
    /// The guest is here but sends no layer of that name.
    NoLayer,
    /// Nothing has come for `SILENT_AFTER`.
    Silent,
    /// Heard lately, with this many pixels. The pixels given with it may be
    /// fewer if only keep-alives have come since the count changed.
    Live(usize),
}

/// One layer of a guest, for lists.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerInfo {
    pub name: String,
    pub pixels: usize,
    pub per_second: f32,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuestInfo {
    pub name: String,
    pub instance_id: String,
    pub layers: Vec<LayerInfo>,
}

impl LayerHub {
    /// Register a session. A guest that comes back (same instance id) replaces
    /// its old entry, whose thread may still be waiting on a dead socket.
    /// `None` when there are too many guests.
    pub fn join(self: &Arc<Self>, instance_id: &str, name: &str) -> Option<GuestGuard> {
        let mut guests = self.guests.lock();
        guests.retain(|g| g.instance_id != instance_id);
        if guests.len() >= MAX_GUESTS {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        guests.push(Guest { id, instance_id: instance_id.to_string(), name: name.to_string(), layers: Vec::new() });
        Some(GuestGuard { hub: self.clone(), id })
    }

    /// The latest frame of `layer` of the guest called `guest`, or what is
    /// wrong. `read` sees the pixels (empty unless live and complete) while
    /// the lock is held, so nothing is copied here.
    pub fn read<T>(&self, guest: &str, layer: &str, now: Instant, read: impl FnOnce(Source, &[Sample]) -> T) -> T {
        let guests = self.guests.lock();
        let Some(g) = guests.iter().find(|g| g.name == guest) else { return read(Source::NoGuest, &[]) };
        let Some(slot) = g.layers.iter().find(|s| s.name == layer) else { return read(Source::NoLayer, &[]) };
        if now.saturating_duration_since(slot.last) > SILENT_AFTER {
            return read(Source::Silent, &[]);
        }
        let complete = slot.pixels.len() == slot.count;
        read(Source::Live(slot.count), if complete { &slot.pixels } else { &[] })
    }

    /// Everyone sending, with the layers heard lately.
    pub fn guests(&self, now: Instant) -> Vec<GuestInfo> {
        let guests = self.guests.lock();
        guests
            .iter()
            .map(|g| GuestInfo {
                name: g.name.clone(),
                instance_id: g.instance_id.clone(),
                layers: g
                    .layers
                    .iter()
                    .filter(|s| now.saturating_duration_since(s.last) <= LISTED_FOR)
                    .map(|s| LayerInfo {
                        name: s.name.clone(),
                        pixels: s.count,
                        // A rate that stopped being refreshed has stopped.
                        per_second: if now.saturating_duration_since(s.window_start) > RATE_WINDOW * 3 { 0.0 } else { s.rate },
                        live: now.saturating_duration_since(s.last) <= SILENT_AFTER,
                    })
                    .collect(),
            })
            .collect()
    }
}

/// Leaving the list when the session thread ends.
pub struct GuestGuard {
    hub: Arc<LayerHub>,
    id: u64,
}

impl GuestGuard {
    /// Whether this guest is still the one registered (a reconnect replaces it).
    pub fn is_current(&self) -> bool {
        self.hub.guests.lock().iter().any(|g| g.id == self.id)
    }

    /// Take a frame in. False when the guest sends more layers than allowed
    /// (the frame is dropped; the session goes on).
    pub fn offer(&self, frame: Frame, now: Instant) -> bool {
        let mut guests = self.hub.guests.lock();
        let Some(guest) = guests.iter_mut().find(|g| g.id == self.id) else { return false };
        let at = match guest.layers.iter().position(|s| s.name == frame.name()) {
            Some(at) => at,
            None => {
                if guest.layers.len() >= MAX_LAYERS {
                    return false;
                }
                guest.layers.push(Slot {
                    name: frame.name().to_string(),
                    pixels: Vec::new(),
                    count: 0,
                    last: now,
                    window_start: now,
                    window_count: 0,
                    rate: 0.0,
                });
                guest.layers.len() - 1
            }
        };
        let slot = &mut guest.layers[at];
        slot.last = now;
        slot.window_count += 1;
        let elapsed = now.saturating_duration_since(slot.window_start);
        if elapsed >= RATE_WINDOW {
            slot.rate = slot.window_count as f32 / elapsed.as_secs_f32();
            slot.window_start = now;
            slot.window_count = 0;
        }
        match frame {
            Frame::Pixels { pixels, .. } => {
                slot.count = pixels.len();
                slot.pixels = pixels;
            }
            Frame::KeepAlive { count, .. } => {
                if slot.count != count {
                    // The image changed shape and the pixels we hold are old.
                    slot.pixels.clear();
                    slot.count = count;
                }
            }
        }
        true
    }
}

impl Drop for GuestGuard {
    fn drop(&mut self) {
        self.hub.guests.lock().retain(|g| g.id != self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(n: usize) -> Frame {
        Frame::Pixels { name: "Main".into(), pixels: vec![[1, 2, 3, 4]; n] }
    }

    fn read(hub: &LayerHub, guest: &str, layer: &str, now: Instant) -> (Source, usize) {
        hub.read(guest, layer, now, |source, px| (source, px.len()))
    }

    #[test]
    fn a_frame_is_live_until_a_second_of_silence() {
        let hub = Arc::new(LayerHub::default());
        let guard = hub.join("id1", "Anna").unwrap();
        let t0 = Instant::now();
        assert_eq!(read(&hub, "Anna", "Main", t0).0, Source::NoLayer);
        assert_eq!(read(&hub, "Bo", "Main", t0).0, Source::NoGuest);
        assert!(guard.offer(pixels(4), t0));
        assert_eq!(read(&hub, "Anna", "Main", t0 + Duration::from_millis(900)), (Source::Live(4), 4));
        assert_eq!(read(&hub, "Anna", "Main", t0 + Duration::from_millis(1100)), (Source::Silent, 0));
    }

    #[test]
    fn a_keep_alive_holds_the_picture_and_renews_the_time() {
        let hub = Arc::new(LayerHub::default());
        let guard = hub.join("id1", "Anna").unwrap();
        let t0 = Instant::now();
        guard.offer(pixels(4), t0);
        guard.offer(Frame::KeepAlive { name: "Main".into(), count: 4 }, t0 + Duration::from_millis(800));
        assert_eq!(read(&hub, "Anna", "Main", t0 + Duration::from_millis(1500)), (Source::Live(4), 4));
    }

    #[test]
    fn a_keep_alive_with_another_count_says_the_old_pixels_are_gone() {
        let hub = Arc::new(LayerHub::default());
        let guard = hub.join("id1", "Anna").unwrap();
        let t0 = Instant::now();
        guard.offer(pixels(4), t0);
        guard.offer(Frame::KeepAlive { name: "Main".into(), count: 6 }, t0);
        assert_eq!(read(&hub, "Anna", "Main", t0), (Source::Live(6), 0));
    }

    #[test]
    fn leaving_removes_the_guest_and_a_return_replaces_the_old_entry() {
        let hub = Arc::new(LayerHub::default());
        let first = hub.join("id1", "Anna").unwrap();
        let second = hub.join("id1", "Anna").unwrap();
        assert_eq!(hub.guests(Instant::now()).len(), 1);
        assert!(!first.is_current() && second.is_current());
        assert!(!first.offer(pixels(1), Instant::now()), "the old session writes nowhere");
        drop(first);
        assert_eq!(hub.guests(Instant::now()).len(), 1, "the old thread ending does not remove the new entry");
        drop(second);
        assert_eq!(hub.guests(Instant::now()).len(), 0);
    }

    #[test]
    fn there_are_at_most_eight_guests_and_eight_layers_each() {
        let hub = Arc::new(LayerHub::default());
        let guards: Vec<_> = (0..MAX_GUESTS).map(|i| hub.join(&format!("id{i}"), &format!("G{i}")).unwrap()).collect();
        assert!(hub.join("another", "G9").is_none());
        let now = Instant::now();
        for i in 0..MAX_LAYERS {
            assert!(guards[0].offer(Frame::KeepAlive { name: format!("L{i}"), count: 1 }, now));
        }
        assert!(!guards[0].offer(Frame::KeepAlive { name: "one too many".into(), count: 1 }, now));
        assert!(guards[0].offer(Frame::KeepAlive { name: "L0".into(), count: 1 }, now), "known layers go on");
    }

    #[test]
    fn the_listing_shows_recent_layers_with_their_rate() {
        let hub = Arc::new(LayerHub::default());
        let guard = hub.join("id1", "Anna").unwrap();
        let t0 = Instant::now();
        for i in 0..=60 {
            guard.offer(pixels(4), t0 + Duration::from_millis(i * 17));
        }
        let now = t0 + Duration::from_millis(60 * 17);
        let info = &hub.guests(now)[0];
        assert_eq!((info.name.as_str(), info.layers.len()), ("Anna", 1));
        let layer = &info.layers[0];
        assert!((layer.per_second - 59.0).abs() < 3.0, "{}", layer.per_second);
        assert!(layer.live && layer.pixels == 4);
        let later = hub.guests(now + Duration::from_secs(2));
        assert!(!later[0].layers[0].live, "heard, but quiet");
        assert!(hub.guests(now + Duration::from_secs(6))[0].layers.is_empty(), "forgotten from the lists");
    }
}
