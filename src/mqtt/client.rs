//! The worker thread of one connection: connect, subscribe, read, publish,
//! keep the line alive, and start over after a pause when it breaks.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use super::packet::{CodecError, Connect, Packet, Publish, decode};
use super::{ConnectKey, LinkState, MqttHub};

/// Seconds of silence after which the broker drops us, and the pings that
/// keep it from doing so.
const KEEP_ALIVE_SECS: u16 = 30;
/// How long to wait for the TCP connection and for the CONNACK.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a read waits, which is also how late a queued message goes out.
const POLL: Duration = Duration::from_millis(25);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// The pause before trying again: 2 s, doubling up to 30 s. This is a
/// network and not a USB bus, so a timer is the right way to find it again.
const BACKOFF_FIRST: Duration = Duration::from_secs(2);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// Collects bytes as they arrive and hands out whole packets.
#[derive(Default)]
pub struct Reader {
    buf: Vec<u8>,
    /// Bytes of an oversized packet still to throw away.
    skip: usize,
}

impl Reader {
    pub fn push(&mut self, mut bytes: &[u8]) {
        let dropped = self.skip.min(bytes.len());
        self.skip -= dropped;
        bytes = &bytes[dropped..];
        self.buf.extend_from_slice(bytes);
    }

    /// The next whole packet, if one has arrived.
    pub fn take(&mut self) -> Result<Option<Packet>, CodecError> {
        loop {
            match decode(&self.buf) {
                Ok(Some((packet, used))) => {
                    self.buf.drain(..used);
                    return Ok(Some(packet));
                }
                Ok(None) => return Ok(None),
                Err(CodecError::TooLarge(total)) => {
                    let have = total.min(self.buf.len());
                    self.buf.drain(..have);
                    self.skip = total - have;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

fn connack_text(code: u8) -> String {
    match code {
        1 => "The broker does not speak MQTT 3.1.1.".to_string(),
        2 => "The broker refused the client id.".to_string(),
        3 => "The broker is not available.".to_string(),
        4 => "The broker refused the user name or password.".to_string(),
        5 => "The broker did not authorize this client.".to_string(),
        n => format!("The broker refused the connection (code {n})."),
    }
}

fn send(stream: &mut TcpStream, packet: &Packet) -> Result<(), String> {
    stream.write_all(&packet.encode()).map_err(|e| format!("Could not send: {e}"))
}

fn open(key: &ConnectKey) -> Result<TcpStream, String> {
    let addr = (key.host.as_str(), key.port)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot find {}: {e}", key.host))?
        .next()
        .ok_or_else(|| format!("Cannot find {}", key.host))?;
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| format!("Cannot connect to {}:{}: {e}", key.host, key.port))?;
    // A switch press is a few bytes: do not let them wait to be joined by more.
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(POLL)).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).map_err(|e| e.to_string())?;
    Ok(stream)
}

/// The client id sent to the broker. A broker drops the older of two sessions
/// with one id, and a setup loaded from a colleague carries their id, so two
/// LightBeats on one broker would throw each other out in turns. The host name
/// and process id make it this run's own.
fn wire_client_id(configured: &str) -> String {
    let own = crate::net::ids::sha256_hex(&format!("{}/{}", crate::net::ids::host_name(), std::process::id()));
    format!("{configured}-{}", &own[..6])
}

/// One connection from CONNECT to the first failure. `Ok` when the worker was
/// told to stop; `Err` with what went wrong otherwise. `reached` says whether
/// the broker accepted us, which resets the pause.
fn session(hub: &MqttHub, id: u32, generation: u64, key: &ConnectKey, reached: &mut bool) -> Result<(), String> {
    let mut stream = open(key)?;
    send(
        &mut stream,
        &Packet::Connect(Connect {
            client_id: wire_client_id(&key.client_id),
            keep_alive: KEEP_ALIVE_SECS,
            username: (!key.username.is_empty()).then(|| key.username.clone()),
            password: (!key.password.is_empty()).then(|| key.password.clone()),
        }),
    )?;

    let started = Instant::now();
    let mut reader = Reader::default();
    let mut chunk = [0u8; 4096];
    let mut acked = false;
    let mut last_sent = Instant::now();
    let mut last_heard = Instant::now();
    let mut next_packet_id: u16 = 1;
    // Filters sent and which of them the broker has not answered yet.
    let mut subscribed: Vec<String> = Vec::new();
    let mut pending: Vec<(u16, Vec<String>)> = Vec::new();
    let mut learn_filter: Option<String> = None;

    loop {
        if !hub.alive(id, generation) {
            // Best effort: the broker notices a closed socket anyway.
            let _ = stream.write_all(&Packet::Disconnect.encode());
            return Ok(());
        }

        if acked {
            let wanted = hub.wanted(id);
            learn_filter.clone_from(&wanted.learn);
            let drop: Vec<String> = subscribed.iter().filter(|f| !wanted.filters.contains(f)).cloned().collect();
            let add: Vec<String> = wanted.filters.iter().filter(|f| !subscribed.contains(f)).cloned().collect();
            if !drop.is_empty() {
                send(&mut stream, &Packet::Unsubscribe { id: next_packet_id, filters: drop.clone() })?;
                next_packet_id = next_packet_id.wrapping_add(1).max(1);
                subscribed.retain(|f| !drop.contains(f));
                if wanted.learn.is_none() {
                    hub.set_filter_ready(id, false);
                }
                last_sent = Instant::now();
            }
            if !add.is_empty() {
                let filters = add.iter().map(|f| (f.clone(), 0)).collect();
                send(&mut stream, &Packet::Subscribe { id: next_packet_id, filters })?;
                pending.push((next_packet_id, add.clone()));
                next_packet_id = next_packet_id.wrapping_add(1).max(1);
                subscribed.extend(add);
                last_sent = Instant::now();
            }
            // A learn filter that is also a topic filter is subscribed already.
            if let Some(l) = &wanted.learn
                && subscribed.contains(l)
                && !pending.iter().any(|(_, f)| f.contains(l))
                && hub.filter_ready(id).is_none()
            {
                hub.set_filter_ready(id, true);
            }
            let outgoing = hub.take_outbox(id);
            if !outgoing.is_empty() {
                let mut bytes = Vec::new();
                for m in outgoing {
                    bytes.extend(Packet::Publish(Publish { topic: m.topic, payload: m.payload, retain: m.retain, qos: 0, packet_id: None }).encode());
                }
                stream.write_all(&bytes).map_err(|e| format!("Could not send: {e}"))?;
                last_sent = Instant::now();
            }
            if last_sent.elapsed() >= Duration::from_secs(u64::from(KEEP_ALIVE_SECS) / 2) {
                send(&mut stream, &Packet::PingReq)?;
                last_sent = Instant::now();
            }
            if last_heard.elapsed() > Duration::from_secs(u64::from(KEEP_ALIVE_SECS) * 3 / 2) {
                return Err("The broker stopped answering.".to_string());
            }
        } else if started.elapsed() > CONNECT_TIMEOUT {
            return Err("The broker did not answer the connection request.".to_string());
        }

        match stream.read(&mut chunk) {
            Ok(0) => return Err("The broker closed the connection.".to_string()),
            Ok(n) => {
                last_heard = Instant::now();
                reader.push(&chunk[..n]);
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(format!("Lost the connection: {e}")),
        }

        while let Some(packet) = reader.take().map_err(|e| e.to_string())? {
            match packet {
                Packet::ConnAck { code: 0 } => {
                    acked = true;
                    *reached = true;
                    hub.set_link(id, generation, LinkState::Connected);
                }
                Packet::ConnAck { code } => return Err(connack_text(code)),
                Packet::Publish(p) => hub.apply_message(id, &p.topic, &p.payload, p.retain),
                Packet::SubAck { id: packet_id, codes } => {
                    if let Some(at) = pending.iter().position(|(p, _)| *p == packet_id) {
                        let (_, filters) = pending.remove(at);
                        for (filter, code) in filters.iter().zip(&codes) {
                            if *code >= 0x80 {
                                hub.set_notice(id, format!("The broker refused the subscription to {filter}."));
                                subscribed.retain(|f| f != filter);
                            } else if learn_filter.as_ref() == Some(filter) {
                                hub.set_filter_ready(id, true);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Run the worker of connection `id` until its `generation` is replaced or
/// the connection is switched off.
pub fn run(hub: MqttHub, id: u32, generation: u64) {
    let mut pause = BACKOFF_FIRST;
    while hub.alive(id, generation) {
        let Some(key) = hub.connect_key(id) else { return };
        if hub.current_link(id) == LinkState::Off {
            hub.set_link(id, generation, LinkState::Connecting);
        }
        let mut reached = false;
        let outcome = session(&hub, id, generation, &key, &mut reached);
        if reached {
            pause = BACKOFF_FIRST;
        }
        match outcome {
            Ok(()) => {}
            Err(text) => hub.set_link(id, generation, LinkState::Error(text)),
        }
        let until = Instant::now() + pause;
        while Instant::now() < until && hub.alive(id, generation) {
            std::thread::sleep(Duration::from_millis(100));
        }
        pause = (pause * 2).min(BACKOFF_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::super::packet::MAX_PACKET;
    use super::super::payload::Reading;
    use super::super::{MqttConnection, MqttTopic};
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn publish(topic: &str, payload: &str, retain: bool) -> Packet {
        Packet::Publish(Publish { topic: topic.into(), payload: payload.as_bytes().to_vec(), retain, qos: 0, packet_id: None })
    }

    #[test]
    fn the_reader_waits_for_the_rest_of_a_split_packet() {
        let bytes = publish("a/b", "hello", false).encode();
        let mut r = Reader::default();
        r.push(&bytes[..4]);
        assert_eq!(r.take().unwrap(), None);
        r.push(&bytes[4..]);
        r.push(&Packet::PingResp.encode());
        assert!(matches!(r.take().unwrap(), Some(Packet::Publish(_))));
        assert_eq!(r.take().unwrap(), Some(Packet::PingResp));
        assert_eq!(r.take().unwrap(), None);
    }

    #[test]
    fn the_reader_skips_a_packet_too_large_to_hold_across_reads() {
        let big = publish("img", &"x".repeat(MAX_PACKET + 10), false).encode();
        let mut r = Reader::default();
        let mut stream = big.clone();
        stream.extend(Packet::PingResp.encode());
        let mut handed_out = Vec::new();
        for piece in stream.chunks(60_000) {
            r.push(piece);
            while let Some(p) = r.take().unwrap() {
                handed_out.push(p);
            }
        }
        assert_eq!(handed_out, [Packet::PingResp], "the big packet is skipped, the ping behind it is not lost");
    }

    #[test]
    fn the_reader_reports_a_broken_packet() {
        let mut r = Reader::default();
        r.push(&[0x30, 3, 0, 9, b'a']);
        assert!(r.take().is_err());
    }

    /// What the fake broker was told.
    enum Heard {
        Connect(Connect),
        Subscribe(Vec<String>),
        Publish(String, String, bool),
    }

    /// A broker for one client: accepts the connection, answers every
    /// subscription, and delivers what the test pushes on `deliver`.
    fn fake_broker(login_ok: bool) -> (u16, mpsc::Receiver<Heard>, mpsc::Sender<Packet>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (heard_tx, heard_rx) = mpsc::channel();
        let (deliver_tx, deliver_rx) = mpsc::channel::<Packet>();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_millis(10))).unwrap();
            let mut reader = Reader::default();
            let mut chunk = [0u8; 1024];
            loop {
                while let Ok(p) = deliver_rx.try_recv() {
                    // Written byte by byte in two parts, to split a packet on the wire.
                    let bytes = p.encode();
                    let cut = bytes.len() / 2;
                    stream.write_all(&bytes[..cut]).unwrap();
                    stream.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(5));
                    stream.write_all(&bytes[cut..]).unwrap();
                }
                match stream.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(n) => reader.push(&chunk[..n]),
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    Err(_) => return,
                }
                while let Some(p) = reader.take().unwrap() {
                    match p {
                        Packet::Connect(c) => {
                            let _ = heard_tx.send(Heard::Connect(c));
                            stream.write_all(&Packet::ConnAck { code: if login_ok { 0 } else { 4 } }.encode()).unwrap();
                        }
                        Packet::Subscribe { id, filters } => {
                            let codes = filters.iter().map(|_| 0).collect();
                            stream.write_all(&Packet::SubAck { id, codes }.encode()).unwrap();
                            let _ = heard_tx.send(Heard::Subscribe(filters.into_iter().map(|f| f.0).collect()));
                        }
                        Packet::Publish(p) => {
                            let _ = heard_tx.send(Heard::Publish(p.topic, String::from_utf8_lossy(&p.payload).into_owned(), p.retain));
                        }
                        Packet::PingReq => stream.write_all(&Packet::PingResp.encode()).unwrap(),
                        Packet::Disconnect => return,
                        _ => {}
                    }
                }
            }
        });
        (port, heard_rx, deliver_tx)
    }

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }

    fn connection(port: u16) -> MqttConnection {
        let mut c = MqttConnection::new(1, "Home");
        c.host = "127.0.0.1".into();
        c.port = port;
        c.username = "user".into();
        c.password = "secret".into();
        c.client_id = "lb-test".into();
        c.topics = vec![MqttTopic { id: 1, name: "Switch".into(), topic: "kitchen/switch".into(), binary: true, ..MqttTopic::new(1) }];
        c
    }

    #[test]
    fn a_worker_connects_subscribes_receives_and_publishes_against_a_broker() {
        let (port, heard, deliver) = fake_broker(true);
        let hub = MqttHub::start();
        hub.set_connections(&[connection(port)]);

        let Heard::Connect(c) = heard.recv_timeout(Duration::from_secs(5)).expect("a connect") else { panic!("first is the connect") };
        assert!(c.client_id.starts_with("lb-test-"));
        assert_eq!((c.username.as_deref(), c.password.as_deref()), (Some("user"), Some("secret")));
        wait_for("the connection", || hub.connected(1));
        let Heard::Subscribe(filters) = heard.recv_timeout(Duration::from_secs(5)).expect("a subscribe") else { panic!("then the subscribe") };
        assert_eq!(filters, ["kitchen/switch"]);

        // What the broker kept comes first and is state; a live message is an event.
        deliver.send(publish("kitchen/switch", "ON", true)).unwrap();
        wait_for("the kept message", || hub.status(1).unwrap().topics[0].value == Some(1.0));
        assert_eq!(hub.events_since(0).len(), 0);
        deliver.send(publish("kitchen/switch", "OFF", false)).unwrap();
        wait_for("the live message", || hub.status(1).unwrap().topics[0].value == Some(0.0));
        let mut out = Vec::new();
        hub.read_topics(1, &[1], &mut out);
        assert_eq!((out[0].presses, out[0].releases), (0, 1));

        hub.publish(1, "kitchen/lamp", "ON", true);
        let (topic, payload, retain) = loop {
            if let Heard::Publish(topic, payload, retain) = heard.recv_timeout(Duration::from_secs(5)).expect("the publish") {
                break (topic, payload, retain);
            }
        };
        assert_eq!((topic.as_str(), payload.as_str(), retain), ("kitchen/lamp", "ON", true));
        hub.set_connections(&[]);
    }

    #[test]
    fn the_learn_filter_is_subscribed_only_while_watched_and_marked_ready_when_answered() {
        let (port, heard, deliver) = fake_broker(true);
        let hub = MqttHub::start();
        hub.set_connections(&[connection(port)]);
        wait_for("the connection", || hub.connected(1));
        assert!(hub.filter_ready(1).is_none());
        hub.watch(None);
        wait_for("the filter answered", || hub.filter_ready(1).is_some());
        let mut subscribed = Vec::new();
        while let Ok(h) = heard.recv_timeout(Duration::from_millis(200)) {
            if let Heard::Subscribe(f) = h {
                subscribed.extend(f);
            }
        }
        assert!(subscribed.contains(&"#".to_string()));
        deliver.send(publish("garage/door", "open", false)).unwrap();
        wait_for("the topic to be seen", || !hub.seen(1).is_empty());
        let seen = hub.seen(1);
        assert_eq!(seen[0].reading, Some(Reading { number: 1.0, word: true }));
        // Nobody asks any more: the filter goes after the linger.
        wait_for("the filter to be dropped", || hub.filter_ready(1).is_none());
        hub.set_connections(&[]);
    }

    #[test]
    fn a_refused_login_is_an_error_with_the_brokers_reason() {
        let (port, _heard, _deliver) = fake_broker(false);
        let hub = MqttHub::start();
        hub.set_connections(&[connection(port)]);
        wait_for("the error", || matches!(hub.status(1).unwrap().link, LinkState::Error(_)));
        let LinkState::Error(text) = hub.status(1).unwrap().link else { unreachable!() };
        assert!(text.contains("user name or password"), "{text}");
        assert!(!hub.connected(1));
        hub.set_connections(&[]);
    }

    #[test]
    fn an_address_nobody_listens_at_is_an_error_not_a_hang() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let hub = MqttHub::start();
        hub.set_connections(&[connection(port)]);
        wait_for("the error", || matches!(hub.status(1).unwrap().link, LinkState::Error(_)));
        hub.set_connections(&[]);
    }
}
