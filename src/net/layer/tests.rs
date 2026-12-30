//! The two ends over real sockets on an ephemeral port: the sender logs in
//! and streams a stack's frames, the host's hub receives them.

use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::frame;
use super::hub::Source;
use super::sender::{LayerSender, SenderState, Target, network_layers};
use crate::color::Rgb;
use crate::engine::effects::geometry::{Geometry, Target as GeoTarget, TargetSpec};
use crate::engine::effects::hub::{OutputEntry, StackEntry};
use crate::engine::effects::output::OutputMode;
use crate::engine::effects::{EffectHub, Pixel};
use crate::net::Info;
use crate::net::bridge::UiBridge;
use crate::net::client;
use crate::net::server::{HttpServer, Shared};

const PIN: &str = "123456";

fn host() -> (HttpServer, Arc<Shared>) {
    let shared = Shared::new(UiBridge::new());
    shared.publish(PIN, Info { name: "Host".into(), instance_id: "host".into(), ..Info::default() });
    let server = HttpServer::start(0, shared.clone()).expect("a free port");
    (server, shared)
}

/// Output 10 named "Main", fed by stack 1 with a solid red image.
fn feed(effects: &EffectHub, network: bool, red: f32) {
    let geometry = Arc::new(Geometry {
        targets: vec![GeoTarget { spec: TargetSpec::Strip { object_id: 1, logical_start: 0.0, logical_end: 1.0, y: None }, count: 3 }],
        rows: vec![0],
        ys: vec![0.5],
    });
    let mut hub = effects.lock();
    hub.stacks.insert(1, StackEntry {
        name: "Mix".into(),
        parent: "Main".into(),
        amount: 1.0,
        buf: vec![vec![Pixel { color: Rgb::new(red, 0.0, 0.0), alpha: 1.0 }; 3]],
    });
    hub.outputs.insert(10, OutputEntry {
        name: "Main".into(),
        source: Some(1),
        amount: 1.0,
        white: 0.0,
        network,
        mode: OutputMode::Override,
        priority: 0,
        geometry,
        refreshed: std::time::Instant::now(),
    });
}

fn target(port: u16, pin: &str) -> Target {
    Target {
        instance_id: "host".into(),
        name: "Host".into(),
        addresses: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        port,
        pin: pin.into(),
    }
}

fn sender_for(hub: &EffectHub) -> LayerSender {
    let sender = LayerSender::start(hub.clone());
    sender.set_identity("Guest", "guest-1");
    sender
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

fn first_red(shared: &Shared) -> Option<(Source, u16)> {
    shared.layers.read("Guest", "Main", Instant::now(), |source, pixels| Some((source, pixels.first()?[0])))
}

#[test]
fn a_network_stack_arrives_on_the_host_and_follows_changes() {
    let (server, shared) = host();
    let effects = EffectHub::new();
    feed(&effects, true, 1.0);
    let sender = sender_for(&effects);
    sender.set_target(Some(target(server.port(), PIN)));

    wait_for("the first frame", || first_red(&shared) == Some((Source::Live(3), 65535)));
    assert!(matches!(sender.status().state, SenderState::Sending { layers: 1 }));
    let guests = shared.layers.guests(Instant::now());
    assert_eq!(guests[0].name, "Guest");
    assert_eq!(guests[0].layers[0].name, "Main");

    effects.lock().stacks.get_mut(&1).unwrap().buf[0].fill(Pixel { color: Rgb::new(0.5, 0.0, 0.0), alpha: 1.0 });
    wait_for("the changed frame", || first_red(&shared).is_some_and(|(_, r)| r == 32768));

    // Quiet, it is still heard from: the keep-alives hold it live for longer than the silence limit.
    // The output node keeps running meanwhile, which is what refreshes its entry.
    for _ in 0..14 {
        std::thread::sleep(Duration::from_millis(100));
        effects.lock().outputs.get_mut(&10).unwrap().refreshed = Instant::now();
    }
    assert_eq!(first_red(&shared).map(|(s, _)| s), Some(Source::Live(3)));

    // Stopping the sending ends the session and the guest leaves the list.
    sender.set_target(None);
    wait_for("the guest to leave", || shared.layers.guests(Instant::now()).is_empty());
}

#[test]
fn only_outputs_that_target_the_network_are_offered() {
    let effects = EffectHub::new();
    feed(&effects, false, 1.0);
    assert!(network_layers(&effects).is_empty(), "an output to fixtures is not sent, and a stack never by itself");
    effects.lock().outputs.get_mut(&10).unwrap().network = true;
    let layers = network_layers(&effects);
    assert_eq!(layers.len(), 1);
    assert_eq!((layers[0].0.as_str(), layers[0].1.len()), ("Main", 3));
    let full = layers[0].1[0];
    effects.lock().outputs.get_mut(&10).unwrap().amount = 0.5;
    let half = network_layers(&effects)[0].1[0];
    assert_eq!(half[0], full[0]);
    assert!(half[3] < full[3], "the amount is in the coverage: {half:?}");
}

#[test]
fn a_wrong_pin_is_reported_and_nothing_arrives() {
    let (server, shared) = host();
    let effects = EffectHub::new();
    feed(&effects, true, 1.0);
    let sender = sender_for(&effects);
    sender.set_target(Some(target(server.port(), "000000")));
    wait_for("the refusal", || matches!(sender.status().state, SenderState::Failed { bad_pin: true, .. }));
    assert!(sender.status().target.is_none(), "it does not keep asking with a wrong PIN");
    assert!(shared.layers.guests(Instant::now()).is_empty());
}

#[test]
fn a_wrong_token_is_refused_with_a_reason() {
    let (server, shared) = host();
    let stream = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let (mut ws, _) = tungstenite::client::client(format!("ws://127.0.0.1:{}/layer?token=nope", server.port()).as_str(), stream).unwrap();
    let Ok(tungstenite::Message::Text(text)) = ws.read() else { panic!("a bye was expected") };
    assert_eq!(text.as_str(), r#"{"bye":"token"}"#);
    assert!(shared.layers.guests(Instant::now()).is_empty());
}

#[test]
fn a_frame_that_is_not_one_ends_the_session() {
    let (server, shared) = host();
    let token = client::login(IpAddr::V4(Ipv4Addr::LOCALHOST), server.port(), PIN).unwrap();
    let stream = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let (mut ws, _) = tungstenite::client::client(format!("ws://127.0.0.1:{}/layer?token={token}", server.port()).as_str(), stream).unwrap();
    ws.send(tungstenite::Message::text(r#"{"name":"Rude","instance_id":"r1"}"#)).unwrap();
    // A pixel count far beyond the cap, with no pixels behind it.
    let mut bad = frame::encode_keepalive("Main", 1);
    bad[0] = 1;
    let at = bad.len() - 4;
    bad[at..].copy_from_slice(&u32::MAX.to_le_bytes());
    ws.send(tungstenite::Message::Binary(bad.into())).unwrap();
    let Ok(tungstenite::Message::Text(text)) = ws.read() else { panic!("a bye was expected") };
    assert_eq!(text.as_str(), r#"{"bye":"frame"}"#);
    wait_for("the guest to be dropped", || shared.layers.guests(Instant::now()).is_empty());
}

#[test]
fn a_hello_is_needed_first() {
    let (server, _shared) = host();
    let token = client::login(IpAddr::V4(Ipv4Addr::LOCALHOST), server.port(), PIN).unwrap();
    let stream = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let (mut ws, _) = tungstenite::client::client(format!("ws://127.0.0.1:{}/layer?token={token}", server.port()).as_str(), stream).unwrap();
    ws.send(tungstenite::Message::Binary(frame::encode_keepalive("Main", 1).into())).unwrap();
    let Ok(tungstenite::Message::Text(text)) = ws.read() else { panic!("a bye was expected") };
    assert_eq!(text.as_str(), r#"{"bye":"hello"}"#);
}
