//! The guest's end: a thread that connects to one host and streams the final
//! picture of every Output whose target is "Network".
//!
//! It logs in with the host's PIN (`/api/login`, the same door the web Desk
//! uses), opens `/layer?token=...` as a WebSocket client, says hello and then
//! sends, about 60 times a second, a frame for each layer that changed and a
//! keep-alive at least four times a second for each that did not. A broken
//! connection is retried with a growing pause.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tungstenite::{Message, WebSocket};

use super::frame::{self, MAX_PIXELS, Sample};
use super::hub::MAX_LAYERS;
use super::session::Hello;
use crate::engine::effects::{EffectHub, Pixel};
use crate::net::client::{self, FetchError};

/// How often the loop looks for a new image; the stacks render at 60 Hz.
const TICK: Duration = Duration::from_millis(16);
/// An unchanged layer is announced at least this often, so that the host
/// does not take it for silence (it waits one second).
pub const KEEPALIVE_EVERY: Duration = Duration::from_millis(250);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// How often the host's side of the socket is looked at, for a "bye".
const LISTEN_EVERY: Duration = Duration::from_millis(250);
const BACKOFF_FIRST: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(15);

/// The one host to send to.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub instance_id: String,
    pub name: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub pin: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SenderState {
    Idle,
    Connecting,
    /// Connected; `layers` stacks are being sent (may be none yet).
    Sending { layers: usize },
    /// The last attempt failed; it is tried again unless the PIN was wrong.
    Failed { message: String, bad_pin: bool },
}

struct Control {
    target: Option<Target>,
    identity: Hello,
    /// Moves whenever the target changes, so the thread drops what it has.
    generation: u64,
    state: SenderState,
}

/// What the Network window reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub state: SenderState,
    pub target: Option<(String, String)>,
}

pub struct LayerSender {
    control: Arc<Mutex<Control>>,
    stop: Arc<AtomicBool>,
}

impl LayerSender {
    pub fn start(effects: EffectHub) -> Self {
        let control = Arc::new(Mutex::new(Control {
            target: None,
            identity: Hello { name: String::new(), instance_id: String::new() },
            generation: 0,
            state: SenderState::Idle,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (c, s) = (control.clone(), stop.clone());
        // If it cannot start the sender stays idle, which the window shows.
        let _ = std::thread::Builder::new().name("net-layer-send".into()).spawn(move || run(&effects, &c, &s));
        Self { control, stop }
    }

    pub fn set_identity(&self, name: &str, instance_id: &str) {
        let mut c = self.control.lock();
        if c.identity.name != name || c.identity.instance_id != instance_id {
            c.identity = Hello { name: name.to_string(), instance_id: instance_id.to_string() };
            // The host knows us by what we said first.
            if c.target.is_some() {
                c.generation += 1;
            }
        }
    }

    pub fn set_target(&self, target: Option<Target>) {
        let mut c = self.control.lock();
        if c.target == target {
            // A failure with nobody to send to (a wrong PIN) has been read.
            if target.is_none() {
                c.state = SenderState::Idle;
            }
            return;
        }
        c.state = if target.is_some() { SenderState::Connecting } else { SenderState::Idle };
        c.target = target;
        c.generation += 1;
    }

    pub fn status(&self) -> Status {
        let c = self.control.lock();
        Status { state: c.state.clone(), target: c.target.as_ref().map(|t| (t.instance_id.clone(), t.name.clone())) }
    }

    /// Whether layers are on their way to a host right now.
    pub fn is_sending(&self) -> bool {
        matches!(self.control.lock().state, SenderState::Sending { layers } if layers > 0)
    }
}

impl Drop for LayerSender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The picture of every output that sends to the network, under the output's
/// name, in the order the outputs were made.
pub fn network_layers(hub: &EffectHub) -> Vec<(String, Vec<Sample>)> {
    let hub = hub.lock();
    let mut outputs: Vec<_> = hub.outputs.iter().filter(|(_, o)| o.network && !o.name.is_empty()).collect();
    outputs.sort_by_key(|(id, _)| **id);
    outputs
        .into_iter()
        .filter_map(|(_, o)| {
            let (buf, scale) = hub.delivery(o)?;
            // The amounts travel as coverage, so the host's blend sees them.
            let pixels: Vec<Sample> = buf
                .iter()
                .flatten()
                .map(|p| frame::quantize(&Pixel { color: p.color, alpha: p.alpha * scale }))
                .collect();
            Some((frame::clip_name(&o.name).to_string(), pixels))
        })
        .filter(|(_, pixels)| !pixels.is_empty() && pixels.len() <= MAX_PIXELS)
        .take(MAX_LAYERS)
        .collect()
}

/// Decides, tick by tick, what goes on the wire: the pixels of a layer that
/// changed, a keep-alive for one that did not and has been quiet for
/// `KEEPALIVE_EVERY`, nothing for one that was just sent.
#[derive(Default)]
pub struct Streamer {
    last: HashMap<String, (Vec<Sample>, Instant)>,
}

impl Streamer {
    pub fn next(&mut self, layers: Vec<(String, Vec<Sample>)>, now: Instant) -> Vec<Vec<u8>> {
        self.last.retain(|name, _| layers.iter().any(|(n, _)| n == name));
        let mut out = Vec::new();
        for (name, pixels) in layers {
            match self.last.get_mut(&name) {
                Some((old, sent)) if *old == pixels => {
                    if now.saturating_duration_since(*sent) >= KEEPALIVE_EVERY {
                        out.push(frame::encode_keepalive(&name, pixels.len()));
                        *sent = now;
                    }
                }
                _ => {
                    out.push(frame::encode_pixels(&name, &pixels));
                    self.last.insert(name, (pixels, now));
                }
            }
        }
        out
    }
}

struct Failure {
    message: String,
    bad_pin: bool,
}

impl Failure {
    fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), bad_pin: false }
    }
}

fn run(effects: &EffectHub, control: &Mutex<Control>, stop: &AtomicBool) {
    let mut backoff = BACKOFF_FIRST;
    while !stop.load(Ordering::Relaxed) {
        let (target, identity, generation) = {
            let c = control.lock();
            (c.target.clone(), c.identity.clone(), c.generation)
        };
        let Some(target) = target.filter(|_| !identity.name.is_empty() && !identity.instance_id.is_empty()) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let moved = |c: &Control| c.generation != generation;
        let reached = std::cell::Cell::new(false);
        let result = stream(&target, &identity, effects, control, generation, stop, &reached);
        if reached.get() {
            backoff = BACKOFF_FIRST;
        }
        let mut c = control.lock();
        if moved(&c) {
            continue;
        }
        match result {
            Ok(()) => {}
            Err(f) => {
                if f.bad_pin {
                    // Asking again with the same PIN would only count towards the lockout.
                    c.target = None;
                    c.generation += 1;
                }
                c.state = SenderState::Failed { message: f.message, bad_pin: f.bad_pin };
                if f.bad_pin {
                    continue;
                }
            }
        }
        drop(c);
        // Wait out the pause, but leave it at once when the target changes.
        let until = Instant::now() + backoff;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) && !moved(&control.lock()) {
            std::thread::sleep(Duration::from_millis(50));
        }
        backoff = (backoff * 2).min(BACKOFF_MAX);
        let mut c = control.lock();
        if !moved(&c) && c.target.is_some() {
            c.state = SenderState::Connecting;
        }
    }
}

fn connect(target: &Target, identity: &Hello) -> Result<WebSocket<TcpStream>, Failure> {
    let mut last = Failure::new("The host has no address.");
    for ip in &target.addresses {
        let token = match client::login(*ip, target.port, &target.pin) {
            Ok(t) => t,
            Err(FetchError::Unreachable(m)) => {
                last = Failure::new(m);
                continue;
            }
            Err(FetchError::Refused(m)) => return Err(Failure::new(m)),
            Err(FetchError::BadPin(m)) => return Err(Failure { message: m, bad_pin: true }),
        };
        let addr = SocketAddr::new(*ip, target.port);
        let stream = match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(s) => s,
            Err(e) => {
                last = Failure::new(format!("Could not reach {addr} ({e})."));
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
        let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
        let url = format!("ws://{addr}/layer?token={token}");
        let mut ws = match tungstenite::client::client(url.as_str(), stream) {
            Ok((ws, _)) => ws,
            Err(e) => {
                last = Failure::new(format!("The host did not accept the connection ({e})."));
                continue;
            }
        };
        let hello = serde_json::to_string(identity).unwrap_or_default();
        ws.send(Message::text(hello)).map_err(|e| Failure::new(format!("Sending failed ({e}).")))?;
        // From here the socket is only looked at, never waited on.
        let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(2)));
        return Ok(ws);
    }
    Err(last)
}

fn stream(
    target: &Target,
    identity: &Hello,
    effects: &EffectHub,
    control: &Mutex<Control>,
    generation: u64,
    stop: &AtomicBool,
    reached: &std::cell::Cell<bool>,
) -> Result<(), Failure> {
    let mut ws = connect(target, identity)?;
    reached.set(true);
    let mut streamer = Streamer::default();
    let mut listened = Instant::now();
    let mut shown: Option<usize> = None;
    let outcome = loop {
        if stop.load(Ordering::Relaxed) || control.lock().generation != generation {
            break Ok(());
        }
        let layers = network_layers(effects);
        if shown != Some(layers.len()) {
            shown = Some(layers.len());
            let mut c = control.lock();
            if c.generation == generation {
                c.state = SenderState::Sending { layers: layers.len() };
            }
        }
        let now = Instant::now();
        let mut failed = None;
        for message in streamer.next(layers, now) {
            if let Err(e) = ws.send(Message::Binary(message.into())) {
                failed = Some(Failure::new(format!("The connection broke ({e}).")));
                break;
            }
        }
        if let Some(f) = failed {
            break Err(f);
        }
        if now.saturating_duration_since(listened) >= LISTEN_EVERY {
            listened = now;
            if let Err(f) = listen(&mut ws) {
                break Err(f);
            }
        }
        std::thread::sleep(TICK);
    };
    let _ = ws.close(None);
    let _ = ws.flush();
    outcome
}

/// Look for what the host says: a "bye" with a reason, or the end.
fn listen(ws: &mut WebSocket<TcpStream>) -> Result<(), Failure> {
    match ws.read() {
        Ok(Message::Text(text)) => {
            let why = serde_json::from_str::<serde_json::Value>(text.as_str())
                .ok()
                .and_then(|v| v.get("bye").and_then(|b| b.as_str().map(str::to_string)))
                .unwrap_or_default();
            Err(Failure::new(bye_message(&why)))
        }
        Ok(Message::Close(_)) => Err(Failure::new("The host closed the connection.")),
        Ok(_) => Ok(()),
        Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(()),
        Err(e) => Err(Failure::new(format!("The connection broke ({e})."))),
    }
}

fn bye_message(why: &str) -> String {
    match why {
        "busy" => "The host already has the most guests it takes.".to_string(),
        "locked" => "The host refuses this computer for a while after wrong PINs.".to_string(),
        "token" => "The host's PIN changed.".to_string(),
        "frame" => "The host could not read what was sent.".to_string(),
        "hello" => "The host did not accept the introduction.".to_string(),
        _ => "The host ended the connection.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str, v: u16) -> (String, Vec<Sample>) {
        (name.to_string(), vec![[v, 0, 0, 65535]; 3])
    }

    #[test]
    fn a_changed_layer_sends_pixels_and_an_unchanged_one_a_keep_alive_at_most_four_times_a_second() {
        let mut s = Streamer::default();
        let t0 = Instant::now();
        let first = s.next(vec![layer("Main", 1)], t0);
        assert_eq!(first.len(), 1);
        assert!(matches!(frame::decode(&first[0]), Ok(frame::Frame::Pixels { .. })));
        assert!(s.next(vec![layer("Main", 1)], t0 + Duration::from_millis(100)).is_empty(), "nothing new, nothing due");
        let alive = s.next(vec![layer("Main", 1)], t0 + Duration::from_millis(260));
        assert!(matches!(frame::decode(&alive[0]), Ok(frame::Frame::KeepAlive { count: 3, .. })));
        assert!(s.next(vec![layer("Main", 1)], t0 + Duration::from_millis(300)).is_empty());
        let changed = s.next(vec![layer("Main", 2)], t0 + Duration::from_millis(310));
        assert!(matches!(frame::decode(&changed[0]), Ok(frame::Frame::Pixels { .. })));
    }

    #[test]
    fn a_layer_that_goes_away_is_forgotten_and_sent_whole_when_it_returns() {
        let mut s = Streamer::default();
        let t0 = Instant::now();
        s.next(vec![layer("A", 1), layer("B", 1)], t0);
        s.next(vec![layer("A", 1)], t0 + Duration::from_millis(10));
        let back = s.next(vec![layer("A", 1), layer("B", 1)], t0 + Duration::from_millis(20));
        assert_eq!(back.len(), 1);
        assert!(matches!(frame::decode(&back[0]), Ok(frame::Frame::Pixels { name, .. }) if name == "B"));
    }
}
