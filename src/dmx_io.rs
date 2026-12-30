use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use parking_lot::Mutex;

use crate::interfaces::DmxOutput;
use crate::objects::object::Object;
use crate::objects::universe::DmxUniverse;

// ---------------------------------------------------------------------------
// Per-channel override
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct DmxOverride {
    pub values: [u8; 512],
    pub active: [bool; 512],
}

impl DmxOverride {
    pub fn new() -> Self {
        Self {
            values: [0u8; 512],
            active: [false; 512],
        }
    }

    pub fn set(&mut self, channel: usize, value: u8) {
        if channel < 512 {
            self.values[channel] = value;
            self.active[channel] = true;
        }
    }

    pub fn clear(&mut self, channel: usize) {
        if channel < 512 {
            self.active[channel] = false;
            self.values[channel] = 0;
        }
    }

    pub fn clear_all(&mut self) {
        self.active = [false; 512];
    }
}

// ---------------------------------------------------------------------------
// Universe address key
// ---------------------------------------------------------------------------

/// Identifies a specific universe on a specific interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UniverseKey {
    pub interface_id: u32,
    pub net: u8,
    pub subnet: u8,
    pub universe: u8,
}

impl UniverseKey {
    /// The universe an object sends to.
    pub fn of(object: &Object) -> Self {
        Self {
            interface_id: object.interface_id,
            net: object.address.net,
            subnet: object.address.subnet,
            universe: object.address.universe,
        }
    }
}

// ---------------------------------------------------------------------------
// Shared state (engine ↔ UI)
// ---------------------------------------------------------------------------

/// Per-universe output data visible to the UI.
pub struct UniverseOutput {
    pub channels: [u8; 512],
    pub overrides: DmxOverride,
}

impl UniverseOutput {
    pub fn new() -> Self {
        Self {
            channels: [0u8; 512],
            overrides: DmxOverride::new(),
        }
    }
}

/// What one interface can say about its own sending. The engine thread
/// writes it once per send pass (a few atomic stores; the text only when it
/// changes) and the Setup window reads it.
#[derive(Default)]
pub struct InterfaceStats {
    /// Send passes in which at least one universe went out.
    frames: AtomicU64,
    /// Universes sent in the latest pass.
    universes: AtomicU32,
    /// Whether the latest pass had a failed send.
    failing: AtomicBool,
    last_error: Mutex<Option<String>>,
}

/// A copy of `InterfaceStats` for the UI to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceReport {
    pub frames: u64,
    pub universes: u32,
    pub error: Option<String>,
}

impl InterfaceStats {
    /// One send pass: how many universes went out and the first error, if any.
    /// True when the error is news: it is the first of a run or its text
    /// differs from the last one, so the caller can log it once instead of
    /// at every pass (about 44 times a second per universe).
    fn record_pass(&self, sent: u32, error: Option<&str>) -> bool {
        if sent > 0 {
            self.frames.fetch_add(1, Ordering::Relaxed);
        }
        self.universes.store(sent, Ordering::Relaxed);
        let was_failing = self.failing.swap(error.is_some(), Ordering::Relaxed);
        let Some(e) = error else { return false };
        let mut last = self.last_error.lock();
        let news = !was_failing || last.as_deref() != Some(e);
        if news {
            *last = Some(e.to_string());
        }
        news
    }

    pub fn report(&self) -> InterfaceReport {
        let error = if self.failing.load(Ordering::Relaxed) { self.last_error.lock().clone() } else { None };
        InterfaceReport {
            frames: self.frames.load(Ordering::Relaxed),
            universes: self.universes.load(Ordering::Relaxed),
            error,
        }
    }
}

/// Shared state between the DmxOutputManager (engine) and the UI.
pub struct DmxSharedState {
    /// Output data per universe, keyed by (interface_id, net, subnet, universe).
    pub universes: HashMap<UniverseKey, UniverseOutput>,
    /// Universes forced into existence by the UI (e.g. for testing via the monitor).
    /// The engine ensures these universes exist on the corresponding interface so
    /// overrides can be sent even when no objects target them.
    pub test_universes: Vec<UniverseKey>,
    /// Global bypass: stop sending DMX entirely.
    pub bypass: bool,
    /// Global blackout: force all channels to 0 on the wire.
    pub blackout: bool,
    /// Sending statistics per interface id; replaced whenever the interfaces are.
    pub interface_stats: HashMap<u32, Arc<InterfaceStats>>,
    /// Interfaces that could not be opened at all (set by the UI when it builds them).
    pub interface_errors: HashMap<u32, String>,
}

impl DmxSharedState {
    pub fn new() -> Self {
        Self {
            universes: HashMap::new(),
            test_universes: Vec::new(),
            // Default: output is live. Override via AppConfig.dmx_bypass_on_startup
            // applied in main.rs right after the config is loaded.
            bypass: false,
            blackout: false,
            interface_stats: HashMap::new(),
            interface_errors: HashMap::new(),
        }
    }
}

impl DmxSharedState {
    /// Overrides the bytes from `start` on, one per value. A universe the
    /// engine has not made (yet) is left alone.
    pub fn set_override_bytes(&mut self, key: &UniverseKey, start: usize, bytes: &[u8]) {
        if let Some(uni) = self.universes.get_mut(key) {
            for (ch, byte) in (start..).zip(bytes) {
                uni.overrides.set(ch, *byte);
            }
        }
    }

    /// Hands every channel of every universe back to the show.
    pub fn clear_all_overrides(&mut self) {
        for uni in self.universes.values_mut() {
            uni.overrides.clear_all();
        }
    }

    /// Hands the channels of `range` back to the show.
    pub fn release_override(&mut self, key: &UniverseKey, range: std::ops::Range<usize>) {
        if let Some(uni) = self.universes.get_mut(key) {
            for ch in range {
                uni.overrides.clear(ch);
            }
        }
    }
}

pub type SharedDmxState = Arc<Mutex<DmxSharedState>>;

pub fn new_shared_dmx_state() -> SharedDmxState {
    Arc::new(Mutex::new(DmxSharedState::new()))
}

// ---------------------------------------------------------------------------
// Object store
// ---------------------------------------------------------------------------

pub struct ObjectStore {
    pub objects: Vec<Object>,
}

impl ObjectStore {
    pub fn new() -> Self {
        Self { objects: Vec::new() }
    }

}

pub type SharedObjectStore = Arc<Mutex<ObjectStore>>;

pub fn new_shared_object_store() -> SharedObjectStore {
    Arc::new(Mutex::new(ObjectStore::new()))
}

// ---------------------------------------------------------------------------
// Per-interface output handler
// ---------------------------------------------------------------------------

struct InterfaceOutput {
    id: u32,
    output: Box<dyn DmxOutput>,
    stats: Arc<InterfaceStats>,
    /// Universe buffers for this interface, keyed by (net, subnet, universe).
    universes: HashMap<(u8, u8, u8), DmxUniverse>,
}

// ---------------------------------------------------------------------------
// DmxOutputManager
// ---------------------------------------------------------------------------

const SEND_EVERY_N_TICKS: u32 = 23; // ~44fps at 1kHz

pub struct DmxOutputManager {
    shared: SharedDmxState,
    object_store: SharedObjectStore,
    interfaces: Vec<InterfaceOutput>,
    send_counter: u32,
}

impl DmxOutputManager {
    pub fn new(shared: SharedDmxState, object_store: SharedObjectStore) -> Self {
        Self {
            shared,
            object_store,
            interfaces: Vec::new(),
            send_counter: 0,
        }
    }

    /// Replace all interfaces. Each gets an id + output.
    pub fn set_interfaces(&mut self, interfaces: Vec<(u32, Box<dyn DmxOutput>)>) {
        self.interfaces = interfaces
            .into_iter()
            .map(|(id, output)| InterfaceOutput {
                id,
                output,
                stats: Arc::new(InterfaceStats::default()),
                universes: HashMap::new(),
            })
            .collect();
        self.shared.lock().interface_stats = self.interfaces.iter().map(|i| (i.id, i.stats.clone())).collect();
    }

    pub fn tick(&mut self) {
        // Everything below exists to produce the next packet: serialising
        // object values into universe buffers, merging overrides, and
        // mirroring the result for the DMX monitor. None of it is
        // accumulative — each pass overwrites the last with current values —
        // so running it at the full 1 kHz tick rate repeated per-LED colour
        // conversion for every fixture ~23 times per packet actually sent.
        // Sampling once per packet loses nothing that reaches the wire.
        self.send_counter += 1;
        if self.send_counter < SEND_EVERY_N_TICKS {
            return;
        }
        self.send_counter = 0;

        // 0. Ensure UI-requested test universes exist on their interfaces.
        {
            let shared = self.shared.lock();
            let test_keys: Vec<UniverseKey> = shared.test_universes.clone();
            drop(shared);
            for key in test_keys {
                if let Some(iface) = self.interfaces.iter_mut().find(|i| i.id == key.interface_id) {
                    iface.universes
                        .entry((key.net, key.subnet, key.universe))
                        .or_insert_with(|| DmxUniverse::new(key.net, key.subnet, key.universe));
                }
            }
        }

        // 1. Write all object channel values into the correct interface's universe buffer.
        {
            let store = self.object_store.lock();
            for obj in &store.objects {
                // Find (or create) the universe buffer on the object's assigned interface.
                let iface = self.interfaces.iter_mut().find(|i| i.id == obj.interface_id);
                if let Some(iface) = iface {
                    let uni_key = (obj.address.net, obj.address.subnet, obj.address.universe);
                    let universe = iface.universes
                        .entry(uni_key)
                        .or_insert_with(|| DmxUniverse::new(uni_key.0, uni_key.1, uni_key.2));
                    obj.write_to_universe(universe);
                }
            }
        }

        // 2. Apply overrides and update shared output for the monitored universe(s).
        {
            let mut shared = self.shared.lock();

            // Update all universe outputs in shared state.
            for iface in &self.interfaces {
                for (&(net, subnet, uni), universe) in &iface.universes {
                    let key = UniverseKey {
                        interface_id: iface.id,
                        net,
                        subnet,
                        universe: uni,
                    };

                    let entry = shared.universes.entry(key).or_insert_with(UniverseOutput::new);

                    // Merge: universe data + overrides.
                    let mut output = universe.channels;
                    let ov = &entry.overrides;
                    for ((o, &active), &value) in output.iter_mut().zip(&ov.active).zip(&ov.values) {
                        if active {
                            *o = value;
                        }
                    }
                    entry.channels = output;
                }
            }
        }

        // 3. Send to interfaces. Bypass still runs everything above so the
        // monitor keeps showing what would go out.
        let shared = self.shared.lock();
        let bypass = shared.bypass;
        let blackout = shared.blackout;

        // Grab override data for merging into sends.
        let overrides: HashMap<UniverseKey, DmxOverride> = shared.universes
            .iter()
            .map(|(k, v)| (*k, v.overrides.clone()))
            .collect();
        drop(shared);

        if !bypass {
            for iface in &mut self.interfaces {
                let mut sent = 0u32;
                let mut error: Option<String> = None;
                for (&(net, subnet, uni), universe) in &iface.universes {
                    let mut send_uni = universe.clone();

                    if blackout {
                        send_uni.blackout();
                    } else {
                        // Apply overrides to the send buffer.
                        let key = UniverseKey {
                            interface_id: iface.id,
                            net,
                            subnet,
                            universe: uni,
                        };
                        if let Some(ovr) = overrides.get(&key) {
                            for i in 0..512 {
                                if ovr.active[i] {
                                    send_uni.channels[i] = ovr.values[i];
                                }
                            }
                        }
                    }

                    match iface.output.send_universe(&send_uni) {
                        Ok(()) => sent += 1,
                        Err(e) => {
                            error.get_or_insert(e);
                        }
                    }
                }
                if iface.stats.record_pass(sent, error.as_deref())
                    && let Some(e) = &error
                {
                    eprintln!("DMX send error on output {}: {}", iface.id, e);
                }
            }
        }

        // 4. Mark all universes clean.
        for iface in &mut self.interfaces {
            for universe in iface.universes.values_mut() {
                universe.mark_clean();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_counts_a_frame_only_when_something_was_sent() {
        let s = InterfaceStats::default();
        s.record_pass(0, None);
        assert_eq!(s.report().frames, 0);
        s.record_pass(6, None);
        s.record_pass(6, None);
        let r = s.report();
        assert_eq!((r.frames, r.universes, r.error), (2, 6, None));
    }

    #[test]
    fn an_error_shows_while_it_lasts_and_clears_on_the_next_good_pass() {
        let s = InterfaceStats::default();
        s.record_pass(5, Some("unreachable"));
        assert_eq!(s.report().error.as_deref(), Some("unreachable"));
        s.record_pass(6, None);
        assert_eq!(s.report().error, None);
        s.record_pass(5, Some("refused"));
        assert_eq!(s.report().error.as_deref(), Some("refused"));
    }

    #[test]
    fn an_error_is_news_once_per_text_and_again_after_a_good_pass() {
        let s = InterfaceStats::default();
        assert!(s.record_pass(5, Some("unreachable")));
        assert!(!s.record_pass(5, Some("unreachable")));
        assert!(s.record_pass(5, Some("refused")));
        assert!(!s.record_pass(6, None));
        assert!(s.record_pass(5, Some("refused")), "a failure after a good pass is a new run");
    }
}
