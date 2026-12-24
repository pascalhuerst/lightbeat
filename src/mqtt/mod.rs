//! MQTT: switches and sensors from a broker (Mosquitto) as signals, and
//! values back out to it.
//!
//! A *connection* in the setup is one broker with the *topics* worth reading.
//! The hub runs one worker thread per enabled connection (`client.rs`), keeps
//! the latest value of every topic and counts what happened to it, so that a
//! tap shorter than a tick or a UI frame is never lost: the MQTT Input node and
//! the mappings compare counters with what they saw last, the way the keyboard
//! and the MIDI hub do. The hub also lists what the broker sends under a
//! connection's learn filter, for Learn and Browse.

pub mod client;
pub mod packet;
pub mod payload;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};

use payload::{Reading, read_payload, suggest_path, to_unit, topic_matches};

pub const DEFAULT_PORT: u16 = 1883;
pub const DEFAULT_CLIENT_ID: &str = "lightbeat";
pub const DEFAULT_LEARN_FILTER: &str = "#";

/// How long the learn filter stays subscribed after it was last asked for.
/// Asked for every frame while the page, the browse list or a learn is on
/// screen, so the broker is only flooded while somebody looks.
const WATCH_LINGER: Duration = Duration::from_secs(2);
/// How long after the broker has answered the subscription to the learn
/// filter its first messages are left alone. The retained ones carry a flag
/// and are ignored anyway; this is for a broker that does not set it.
pub const LEARN_SETTLE: Duration = Duration::from_millis(300);
/// A topic under the learn filter that has not spoken for this long leaves the list.
const SEEN_WINDOW: Duration = Duration::from_secs(10);
const MAX_SEEN: usize = 200;
const MAX_EVENTS: usize = 256;
/// Messages waiting for the worker; the oldest go first when a broker is gone.
const MAX_OUTBOX: usize = 256;
/// The payload text kept for the UI.
const RAW_CHARS: usize = 120;

fn enabled_by_default() -> bool {
    true
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_client_id() -> String {
    DEFAULT_CLIENT_ID.to_string()
}

fn default_learn_filter() -> String {
    DEFAULT_LEARN_FILTER.to_string()
}

fn one() -> f32 {
    1.0
}

/// How a payload becomes a number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ValueRead {
    /// The key to read when the payload is JSON ("state", "attributes.brightness");
    /// empty when the payload is the value itself.
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MqttTopic {
    /// Stays with the topic when others are added or removed.
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub value: ValueRead,
    /// Gives on and off (a switch, a door) rather than a level. Learned from
    /// the words the topic sends; what mappings ask to tell the two apart.
    #[serde(default)]
    pub binary: bool,
    /// The numbers that become 0 and 1.
    #[serde(default)]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
}

impl MqttTopic {
    pub fn new(id: u32) -> Self {
        Self { id, name: String::new(), topic: String::new(), value: ValueRead::default(), binary: false, min: 0.0, max: 1.0 }
    }

    /// A topic made from one that was heard: named after its last levels, with
    /// the kind and a likely range read off the payload.
    pub fn learned(id: u32, topic: &str, path: &str, reading: Reading) -> Self {
        let (min, max) = if reading.word { (0.0, 1.0) } else { payload::guess_range(reading.number) };
        Self {
            id,
            name: payload::name_from_topic(topic),
            topic: topic.to_string(),
            value: ValueRead { path: path.to_string() },
            binary: reading.word,
            min,
            max,
        }
    }

    /// The name for lists: what it was called, else its topic.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() { &self.topic } else { &self.name }
    }

    /// What `text` says, 0..1, and whether it said it in words.
    pub fn read(&self, text: &str) -> Option<(f32, bool)> {
        let r = read_payload(text, &self.value.path)?;
        Some((if r.word { r.number } else { to_unit(r.number, self.min, self.max) }, r.word))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MqttConnection {
    pub id: u32,
    pub name: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    /// Kept in `setup.json` as typed, and so in an exported setup too.
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_client_id")]
    pub client_id: String,
    /// What Learn and Browse listen to (`#` is everything the broker has).
    #[serde(default = "default_learn_filter")]
    pub learn_filter: String,
    #[serde(default)]
    pub topics: Vec<MqttTopic>,
}

impl MqttConnection {
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            enabled: true,
            host: String::new(),
            port: DEFAULT_PORT,
            username: String::new(),
            password: String::new(),
            client_id: DEFAULT_CLIENT_ID.to_string(),
            learn_filter: DEFAULT_LEARN_FILTER.to_string(),
            topics: Vec::new(),
        }
    }

    /// What it takes to be connected: a change in any of these is a new connection.
    fn key(&self) -> ConnectKey {
        ConnectKey {
            host: self.host.trim().to_string(),
            port: self.port,
            username: self.username.clone(),
            password: self.password.clone(),
            client_id: self.client_id.clone(),
        }
    }

    pub fn next_topic_id(&self) -> u32 {
        self.topics.iter().map(|t| t.id).max().map_or(1, |m| m + 1)
    }
}

/// Everything a worker needs to reach the broker.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectKey {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub client_id: String,
}

/// Where a connection stands.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum LinkState {
    /// Disabled, or without an address.
    #[default]
    Off,
    Connecting,
    Connected,
    /// The last attempt failed; the worker tries again after a pause.
    Error(String),
}

/// What a node or a mapping reads of one topic.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TopicRead {
    /// A message that says something has arrived.
    pub present: bool,
    /// 0..1.
    pub value: f32,
    /// At or above one half.
    pub held: bool,
    /// How often the value went up through one half and came down again.
    pub presses: u64,
    pub releases: u64,
}

/// One connection's topics for the mappings, in one lock.
#[derive(Debug, Clone, Default)]
pub struct ConnectionSnapshot {
    pub connection_id: u32,
    /// (topic id, what it reads, whether it is binary)
    pub topics: Vec<(u32, TopicRead, bool)>,
}

#[derive(Debug, Clone, Default)]
struct TopicRuntime {
    value: Option<f32>,
    held: bool,
    word: bool,
    raw: String,
    changes: u64,
    presses: u64,
    releases: u64,
    last_rx: Option<Instant>,
}

/// A topic heard under the learn filter.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenTopic {
    pub topic: String,
    pub raw: String,
    pub reading: Option<Reading>,
    /// The key path to read when the payload is a JSON object.
    pub path: String,
    pub last: Instant,
}

/// A change heard: a known topic whose value moved, or an unknown one under
/// the learn filter that said something new. Never a retained message, which
/// is the broker's state from before and not something that happened.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub connection: u32,
    pub topic: String,
    /// The configured topic it belongs to, if any.
    pub topic_id: Option<u32>,
    /// 0..1 for a known topic, the number as sent for an unknown one.
    pub value: f32,
    pub binary: bool,
    pub path: String,
    pub reading: Option<Reading>,
    pub at: Instant,
}

struct Runtime {
    link: LinkState,
    /// Counts the connects, so a node knows the broker has forgotten what it
    /// was sent.
    session: u64,
    notice: Option<String>,
    topics: HashMap<u32, TopicRuntime>,
    seen: Vec<SeenTopic>,
    messages: u64,
    last_rx: Option<Instant>,
    rate: f32,
    window_start: Instant,
    window_count: u32,
    watch_until: Option<Instant>,
    /// The learn filter has been subscribed and answered.
    filter_ready: Option<Instant>,
}

impl Runtime {
    fn new() -> Self {
        Self {
            link: LinkState::Off,
            session: 0,
            notice: None,
            topics: HashMap::new(),
            seen: Vec::new(),
            messages: 0,
            last_rx: None,
            rate: 0.0,
            window_start: Instant::now(),
            window_count: 0,
            watch_until: None,
            filter_ready: None,
        }
    }

    fn count_message(&mut self, now: Instant) {
        self.messages += 1;
        self.last_rx = Some(now);
        self.window_count += 1;
        let elapsed = now.duration_since(self.window_start);
        if elapsed >= Duration::from_secs(1) {
            self.rate = self.window_count as f32 / elapsed.as_secs_f32();
            self.window_count = 0;
            self.window_start = now;
        }
    }

    fn watching(&self, now: Instant) -> bool {
        self.watch_until.is_some_and(|t| now < t)
    }
}

/// A message for the worker to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub topic: String,
    pub payload: Vec<u8>,
    pub retain: bool,
}

struct WorkerSlot {
    generation: u64,
    key: ConnectKey,
}

/// The filters a worker should be subscribed to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wanted {
    /// Sorted, without repeats.
    pub filters: Vec<String>,
    /// The learn filter, when it is among them.
    pub learn: Option<String>,
}

#[derive(Default)]
pub struct MqttState {
    connections: Vec<MqttConnection>,
    runtime: HashMap<u32, Runtime>,
    outbox: HashMap<u32, VecDeque<Outgoing>>,
    workers: HashMap<u32, WorkerSlot>,
    events: VecDeque<Event>,
    seq: u64,
    next_generation: u64,
    /// Whether `set_connections` starts worker threads (not in tests that
    /// only look at the bookkeeping).
    spawn_workers: bool,
}

/// What the setup page shows of one topic.
#[derive(Debug, Clone, PartialEq)]
pub struct TopicStatus {
    pub id: u32,
    pub raw: String,
    pub value: Option<f32>,
    pub word: bool,
    pub last_rx: Option<Instant>,
    pub changes: u64,
}

/// What the setup page shows of one connection.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionStatus {
    pub link: LinkState,
    pub notice: Option<String>,
    pub rate: f32,
    pub last_rx: Option<Instant>,
    pub topics: Vec<TopicStatus>,
}

#[derive(Clone)]
pub struct MqttHub(Arc<Mutex<MqttState>>);

impl MqttHub {
    /// A hub that starts a worker for every enabled connection it is given.
    pub fn start() -> Self {
        let hub = Self::idle();
        hub.lock().spawn_workers = true;
        hub
    }

    /// A hub without workers: nothing connects, and tests feed it messages.
    pub fn idle() -> Self {
        Self(Arc::new(Mutex::new(MqttState::default())))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, MqttState> {
        self.0.lock()
    }

    // -- the setup ------------------------------------------------------------

    /// Take the connections of the setup. A connection whose address, login or
    /// client id changed (or that was switched on) gets a new worker; one
    /// switched off or removed has its worker end.
    pub fn set_connections(&self, connections: &[MqttConnection]) {
        let mut s = self.lock();
        s.connections = connections.to_vec();
        let ids: Vec<u32> = connections.iter().map(|c| c.id).collect();
        s.runtime.retain(|id, _| ids.contains(id));
        s.outbox.retain(|id, _| ids.contains(id));
        for c in connections {
            let topic_ids: Vec<u32> = c.topics.iter().map(|t| t.id).collect();
            let rt = s.runtime.entry(c.id).or_insert_with(Runtime::new);
            rt.topics.retain(|id, _| topic_ids.contains(id));
        }
        s.workers.retain(|id, _| connections.iter().any(|c| c.id == *id && c.enabled && !c.host.trim().is_empty()));
        for c in connections {
            let wanted = c.enabled && !c.host.trim().is_empty();
            if !wanted {
                if let Some(rt) = s.runtime.get_mut(&c.id) {
                    rt.link = LinkState::Off;
                    rt.filter_ready = None;
                }
                continue;
            }
            let key = c.key();
            if s.workers.get(&c.id).is_some_and(|w| w.key == key) {
                continue;
            }
            s.next_generation += 1;
            let generation = s.next_generation;
            s.workers.insert(c.id, WorkerSlot { generation, key });
            if s.spawn_workers {
                let hub = self.clone();
                let id = c.id;
                std::thread::Builder::new()
                    .name(format!("lightbeat-mqtt-{id}"))
                    .spawn(move || client::run(hub, id, generation))
                    .expect("spawn the MQTT worker");
            }
        }
    }

    pub fn export(&self) -> Vec<MqttConnection> {
        self.lock().connections.clone()
    }

    pub fn connection_choices(&self) -> Vec<(u32, String)> {
        self.lock().connections.iter().map(|c| (c.id, c.name.clone())).collect()
    }

    pub fn connection_name(&self, id: u32) -> Option<String> {
        self.lock().connections.iter().find(|c| c.id == id).map(|c| c.name.clone())
    }

    /// (id, name, binary) of the topics of connection `id`.
    pub fn topic_choices(&self, id: u32) -> Vec<(u32, String, bool)> {
        let s = self.lock();
        let Some(c) = s.connections.iter().find(|c| c.id == id) else { return Vec::new() };
        c.topics.iter().map(|t| (t.id, t.display_name().to_string(), t.binary)).collect()
    }

    /// Add a topic heard on the wire to connection `id`, unless one for the same
    /// topic is there already. The id and whether it is new.
    pub fn add_learned(&self, id: u32, topic: &str, path: &str, reading: Reading) -> Option<(u32, bool)> {
        let mut s = self.lock();
        let c = s.connections.iter_mut().find(|c| c.id == id)?;
        if let Some(t) = c.topics.iter().find(|t| t.topic == topic) {
            return Some((t.id, false));
        }
        let topic_id = c.next_topic_id();
        c.topics.push(MqttTopic::learned(topic_id, topic, path, reading));
        Some((topic_id, true))
    }

    // -- what the setup page and the nodes show --------------------------------

    pub fn status(&self, id: u32) -> Option<ConnectionStatus> {
        let s = self.lock();
        let c = s.connections.iter().find(|c| c.id == id)?;
        let empty = Runtime::new();
        let rt = s.runtime.get(&id).unwrap_or(&empty);
        let now = Instant::now();
        let topics = c
            .topics
            .iter()
            .map(|t| {
                let r = rt.topics.get(&t.id).cloned().unwrap_or_default();
                TopicStatus { id: t.id, raw: r.raw, value: r.value, word: r.word, last_rx: r.last_rx, changes: r.changes }
            })
            .collect();
        let quiet = rt.last_rx.is_none_or(|t| now.duration_since(t) > Duration::from_secs(2));
        Some(ConnectionStatus {
            link: rt.link.clone(),
            notice: rt.notice.clone(),
            rate: if quiet { 0.0 } else { rt.rate },
            last_rx: rt.last_rx,
            topics,
        })
    }

    pub fn connected(&self, id: u32) -> bool {
        self.lock().runtime.get(&id).is_some_and(|r| r.link == LinkState::Connected)
    }

    /// How many times the connection has been made. A node that sent values
    /// sends them all again when it changes.
    pub fn session(&self, id: u32) -> u64 {
        self.lock().runtime.get(&id).map_or(0, |r| r.session)
    }

    /// Fill `out` with what `topic_ids` of connection `id` read, one each. True
    /// while the connection is up.
    pub fn read_topics(&self, id: u32, topic_ids: &[u32], out: &mut Vec<TopicRead>) -> bool {
        out.clear();
        let s = self.lock();
        let rt = s.runtime.get(&id);
        out.extend(topic_ids.iter().map(|t| rt.and_then(|r| r.topics.get(t)).map(topic_read).unwrap_or_default()));
        rt.is_some_and(|r| r.link == LinkState::Connected)
    }

    /// What every enabled connection's topics read, for the mappings: one lock
    /// for all of them. Entries are reused so a steady tick allocates nothing.
    pub fn snapshot_into(&self, out: &mut Vec<ConnectionSnapshot>) {
        let s = self.lock();
        let enabled: Vec<&MqttConnection> = s.connections.iter().filter(|c| c.enabled).collect();
        out.truncate(enabled.len());
        for (k, c) in enabled.into_iter().enumerate() {
            if k == out.len() {
                out.push(ConnectionSnapshot::default());
            }
            let snap = &mut out[k];
            snap.connection_id = c.id;
            snap.topics.clear();
            let rt = s.runtime.get(&c.id);
            snap.topics.extend(
                c.topics.iter().map(|t| (t.id, rt.and_then(|r| r.topics.get(&t.id)).map(topic_read).unwrap_or_default(), t.binary)),
            );
        }
    }

    // -- watching the broker, for Learn and Browse ----------------------------

    /// Ask for the learn filter of connection `id` (every connection, for
    /// `None`) to be listened to for a little while from now.
    pub fn watch(&self, id: Option<u32>) {
        let until = Instant::now() + WATCH_LINGER;
        let mut s = self.lock();
        for (cid, rt) in s.runtime.iter_mut() {
            if id.is_none_or(|i| i == *cid) {
                rt.watch_until = Some(until);
            }
        }
    }

    /// Topics heard under the learn filter lately, newest first.
    pub fn seen(&self, id: u32) -> Vec<SeenTopic> {
        let s = self.lock();
        let mut out: Vec<SeenTopic> = s
            .runtime
            .get(&id)
            .map(|r| r.seen.iter().filter(|t| t.last.elapsed() < SEEN_WINDOW).cloned().collect())
            .unwrap_or_default();
        out.sort_by_key(|t| std::cmp::Reverse(t.last));
        out
    }

    /// When the learn filter of connection `id` was subscribed and answered;
    /// what the broker kept (retained messages) arrives right after.
    pub fn filter_ready(&self, id: u32) -> Option<Instant> {
        self.lock().runtime.get(&id).and_then(|r| r.filter_ready)
    }

    pub fn latest_event_seq(&self) -> u64 {
        self.lock().seq
    }

    pub fn events_since(&self, since: u64) -> Vec<Event> {
        self.lock().events.iter().filter(|e| e.seq > since).cloned().collect()
    }

    /// Add the topic an event of the learn filter came from to its connection.
    /// Not for what a known topic did, not for a message that came before the
    /// filter had settled, and not for a switch going off: that says nothing
    /// about which one was meant. The id and whether it is new.
    pub fn adopt(&self, e: &Event, settle: Duration) -> Option<(u32, bool)> {
        if e.topic_id.is_some() || (e.binary && e.value <= 0.5) {
            return None;
        }
        let ready = self.filter_ready(e.connection)?;
        if e.at < ready + settle {
            return None;
        }
        self.add_learned(e.connection, &e.topic, &e.path, e.reading?)
    }

    /// Enabled connections, in order, with their ids.
    pub fn enabled_ids(&self) -> Vec<u32> {
        self.lock().connections.iter().filter(|c| c.enabled).map(|c| c.id).collect()
    }

    // -- publishing -------------------------------------------------------------

    /// Queue a message for connection `id`. Dropped while the connection is
    /// not up (a node sends everything again when `session` changes), and the
    /// oldest go when a broker takes too long.
    pub fn publish(&self, id: u32, topic: &str, payload: &str, retain: bool) {
        let mut s = self.lock();
        if !s.runtime.get(&id).is_some_and(|r| r.link == LinkState::Connected) {
            return;
        }
        let queue = s.outbox.entry(id).or_default();
        if queue.len() >= MAX_OUTBOX {
            queue.pop_front();
        }
        queue.push_back(Outgoing { topic: topic.to_string(), payload: payload.as_bytes().to_vec(), retain });
    }

    // -- the worker ---------------------------------------------------------------

    /// Whether worker `generation` of connection `id` is still the one wanted.
    pub(crate) fn alive(&self, id: u32, generation: u64) -> bool {
        self.lock().workers.get(&id).is_some_and(|w| w.generation == generation)
    }

    pub(crate) fn connect_key(&self, id: u32) -> Option<ConnectKey> {
        self.lock().workers.get(&id).map(|w| w.key.clone())
    }

    pub(crate) fn set_link(&self, id: u32, generation: u64, link: LinkState) {
        let mut s = self.lock();
        if s.workers.get(&id).is_none_or(|w| w.generation != generation) {
            return;
        }
        let Some(rt) = s.runtime.get_mut(&id) else { return };
        if link == LinkState::Connected {
            rt.session += 1;
            rt.notice = None;
        }
        if !matches!(link, LinkState::Connected) {
            rt.filter_ready = None;
        }
        rt.link = link;
    }

    /// Bring a connection up or down as a worker would, for tests of what
    /// reads from the hub.
    #[cfg(test)]
    pub(crate) fn force_link(&self, id: u32, link: LinkState) {
        let generation = self.lock().workers.get(&id).map_or(0, |w| w.generation);
        self.set_link(id, generation, link);
    }

    pub(crate) fn set_notice(&self, id: u32, notice: String) {
        if let Some(rt) = self.lock().runtime.get_mut(&id) {
            rt.notice = Some(notice);
        }
    }

    pub(crate) fn current_link(&self, id: u32) -> LinkState {
        self.lock().runtime.get(&id).map(|r| r.link.clone()).unwrap_or_default()
    }

    pub(crate) fn set_filter_ready(&self, id: u32, ready: bool) {
        if let Some(rt) = self.lock().runtime.get_mut(&id) {
            rt.filter_ready = ready.then(Instant::now);
        }
    }

    pub(crate) fn wanted(&self, id: u32) -> Wanted {
        let s = self.lock();
        let Some(c) = s.connections.iter().find(|c| c.id == id) else { return Wanted::default() };
        let mut filters: Vec<String> = c.topics.iter().map(|t| t.topic.trim().to_string()).filter(|t| !t.is_empty()).collect();
        let learn = s
            .runtime
            .get(&id)
            .is_some_and(|r| r.watching(Instant::now()))
            .then(|| c.learn_filter.trim().to_string())
            .filter(|f| !f.is_empty());
        filters.extend(learn.clone());
        filters.sort();
        filters.dedup();
        Wanted { filters, learn }
    }

    pub(crate) fn take_outbox(&self, id: u32) -> Vec<Outgoing> {
        self.lock().outbox.get_mut(&id).map(|q| q.drain(..).collect()).unwrap_or_default()
    }

    /// Take a received message in. `retained` is the broker's flag: set on what
    /// it kept and hands over on subscribing, clear on what is sent live.
    pub fn apply_message(&self, id: u32, topic: &str, payload: &[u8], retained: bool) {
        let text = String::from_utf8_lossy(payload);
        let mut s = self.lock();
        let s = &mut *s;
        let Some(c) = s.connections.iter().find(|c| c.id == id && c.enabled) else { return };
        let Some(rt) = s.runtime.get_mut(&id) else { return };
        let now = Instant::now();
        rt.count_message(now);
        let raw: String = text.chars().take(RAW_CHARS).collect();

        let mut known = false;
        for t in c.topics.iter().filter(|t| !t.topic.trim().is_empty() && topic_matches(t.topic.trim(), topic)) {
            known = true;
            let run = rt.topics.entry(t.id).or_default();
            run.raw.clone_from(&raw);
            run.last_rx = Some(now);
            let Some((unit, word)) = t.read(&text) else { continue };
            let held = unit >= 0.5;
            if !retained {
                if held && !run.held {
                    run.presses += 1;
                } else if !held && run.held {
                    run.releases += 1;
                }
                if run.value != Some(unit) {
                    run.changes += 1;
                    s.seq += 1;
                    s.events.push_back(Event {
                        seq: s.seq,
                        connection: id,
                        topic: topic.to_string(),
                        topic_id: Some(t.id),
                        value: unit,
                        binary: t.binary,
                        path: t.value.path.clone(),
                        reading: None,
                        at: now,
                    });
                }
            }
            run.value = Some(unit);
            run.held = held;
            run.word = word;
        }

        if !known && rt.watching(now) && topic_matches(c.learn_filter.trim(), topic) {
            let path = suggest_path(&text).unwrap_or_default();
            let reading = read_payload(&text, &path);
            let previous = rt.seen.iter().find(|t| t.topic == topic).map(|t| t.reading);
            let moved = !retained && reading.is_some() && previous.is_none_or(|p| p != reading);
            match rt.seen.iter_mut().find(|t| t.topic == topic) {
                Some(seen) => {
                    seen.raw = raw;
                    seen.reading = reading;
                    seen.path.clone_from(&path);
                    seen.last = now;
                }
                None => {
                    if rt.seen.len() >= MAX_SEEN
                        && let Some(oldest) = rt.seen.iter().enumerate().min_by_key(|(_, t)| t.last).map(|(i, _)| i)
                    {
                        rt.seen.swap_remove(oldest);
                    }
                    rt.seen.push(SeenTopic { topic: topic.to_string(), raw, reading, path: path.clone(), last: now });
                }
            }
            if moved {
                s.seq += 1;
                s.events.push_back(Event {
                    seq: s.seq,
                    connection: id,
                    topic: topic.to_string(),
                    topic_id: None,
                    value: reading.map_or(0.0, |r| r.number),
                    binary: reading.is_some_and(|r| r.word),
                    path,
                    reading,
                    at: now,
                });
            }
        }
        while s.events.len() > MAX_EVENTS {
            s.events.pop_front();
        }
    }
}

fn topic_read(r: &TopicRuntime) -> TopicRead {
    TopicRead { present: r.value.is_some(), value: r.value.unwrap_or(0.0), held: r.held, presses: r.presses, releases: r.releases }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn switch() -> MqttTopic {
        MqttTopic { id: 1, name: "Kitchen switch".into(), topic: "kitchen/switch/state".into(), binary: true, ..MqttTopic::new(1) }
    }

    fn dimmer() -> MqttTopic {
        MqttTopic { id: 2, name: "Dimmer".into(), topic: "kitchen/dimmer".into(), min: 0.0, max: 255.0, ..MqttTopic::new(2) }
    }

    fn hub() -> MqttHub {
        let hub = MqttHub::idle();
        let mut c = MqttConnection::new(1, "Home");
        c.topics = vec![switch(), dimmer()];
        hub.set_connections(&[c]);
        hub
    }

    fn read(hub: &MqttHub, ids: &[u32]) -> Vec<TopicRead> {
        let mut out = Vec::new();
        hub.read_topics(1, ids, &mut out);
        out
    }

    #[test]
    fn a_payload_becomes_a_value_through_the_topics_range_and_kind() {
        let hub = hub();
        hub.apply_message(1, "kitchen/dimmer", b"51", false);
        hub.apply_message(1, "kitchen/switch/state", b"ON", false);
        let r = read(&hub, &[1, 2, 99]);
        assert_eq!((r[0].present, r[0].value, r[0].held), (true, 1.0, true));
        assert!((r[1].value - 0.2).abs() < 1e-6);
        assert!(!r[2].present, "an unknown topic id reads as nothing");
        hub.apply_message(1, "kitchen/dimmer", b"garbage", false);
        assert!((read(&hub, &[2])[0].value - 0.2).abs() < 1e-6, "what cannot be read changes nothing");
        assert_eq!(hub.status(1).unwrap().topics[1].raw, "garbage", "but is shown");
    }

    #[test]
    fn a_tap_between_two_reads_leaves_its_counters_behind() {
        let hub = hub();
        hub.apply_message(1, "kitchen/switch/state", b"OFF", false);
        let before = read(&hub, &[1])[0];
        hub.apply_message(1, "kitchen/switch/state", b"ON", false);
        hub.apply_message(1, "kitchen/switch/state", b"OFF", false);
        let after = read(&hub, &[1])[0];
        assert_eq!((after.presses - before.presses, after.releases - before.releases), (1, 1));
        assert!(!after.held);
    }

    #[test]
    fn a_repeated_message_is_not_a_second_press() {
        let hub = hub();
        for _ in 0..3 {
            hub.apply_message(1, "kitchen/switch/state", b"ON", false);
        }
        assert_eq!(read(&hub, &[1])[0].presses, 1);
        assert_eq!(hub.status(1).unwrap().topics[0].changes, 1);
    }

    #[test]
    fn what_the_broker_kept_is_state_and_not_a_press_or_an_event() {
        let hub = hub();
        hub.apply_message(1, "kitchen/switch/state", b"ON", true);
        let r = read(&hub, &[1])[0];
        assert_eq!((r.present, r.held, r.presses), (true, true, 0));
        assert!(hub.events_since(0).is_empty());
        hub.apply_message(1, "kitchen/switch/state", b"OFF", false);
        assert_eq!(read(&hub, &[1])[0].releases, 1, "the first live message is measured against the kept state");
        assert_eq!(hub.events_since(0).len(), 1);
    }

    #[test]
    fn a_json_payload_is_read_through_the_key_path() {
        let hub = MqttHub::idle();
        let mut c = MqttConnection::new(1, "Home");
        c.topics = vec![MqttTopic { id: 1, topic: "z2m/lamp".into(), value: ValueRead { path: "attributes.brightness".into() }, max: 254.0, ..MqttTopic::new(1) }];
        hub.set_connections(&[c]);
        hub.apply_message(1, "z2m/lamp", br#"{"state":"ON","attributes":{"brightness":127}}"#, false);
        assert!((read(&hub, &[1])[0].value - 0.5).abs() < 0.01);
    }

    #[test]
    fn unknown_topics_are_only_listed_while_somebody_watches() {
        let hub = hub();
        hub.apply_message(1, "garage/door", b"open", false);
        assert!(hub.seen(1).is_empty(), "nobody asked");
        hub.watch(None);
        hub.apply_message(1, "garage/door", b"closed", true);
        assert_eq!(hub.seen(1).len(), 1);
        assert!(hub.events_since(0).is_empty(), "a kept message is listed but is no event");
        hub.apply_message(1, "garage/door", b"open", false);
        let events = hub.events_since(0);
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].topic.as_str(), events[0].topic_id, events[0].binary, events[0].value), ("garage/door", None, true, 1.0));
        hub.apply_message(1, "garage/door", b"open", false);
        assert_eq!(hub.events_since(0).len(), 1, "the same word again is not news");
    }

    #[test]
    fn the_learn_filter_limits_what_is_listed() {
        let hub = MqttHub::idle();
        let mut c = MqttConnection::new(1, "Home");
        c.learn_filter = "kitchen/#".into();
        hub.set_connections(&[c]);
        hub.watch(Some(1));
        hub.apply_message(1, "kitchen/light", b"1", false);
        hub.apply_message(1, "garage/light", b"1", false);
        let seen: Vec<String> = hub.seen(1).into_iter().map(|t| t.topic).collect();
        assert_eq!(seen, ["kitchen/light"]);
    }

    #[test]
    fn a_learned_topic_is_added_once_with_a_name_a_kind_and_a_range() {
        let hub = hub();
        let word = Reading { number: 1.0, word: true };
        let (id, added) = hub.add_learned(1, "garage/door/state", "", word).unwrap();
        assert!(added);
        assert_eq!(hub.add_learned(1, "garage/door/state", "", word), Some((id, false)));
        let t = hub.export()[0].topics.iter().find(|t| t.id == id).cloned().unwrap();
        assert_eq!((t.name.as_str(), t.binary, t.min, t.max), ("garage door", true, 0.0, 1.0));
        let level = MqttTopic::learned(9, "x/brightness", "", Reading { number: 180.0, word: false });
        assert_eq!((level.binary, level.max), (false, 255.0));
        assert_eq!(hub.add_learned(7, "a", "", word), None, "no such connection");
    }

    #[test]
    fn removing_a_topic_or_a_connection_forgets_its_values() {
        let hub = hub();
        hub.apply_message(1, "kitchen/dimmer", b"255", false);
        let mut c = hub.export().remove(0);
        c.topics.retain(|t| t.id != 2);
        hub.set_connections(&[c]);
        assert!(!read(&hub, &[2])[0].present);
        hub.set_connections(&[]);
        assert!(hub.status(1).is_none());
    }

    #[test]
    fn a_connection_gets_a_new_worker_only_when_what_reaches_the_broker_changes() {
        let hub = MqttHub::idle();
        let mut c = MqttConnection::new(1, "Home");
        c.host = "broker.local".into();
        hub.set_connections(std::slice::from_ref(&c));
        let first = hub.lock().workers[&1].generation;
        c.topics.push(switch());
        c.name = "House".into();
        hub.set_connections(std::slice::from_ref(&c));
        assert_eq!(hub.lock().workers[&1].generation, first, "topics and names are read live");
        c.port = 1884;
        hub.set_connections(std::slice::from_ref(&c));
        let second = hub.lock().workers[&1].generation;
        assert_ne!(second, first);
        assert!(!hub.alive(1, first) && hub.alive(1, second));
        c.enabled = false;
        hub.set_connections(std::slice::from_ref(&c));
        assert!(!hub.alive(1, second));
        assert_eq!(hub.status(1).unwrap().link, LinkState::Off);
    }

    #[test]
    fn the_filters_wanted_are_the_topics_and_the_learn_filter_while_watched() {
        let hub = hub();
        assert_eq!(hub.wanted(1).filters, ["kitchen/dimmer", "kitchen/switch/state"]);
        hub.watch(None);
        let w = hub.wanted(1);
        assert_eq!(w.learn.as_deref(), Some("#"));
        assert_eq!(w.filters.len(), 3);
    }

    #[test]
    fn publishing_waits_for_a_connection_and_keeps_the_newest() {
        let hub = hub();
        hub.publish(1, "a", "1", false);
        assert!(hub.take_outbox(1).is_empty(), "no connection, no queue");
        let key = hub.lock().connections[0].key();
        hub.lock().workers.insert(1, WorkerSlot { generation: 1, key });
        hub.set_link(1, 1, LinkState::Connected);
        assert!(hub.connected(1) && hub.session(1) == 1);
        for i in 0..MAX_OUTBOX + 5 {
            hub.publish(1, "a", &i.to_string(), true);
        }
        let out = hub.take_outbox(1);
        assert_eq!(out.len(), MAX_OUTBOX);
        assert_eq!(out.last().unwrap().payload, (MAX_OUTBOX + 4).to_string().as_bytes());
        assert!(out[0].retain);
    }

    #[test]
    fn the_snapshot_lists_enabled_connections_with_their_topics_and_kinds() {
        let hub = hub();
        hub.apply_message(1, "kitchen/switch/state", b"ON", false);
        let mut off = MqttConnection::new(2, "Off");
        off.enabled = false;
        let mut all = hub.export();
        all.push(off);
        hub.set_connections(&all);
        let mut snap = Vec::new();
        hub.snapshot_into(&mut snap);
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].connection_id, 1);
        assert_eq!((snap[0].topics[0].0, snap[0].topics[0].1.held, snap[0].topics[0].2), (1, true, true));
        assert!(!snap[0].topics[1].1.present);
    }

    #[test]
    fn the_config_round_trips_and_defaults_fill_in_old_files() {
        let mut c = MqttConnection::new(3, "Home");
        c.topics.push(switch());
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<MqttConnection>(&json).unwrap(), c);
        let minimal: MqttConnection = serde_json::from_str(r#"{"id":1,"name":"x","topics":[{"id":1}]}"#).unwrap();
        assert!(minimal.enabled && minimal.port == 1883 && minimal.client_id == "lightbeat" && minimal.learn_filter == "#");
        assert_eq!((minimal.topics[0].min, minimal.topics[0].max, minimal.topics[0].binary), (0.0, 1.0, false));
    }
}
