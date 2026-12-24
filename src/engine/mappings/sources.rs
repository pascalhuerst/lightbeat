//! Where the values of a mapping's sources come from, as the engine sees them.
//!
//! The sources are global (one keyboard, the setup's controllers, the DMX
//! input hub, the MQTT hub), so a `SourceHub` is installed once on the engine thread and
//! every `InnerGraph`, at any depth, reads it from there, the way `engine::time`
//! hands out the tick's length. The root graph starts each tick with
//! `begin_tick`; the first mapping that needs a kind of source in that tick
//! takes a snapshot of it (one lock for every controller, one per DMX universe,
//! one for all the MQTT topics, none for the keys unless one changed), the rest read the snapshot. A project
//! with no mappings never reaches any of this.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;

use super::model::Source;
use crate::dmx_input::DmxInputHub;
use crate::input_controller::SharedControllers;
use crate::mqtt::{ConnectionSnapshot, MqttHub};

/// The sources, as the app shares them with the engine thread.
#[derive(Clone)]
pub struct SourceHub {
    pub keyboard: KeyboardState,
    pub controllers: SharedControllers,
    pub dmx: DmxInputHub,
    pub mqtt: MqttHub,
}

impl SourceHub {
    pub fn new(controllers: SharedControllers, dmx: DmxInputHub, mqtt: MqttHub) -> Self {
        Self { keyboard: KeyboardState::default(), controllers, dmx, mqtt }
    }
}

// ---------------------------------------------------------------------------
// The keyboard
// ---------------------------------------------------------------------------

/// One key: whether it is down (and with Shift or without, as it went down),
/// and how often it went down and up, per Shift state. The counters are what
/// lets a tap shorter than a tick count: the engine compares them with what it
/// saw last time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KeyCell {
    held: Option<bool>,
    presses: [u64; 2],
    releases: [u64; 2],
}

#[derive(Default)]
struct Keys {
    /// Key names, interned: a mapping looks its slot up once.
    names: Vec<String>,
    cells: Vec<KeyCell>,
}

impl Keys {
    fn slot(&mut self, name: &str) -> usize {
        match self.names.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.names.push(name.to_string());
                self.cells.push(KeyCell::default());
                self.names.len() - 1
            }
        }
    }
}

#[derive(Default)]
struct KeyboardInner {
    /// Bumped by every press and release, so the engine copies the cells only
    /// when something happened.
    version: AtomicU64,
    keys: Mutex<Keys>,
}

/// The keys the UI thread has seen going down and up. The UI is the only
/// thread that sees keys; it calls these from the frame's events and the
/// engine reads the result.
#[derive(Clone, Default)]
pub struct KeyboardState(Arc<KeyboardInner>);

impl KeyboardState {
    /// A key went down (not a key repeat), with Shift held or not.
    pub fn press(&self, key: &str, shift: bool) {
        let mut keys = self.0.keys.lock();
        let slot = keys.slot(key);
        let cell = &mut keys.cells[slot];
        if cell.held.is_some() {
            return;
        }
        cell.held = Some(shift);
        cell.presses[usize::from(shift)] += 1;
        self.0.version.fetch_add(1, Ordering::Release);
    }

    pub fn release(&self, key: &str) {
        let mut keys = self.0.keys.lock();
        let Some(slot) = keys.names.iter().position(|n| n == key) else { return };
        let cell = &mut keys.cells[slot];
        if let Some(shift) = cell.held.take() {
            cell.releases[usize::from(shift)] += 1;
            self.0.version.fetch_add(1, Ordering::Release);
        }
    }

    /// Every key up: the window lost focus, or a text field took the keyboard,
    /// and the key-up events will not come.
    pub fn release_all(&self) {
        let mut keys = self.0.keys.lock();
        let mut any = false;
        for cell in keys.cells.iter_mut() {
            if let Some(shift) = cell.held.take() {
                cell.releases[usize::from(shift)] += 1;
                any = true;
            }
        }
        if any {
            self.0.version.fetch_add(1, Ordering::Release);
        }
    }

    /// The slot of `key`. A key seen for the first time makes the engine's
    /// copy of the cells stale, since it has no cell for it yet.
    pub(super) fn slot(&self, key: &str) -> usize {
        let mut keys = self.0.keys.lock();
        let known = keys.names.len();
        let slot = keys.slot(key);
        if keys.names.len() != known {
            self.0.version.fetch_add(1, Ordering::Release);
        }
        slot
    }

    fn version(&self) -> u64 {
        self.0.version.load(Ordering::Acquire)
    }

    fn copy_into(&self, out: &mut Vec<KeyCell>) {
        let keys = self.0.keys.lock();
        out.clear();
        out.extend_from_slice(&keys.cells);
    }
}

// ---------------------------------------------------------------------------
// What a source reads
// ---------------------------------------------------------------------------

/// One source's value in this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    /// The source is not there (no such controller or input, DMX input gone or
    /// silent so far).
    Missing,
    Continuous(f32),
    /// `counts` are how many presses and releases there have ever been, for a
    /// source that counts (keys); one that does not is compared tick to tick.
    Binary { held: bool, counts: Option<(u64, u64)> },
}

struct CtrlSnap {
    id: u32,
    /// (input id, value, binary)
    inputs: Vec<(u32, f32, bool)>,
}

struct DmxSnap {
    input_id: u32,
    universe: u16,
    epoch: u64,
    present: bool,
    data: Box<[u8; 512]>,
}

struct Installed {
    hub: SourceHub,
    epoch: u64,
    keys_version: u64,
    keys: Vec<KeyCell>,
    ctrl_epoch: u64,
    ctrl: Vec<CtrlSnap>,
    dmx: Vec<DmxSnap>,
    mqtt_epoch: u64,
    mqtt: Vec<ConnectionSnapshot>,
}

impl Installed {
    fn sync_keys(&mut self) {
        let v = self.hub.keyboard.version();
        if v != self.keys_version {
            self.hub.keyboard.copy_into(&mut self.keys);
            self.keys_version = v;
        }
    }

    fn sync_controllers(&mut self) {
        if self.ctrl_epoch == self.epoch {
            return;
        }
        self.ctrl_epoch = self.epoch;
        let state = self.hub.controllers.lock();
        // Entries are reused so a steady tick allocates nothing.
        self.ctrl.truncate(state.len());
        for (k, c) in state.iter().enumerate() {
            if k == self.ctrl.len() {
                self.ctrl.push(CtrlSnap { id: c.id, inputs: Vec::new() });
            }
            let snap = &mut self.ctrl[k];
            snap.id = c.id;
            snap.inputs.clear();
            snap.inputs.extend(
                c.inputs.iter().enumerate().map(|(i, input)| (input.id, c.values.get(i).copied().unwrap_or(0.0), input.source.is_binary())),
            );
        }
    }

    fn sync_mqtt(&mut self) {
        if self.mqtt_epoch == self.epoch {
            return;
        }
        self.mqtt_epoch = self.epoch;
        self.hub.mqtt.snapshot_into(&mut self.mqtt);
    }

    fn dmx_universe(&mut self, input_id: u32, universe: u16) -> &DmxSnap {
        let k = match self.dmx.iter().position(|d| d.input_id == input_id && d.universe == universe) {
            Some(k) => k,
            None => {
                self.dmx.push(DmxSnap { input_id, universe, epoch: u64::MAX, present: false, data: Box::new([0; 512]) });
                self.dmx.len() - 1
            }
        };
        let epoch = self.epoch;
        let snap = &mut self.dmx[k];
        if snap.epoch != epoch {
            snap.epoch = epoch;
            snap.present = self.hub.dmx.read_universe(input_id, universe, &mut snap.data);
        }
        snap
    }

    fn read(&mut self, source: &Source, key_slot: Option<usize>) -> Reading {
        match source {
            Source::Key { shift, .. } => {
                let Some(slot) = key_slot else { return Reading::Missing };
                self.sync_keys();
                let Some(cell) = self.keys.get(slot) else { return Reading::Missing };
                let s = usize::from(*shift);
                Reading::Binary { held: cell.held == Some(*shift), counts: Some((cell.presses[s], cell.releases[s])) }
            }
            Source::Controller { controller_id, input_id } => {
                self.sync_controllers();
                let found = self.ctrl.iter().find(|c| c.id == *controller_id).and_then(|c| c.inputs.iter().find(|i| i.0 == *input_id));
                match found {
                    None => Reading::Missing,
                    Some(&(_, value, true)) => Reading::Binary { held: value > 0.5, counts: None },
                    Some(&(_, value, false)) => Reading::Continuous(value),
                }
            }
            Source::Mqtt { connection_id, topic_id } => {
                self.sync_mqtt();
                let found = self
                    .mqtt
                    .iter()
                    .find(|c| c.connection_id == *connection_id)
                    .and_then(|c| c.topics.iter().find(|t| t.0 == *topic_id));
                match found {
                    // A topic that has not spoken has no value to follow.
                    Some((_, read, _)) if !read.present => Reading::Missing,
                    Some((_, read, true)) => Reading::Binary { held: read.held, counts: Some((read.presses, read.releases)) },
                    Some((_, read, false)) => Reading::Continuous(read.value),
                    None => Reading::Missing,
                }
            }
            Source::Dmx { input_id, universe, channel } => {
                let snap = self.dmx_universe(*input_id, *universe);
                match (snap.present, snap.data.get(usize::from(*channel).wrapping_sub(1))) {
                    (true, Some(&v)) => Reading::Continuous(f32::from(v) / 255.0),
                    _ => Reading::Missing,
                }
            }
        }
    }
}

thread_local! {
    static HUB: RefCell<Option<Installed>> = const { RefCell::new(None) };
}

/// Make `hub` the sources of this thread's engine. The engine thread does it
/// once when it starts; a test that ticks a graph does it for its own thread.
pub fn install(hub: SourceHub) {
    HUB.with(|h| {
        *h.borrow_mut() = Some(Installed {
            hub,
            epoch: 0,
            keys_version: u64::MAX,
            keys: Vec::new(),
            ctrl_epoch: u64::MAX,
            ctrl: Vec::new(),
            dmx: Vec::new(),
            mqtt_epoch: u64::MAX,
            mqtt: Vec::new(),
        });
    });
}

/// The root graph's tick starts: what was read last tick is stale.
pub fn begin_tick() {
    HUB.with(|h| {
        if let Some(i) = h.borrow_mut().as_mut() {
            i.epoch = i.epoch.wrapping_add(1);
        }
    });
}

/// How many ticks the root has begun. A graph that ran last tick has the
/// previous number; one that was left out (a disabled subgraph) sees a gap.
pub fn tick_number() -> u64 {
    HUB.with(|h| h.borrow().as_ref().map_or(0, |i| i.epoch))
}

/// The slot of a key in the keyboard, for `read`. `None` for a source that is
/// not a key, or when no hub is installed.
pub(super) fn key_slot(source: &Source) -> Option<usize> {
    let Source::Key { key, .. } = source else { return None };
    HUB.with(|h| h.borrow().as_ref().map(|i| i.hub.keyboard.slot(key)))
}

/// `source`'s value this tick. `key_slot` is what `key_slot` answered for it.
pub(super) fn read(source: &Source, key_slot: Option<usize>) -> Reading {
    HUB.with(|h| h.borrow_mut().as_mut().map_or(Reading::Missing, |i| i.read(source, key_slot)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::input_controller::{
        ConnectionStatus, ControllerRuntime, InputController, InputControllerKind, InputSource, LearnedInput,
        midi::MidiSource,
    };
    use std::net::Ipv4Addr;

    pub(crate) fn controller(id: u32, inputs: Vec<(u32, MidiSource)>) -> ControllerRuntime {
        let mut c = ControllerRuntime::from_persistent(&InputController {
            id,
            name: format!("Pad {id}"),
            kind: InputControllerKind::Midi { hw_port_name: String::new() },
            inputs: inputs
                .into_iter()
                .map(|(iid, s)| LearnedInput {
                    id: iid,
                    name: s.label(),
                    source: InputSource::Midi(s),
                    mode: crate::input_controller::InputBindingMode::Value,
                    disable_feedback: false,
                })
                .collect(),
        });
        c.status = ConnectionStatus::Connected;
        c
    }

    fn hub() -> SourceHub {
        let controllers: SharedControllers = Arc::new(Mutex::new(vec![controller(
            1,
            vec![(10, MidiSource::Cc { channel: 1, controller: 7 }), (11, MidiSource::Note { channel: 1, note: 36 })],
        )]));
        let h = SourceHub::new(controllers, DmxInputHub::idle(), MqttHub::idle());
        install(h.clone());
        h
    }

    #[test]
    fn a_key_tap_between_two_reads_leaves_its_counters_behind() {
        let h = hub();
        let q = Source::Key { key: "Q".into(), shift: false };
        let slot = key_slot(&q);
        begin_tick();
        assert_eq!(read(&q, slot), Reading::Binary { held: false, counts: Some((0, 0)) });
        h.keyboard.press("Q", false);
        h.keyboard.release("Q");
        begin_tick();
        assert_eq!(read(&q, slot), Reading::Binary { held: false, counts: Some((1, 1)) });
    }

    #[test]
    fn a_key_first_named_by_a_mapping_is_there_for_the_engine_at_once() {
        let h = hub();
        h.keyboard.press("A", false);
        let late = Source::Key { key: "L".into(), shift: false };
        begin_tick();
        assert_eq!(read(&Source::Key { key: "A".into(), shift: false }, key_slot(&Source::Key { key: "A".into(), shift: false })), Reading::Binary { held: true, counts: Some((1, 0)) });
        let slot = key_slot(&late);
        h.keyboard.release("never pressed");
        assert_eq!(read(&late, slot), Reading::Binary { held: false, counts: Some((0, 0)) });
    }

    #[test]
    fn shift_makes_another_key_of_it() {
        let h = hub();
        let plain = Source::Key { key: "Q".into(), shift: false };
        let shifted = Source::Key { key: "Q".into(), shift: true };
        h.keyboard.press("Q", true);
        begin_tick();
        assert_eq!(read(&plain, key_slot(&plain)), Reading::Binary { held: false, counts: Some((0, 0)) });
        assert_eq!(read(&shifted, key_slot(&shifted)), Reading::Binary { held: true, counts: Some((1, 0)) });
        h.keyboard.release_all();
        begin_tick();
        assert_eq!(read(&shifted, key_slot(&shifted)), Reading::Binary { held: false, counts: Some((1, 1)) });
    }

    #[test]
    fn a_repeating_key_counts_once() {
        let h = hub();
        h.keyboard.press("A", false);
        h.keyboard.press("A", false);
        h.keyboard.press("A", false);
        let a = Source::Key { key: "A".into(), shift: false };
        begin_tick();
        assert_eq!(read(&a, key_slot(&a)), Reading::Binary { held: true, counts: Some((1, 0)) });
    }

    #[test]
    fn a_controller_input_reads_its_value_and_whether_it_is_binary() {
        let h = hub();
        h.controllers.lock()[0].values = vec![0.5, 1.0];
        begin_tick();
        let fader = Source::Controller { controller_id: 1, input_id: 10 };
        let pad = Source::Controller { controller_id: 1, input_id: 11 };
        assert_eq!(read(&fader, None), Reading::Continuous(0.5));
        assert_eq!(read(&pad, None), Reading::Binary { held: true, counts: None });
        for gone in [Source::Controller { controller_id: 2, input_id: 10 }, Source::Controller { controller_id: 1, input_id: 99 }] {
            assert_eq!(read(&gone, None), Reading::Missing);
        }
    }

    #[test]
    fn a_snapshot_lasts_the_tick() {
        let h = hub();
        h.controllers.lock()[0].values = vec![0.25, 0.0];
        begin_tick();
        let fader = Source::Controller { controller_id: 1, input_id: 10 };
        assert_eq!(read(&fader, None), Reading::Continuous(0.25));
        h.controllers.lock()[0].values = vec![0.75, 0.0];
        assert_eq!(read(&fader, None), Reading::Continuous(0.25), "every mapping of a tick sees the same value");
        begin_tick();
        assert_eq!(read(&fader, None), Reading::Continuous(0.75));
    }

    #[test]
    fn a_dmx_channel_reads_as_a_level_once_its_input_has_spoken() {
        use crate::dmx_input::DmxInputConfig;
        let h = hub();
        h.dmx.set_inputs(&[DmxInputConfig::new_art_net(4, "Desk")]);
        let ch = Source::Dmx { input_id: 4, universe: 0, channel: 3 };
        begin_tick();
        assert_eq!(read(&ch, None), Reading::Missing, "nothing received yet");
        h.dmx.apply_dmx(0, &[0, 0, 255, 51], Ipv4Addr::new(2, 0, 0, 1));
        begin_tick();
        assert_eq!(read(&ch, None), Reading::Continuous(1.0));
        let four = Source::Dmx { input_id: 4, universe: 0, channel: 4 };
        assert_eq!(read(&four, None), Reading::Continuous(0.2));
        assert_eq!(read(&Source::Dmx { input_id: 9, universe: 0, channel: 3 }, None), Reading::Missing, "no such input");
        assert_eq!(read(&Source::Dmx { input_id: 4, universe: 1, channel: 3 }, None), Reading::Missing, "not one of its universes");
        assert_eq!(read(&Source::Dmx { input_id: 4, universe: 0, channel: 600 }, None), Reading::Missing);
    }

    #[test]
    fn an_mqtt_topic_reads_as_a_level_or_with_the_counters_of_a_switch() {
        use crate::mqtt::{MqttConnection, MqttTopic};
        let h = hub();
        let mut c = MqttConnection::new(2, "Home");
        c.topics = vec![
            MqttTopic { id: 1, topic: "k/switch".into(), binary: true, ..MqttTopic::new(1) },
            MqttTopic { id: 2, topic: "k/dimmer".into(), max: 100.0, ..MqttTopic::new(2) },
        ];
        h.mqtt.set_connections(&[c]);
        let switch = Source::Mqtt { connection_id: 2, topic_id: 1 };
        let dimmer = Source::Mqtt { connection_id: 2, topic_id: 2 };
        begin_tick();
        assert_eq!(read(&switch, None), Reading::Missing, "nothing received yet");
        h.mqtt.apply_message(2, "k/switch", b"OFF", false);
        h.mqtt.apply_message(2, "k/dimmer", b"25", false);
        begin_tick();
        assert_eq!(read(&switch, None), Reading::Binary { held: false, counts: Some((0, 0)) });
        assert_eq!(read(&dimmer, None), Reading::Continuous(0.25));
        h.mqtt.apply_message(2, "k/switch", b"ON", false);
        h.mqtt.apply_message(2, "k/switch", b"OFF", false);
        begin_tick();
        assert_eq!(read(&switch, None), Reading::Binary { held: false, counts: Some((1, 1)) }, "a tap between two ticks is kept");
        assert_eq!(read(&Source::Mqtt { connection_id: 9, topic_id: 1 }, None), Reading::Missing);
        assert_eq!(read(&Source::Mqtt { connection_id: 2, topic_id: 9 }, None), Reading::Missing);
    }

    #[test]
    fn without_a_hub_everything_is_missing() {
        HUB.with(|h| *h.borrow_mut() = None);
        begin_tick();
        let q = Source::Key { key: "Q".into(), shift: false };
        assert_eq!(key_slot(&q), None);
        assert_eq!(read(&q, None), Reading::Missing);
    }
}
