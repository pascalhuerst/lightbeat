//! What is announced on the network: Dante flows over mDNS and AES67 streams
//! over SAP. One background thread, started the first time somebody asks, which
//! then runs until the program ends.
//!
//! Dante flows are found the way a Dante receiver finds them: by asking for
//! the TXT record of a flow's exact name. Which names to ask for comes from
//! browsing both services and from the channels, whose records name the flow
//! they are sent in; a device that does not list its flows when browsed is
//! found through its channels.

use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::dante::{self, Bundle, Channel};
use super::mdns::{self, Data, Name, Record};
use super::{StreamParams, Wire, sap, sdp, socket};

/// Announcements repeat about every 30 s; a few may get lost.
const SESSION_LIFETIME: Duration = Duration::from_secs(300);
const REJOIN_EVERY: Duration = Duration::from_secs(60);
/// How long the thread waits for a packet before it looks at the other socket.
const TURN: Duration = Duration::from_millis(100);
const ASK_EVERY: Duration = Duration::from_secs(1);
/// Browsing is repeated quickly at first, since a query can get lost, then
/// only to notice what is new.
const QUICK_BROWSES: u32 = 3;
const BROWSE_EVERY: Duration = Duration::from_secs(15);
/// A name without its record is asked for this often, and given up after
/// `NAME_LIFETIME` (a channel may name a flow that was taken down).
const ASK_NAME_EVERY: Duration = Duration::from_secs(2);
const NAME_LIFETIME: Duration = Duration::from_secs(30);
/// A record is asked for again when this old and dropped when it stays
/// unanswered, so a device that was unplugged goes from the list. Records say
/// they are good for over an hour, which is no help for that.
const REFRESH_AFTER: Duration = Duration::from_secs(60);
const REFRESH_EVERY: Duration = Duration::from_secs(10);
const RECORD_LIFETIME: Duration = Duration::from_secs(200);
const DANTE_PREFIX: &str = "Dante: ";
const AES67_PREFIX: &str = "AES67: ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub name: String,
    pub params: StreamParams,
    /// Channel names, where they are announced.
    pub channel_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Bundle,
    Channel,
}

impl Kind {
    fn service(self) -> [&'static str; 3] {
        match self {
            Self::Bundle => dante::BUNDLE_SERVICE,
            Self::Channel => dante::CHANNEL_SERVICE,
        }
    }

    fn name(self, instance: &str) -> Name {
        std::iter::once(instance).chain(self.service()).map(String::from).collect()
    }

    /// The kind and instance of a name such as `3@Desk._netaudio-bund._udp.local`.
    fn of(name: &[String]) -> Option<(Self, &str)> {
        let (instance, service) = name.split_first()?;
        [Self::Bundle, Self::Channel]
            .into_iter()
            .find(|kind| service.len() == 3 && service.iter().zip(kind.service()).all(|(a, b)| a.eq_ignore_ascii_case(b)))
            .map(|kind| (kind, instance.as_str()))
    }
}

enum Said {
    /// Only the name is known so far.
    Nothing,
    Bundle(Bundle),
    Channel(Channel),
    /// A flow that could not be understood: why, and what it said.
    Unreadable(String),
}

struct Instance {
    said: Said,
    heard: Instant,
    asked: Option<Instant>,
}

#[derive(Default)]
struct Cache {
    dante: BTreeMap<(Kind, String), Instance>,
    browses: u32,
    browsed: Option<Instant>,
    /// AES67 sessions by origin, with when they were last heard.
    sessions: BTreeMap<String, (sdp::Session, Instant)>,
    /// Why part of the discovery does not work here.
    errors: Vec<String>,
}

impl Cache {
    fn hear_sap(&mut self, datagram: &[u8], now: Instant) {
        let Some(announcement) = sap::parse(datagram) else { return };
        let Some(origin) = sdp::origin(announcement.sdp) else { return };
        if announcement.deletion {
            self.sessions.remove(&origin);
        } else if let Ok(session) = sdp::parse(announcement.sdp) {
            self.sessions.insert(origin, (session, now));
        }
    }

    fn hear_mdns(&mut self, records: &[Record], now: Instant) {
        for record in records {
            match &record.data {
                Data::Txt(entries) => {
                    let Some((kind, instance)) = Kind::of(&record.name) else { continue };
                    let key = (kind, instance.to_string());
                    if record.ttl == 0 {
                        self.dante.remove(&key);
                        continue;
                    }
                    let txt: HashMap<String, String> = entries.iter().cloned().collect();
                    let said = match kind {
                        Kind::Bundle => dante::bundle(instance, &txt).map_or_else(
                            |why| {
                                let said: Vec<String> = entries.iter().map(|(k, v)| format!("{k}={v}")).collect();
                                Said::Unreadable(format!("{why} ({})", said.join(" ")))
                            },
                            Said::Bundle,
                        ),
                        Kind::Channel => dante::channel(instance, &txt).map_or(Said::Nothing, Said::Channel),
                    };
                    if let Said::Channel(channel) = &said {
                        for (flow, _) in &channel.flows {
                            self.name_heard(Kind::Bundle, &format!("{flow}@{}", channel.device), now);
                        }
                    }
                    self.dante.insert(key, Instance { said, heard: now, asked: None });
                }
                Data::Ptr(target) => {
                    if let Some((kind, instance)) = Kind::of(target) {
                        let key = (kind, instance.to_string());
                        if record.ttl == 0 {
                            self.dante.remove(&key);
                        } else {
                            self.name_heard(kind, instance, now);
                        }
                    }
                }
                Data::Other => {}
            }
        }
    }

    fn name_heard(&mut self, kind: Kind, instance: &str, now: Instant) {
        self.dante
            .entry((kind, instance.to_string()))
            .or_insert(Instance { said: Said::Nothing, heard: now, asked: None });
    }

    /// What to ask the network now; called about once a second. Also forgets
    /// what has not answered for too long.
    fn questions(&mut self, now: Instant) -> Vec<(Name, u16)> {
        let mut questions = Vec::new();
        let browse_every = if self.browses < QUICK_BROWSES { ASK_EVERY } else { BROWSE_EVERY };
        if self.browsed.is_none_or(|at| now.duration_since(at) >= browse_every) {
            self.browsed = Some(now);
            self.browses += 1;
            for kind in [Kind::Bundle, Kind::Channel] {
                questions.push((kind.service().map(String::from).into(), mdns::PTR));
            }
        }
        self.dante.retain(|_, instance| {
            let lifetime = if matches!(instance.said, Said::Nothing) { NAME_LIFETIME } else { RECORD_LIFETIME };
            now.duration_since(instance.heard) < lifetime
        });
        for ((kind, name), instance) in &mut self.dante {
            let (wanted, every) = match instance.said {
                Said::Nothing => (true, ASK_NAME_EVERY),
                _ => (now.duration_since(instance.heard) >= REFRESH_AFTER, REFRESH_EVERY),
            };
            if wanted && instance.asked.is_none_or(|at| now.duration_since(at) >= every) {
                instance.asked = Some(now);
                questions.push((kind.name(name), mdns::TXT));
            }
        }
        questions
    }

    fn bundles(&self) -> impl Iterator<Item = &Bundle> {
        self.dante.values().filter_map(|i| if let Said::Bundle(b) = &i.said { Some(b) } else { None })
    }

    fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.dante.values().filter_map(|i| if let Said::Channel(c) = &i.said { Some(c) } else { None })
    }

    /// The flow's own word, else what a channel of its device says, else the usual.
    fn sample_rate(&self, bundle: &Bundle) -> u32 {
        bundle
            .sample_rate
            .or_else(|| self.channels().filter(|c| c.device == bundle.device).find_map(|c| c.sample_rate))
            .unwrap_or(dante::USUAL_RATE)
    }

    fn streams(&mut self, now: Instant) -> Vec<Stream> {
        self.sessions.retain(|_, (_, heard)| now.duration_since(*heard) < SESSION_LIFETIME);
        let dante = self.bundles().map(|b| Stream {
            name: dante_name(b),
            params: StreamParams {
                wire: Wire::Dante,
                address: b.address,
                port: b.port,
                channels: b.channels,
                encoding: b.encoding,
                sample_rate: self.sample_rate(b),
            },
            channel_names: dante::channel_names(b, self.channels()),
        });
        let aes67 = self.sessions.values().map(|(s, _)| {
            let shared = self.sessions.values().filter(|(o, _)| o.name == s.name).count() > 1;
            let suffix = if shared { format!(" [{}]", s.address) } else { String::new() };
            Stream {
                name: format!("{AES67_PREFIX}{}{suffix}", s.name),
                params: StreamParams {
                    wire: Wire::Rtp { payload_type: Some(s.payload_type) },
                    address: s.address,
                    port: s.port,
                    channels: s.channels,
                    encoding: s.encoding,
                    sample_rate: s.sample_rate,
                },
                channel_names: Vec::new(),
            }
        });
        let mut streams: Vec<Stream> = dante.chain(aes67).collect();
        streams.sort_by(|a, b| a.name.cmp(&b.name));
        streams.dedup_by(|a, b| a.name == b.name);
        streams
    }
}

fn dante_name(b: &Bundle) -> String {
    let flow = if b.flow.bytes().all(|c| c.is_ascii_digit()) { format!("flow {}", b.flow) } else { b.flow.clone() };
    format!("{DANTE_PREFIX}{} / {flow} ({} ch)", b.device, b.channels)
}

/// Whether a stored device name is one discovery makes, not a typed address.
pub fn is_stream_name(name: &str) -> bool {
    name.starts_with(DANTE_PREFIX) || name.starts_with(AES67_PREFIX)
}

/// A name without what may change while it stays the same stream: the channel
/// count of a Dante flow, the address added to tell two AES67 sessions apart.
fn base_name(name: &str) -> &str {
    let cut = if name.starts_with(DANTE_PREFIX) && name.ends_with(" ch)") {
        name.rfind(" (")
    } else if name.ends_with(']') {
        name.rfind(" [")
    } else {
        None
    };
    cut.map_or(name, |at| &name[..at])
}

/// Which of the announced names a stored name means: itself, else the only one
/// that differs in such a detail.
pub fn match_name<'a>(names: &'a [String], stored: &str) -> Option<&'a String> {
    if let Some(exact) = names.iter().find(|n| *n == stored) {
        return Some(exact);
    }
    let mut same = names.iter().filter(|n| base_name(n) == base_name(stored));
    same.next().filter(|_| same.next().is_none())
}

pub fn find<'a>(streams: &'a [Stream], stored: &str) -> Option<&'a Stream> {
    let names: Vec<String> = streams.iter().map(|s| s.name.clone()).collect();
    let name = match_name(&names, stored)?;
    streams.iter().find(|s| &s.name == name)
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        if let Err(e) = thread::Builder::new().name("lightbeat-audio-discovery".into()).spawn(listen) {
            eprintln!("[audio/network] discovery: {e}");
        }
        Mutex::new(Cache::default())
    })
}

/// The streams announced right now.
pub fn streams() -> Vec<Stream> {
    cache().lock().streams(Instant::now())
}

/// Problems to show in the Setup: discovery that does not work, and Dante
/// flows that are announced in a way we cannot read.
pub fn problems() -> Vec<String> {
    let cache = cache().lock();
    let unreadable = cache.dante.iter().filter_map(|((_, name), instance)| match &instance.said {
        Said::Unreadable(why) => Some(format!("Dante flow {name} cannot be read: {why}")),
        _ => None,
    });
    cache.errors.iter().cloned().chain(unreadable).collect()
}

fn sap_socket() -> std::io::Result<UdpSocket> {
    let bind = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, sap::PORT);
    socket::open(bind, true, TURN)
}

/// Shares the mDNS port with the system's own responder; never waits.
fn mdns_socket() -> std::io::Result<UdpSocket> {
    let bind = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, mdns::PORT);
    let socket = socket::open(bind, true, TURN)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn listen() {
    let mut errors = Vec::new();
    let sap = sap_socket()
        .map_err(|e| errors.push(format!("AES67 streams cannot be found ({e}); type the address.")))
        .ok();
    let mdns = mdns_socket()
        .map_err(|e| errors.push(format!("Dante flows cannot be found ({e}); type the address.")))
        .ok();
    cache().lock().errors = errors;

    let mut datagram = vec![0u8; 65_536];
    let mut joined: Option<Instant> = None;
    let mut asked: Option<Instant> = None;
    loop {
        if joined.is_none_or(|at| at.elapsed() >= REJOIN_EVERY) {
            // Without a network there is nothing to hear; the next round tries again.
            for group in sap::GROUPS {
                if let Some(socket) = &sap {
                    let _ = socket::join(socket, group);
                }
            }
            if let Some(socket) = &mdns {
                let _ = socket::join(socket, mdns::GROUP);
            }
            joined = Some(Instant::now());
        }
        match &sap {
            Some(socket) => {
                if let Ok(length) = socket.recv(&mut datagram) {
                    cache().lock().hear_sap(&datagram[..length], Instant::now());
                }
            }
            None => thread::sleep(TURN),
        }
        let Some(socket) = &mdns else { continue };
        while let Ok(length) = socket.recv(&mut datagram) {
            if let Some(records) = mdns::parse(&datagram[..length]) {
                cache().lock().hear_mdns(&records, Instant::now());
            }
        }
        if asked.is_none_or(|at| at.elapsed() >= ASK_EVERY) {
            asked = Some(Instant::now());
            let questions = cache().lock().questions(Instant::now());
            for packet in mdns::queries(&questions) {
                mdns::ask(socket, &packet);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::network::Encoding;
    use crate::audio::network::mdns::tests::{name_data, response, txt_data};

    fn announce(origin: &str, name: &str, group: &str, deletion: bool) -> Vec<u8> {
        let mut p = vec![if deletion { 0x24 } else { 0x20 }, 0, 0, 1, 10, 0, 0, 2];
        p.extend(
            format!("v=0\no=- {origin} 1 IN IP4 10.0.0.2\ns={name}\nc=IN IP4 {group}\nm=audio 5004 RTP/AVP 97\na=rtpmap:97 L24/48000/2\n")
                .bytes(),
        );
        p
    }

    #[test]
    fn sessions_come_go_and_expire() {
        let mut cache = Cache::default();
        let now = Instant::now();
        cache.hear_sap(&announce("1", "Mix", "239.69.0.1", false), now);
        assert_eq!(cache.streams(now)[0].name, "AES67: Mix");
        cache.hear_sap(&announce("2", "Mix", "239.69.0.2", false), now);
        let names: Vec<String> = cache.streams(now).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["AES67: Mix [239.69.0.1]", "AES67: Mix [239.69.0.2]"]);
        cache.hear_sap(&announce("2", "Mix", "239.69.0.2", true), now);
        assert_eq!(cache.streams(now).len(), 1);
        assert!(cache.streams(now + SESSION_LIFETIME).is_empty());
    }

    #[test]
    fn dante_flows_are_named_by_device_and_flow() {
        let bundle = Bundle {
            device: "Desk".into(),
            flow: "3".into(),
            address: Ipv4Addr::new(239, 255, 0, 1),
            port: 4321,
            channels: 2,
            encoding: Encoding::L24,
            sample_rate: Some(48_000),
        };
        assert_eq!(dante_name(&bundle), "Dante: Desk / flow 3 (2 ch)");
    }

    const BUND: [&str; 4] = ["3@Desk", "_netaudio-bund", "_udp", "local"];
    const LEFT: [&str; 4] = ["Left@Desk", "_netaudio-chan", "_udp", "local"];

    fn hear(cache: &mut Cache, records: &[(&[&str], u16, u32, Vec<u8>)], now: Instant) {
        cache.hear_mdns(&mdns::parse(&response(records)).unwrap(), now);
    }

    fn asked(cache: &mut Cache, now: Instant) -> Vec<String> {
        cache.questions(now).into_iter().map(|(n, kind)| format!("{} {kind}", n.join("."))).collect()
    }

    #[test]
    fn a_flow_is_found_through_a_channel_that_names_it() {
        let mut cache = Cache::default();
        let now = Instant::now();
        assert_eq!(asked(&mut cache, now), ["_netaudio-bund._udp.local 12", "_netaudio-chan._udp.local 12"]);

        // Browsing only gives the channel's name; its record is asked for.
        let chan_service: &[&str] = &LEFT[1..];
        hear(&mut cache, &[(chan_service, mdns::PTR, 4500, name_data(&LEFT))], now);
        let now = now + Duration::from_millis(1500);
        assert_eq!(asked(&mut cache, now)[2..], ["Left@Desk._netaudio-chan._udp.local 16"]);

        // The channel says it is in flow 3, a flow nobody announced: asked for by name.
        hear(&mut cache, &[(&LEFT, mdns::TXT, 4500, txt_data(&["rate=96000", "b.3=1"]))], now);
        assert!(cache.streams(now).is_empty());
        let now = now + Duration::from_millis(1500);
        assert_eq!(asked(&mut cache, now)[2..], ["3@Desk._netaudio-bund._udp.local 16"]);
        assert!(asked(&mut cache, now + Duration::from_millis(500)).is_empty());

        // No rate in the flow's record: the channel's counts. Hex is read.
        hear(&mut cache, &[(&BUND, mdns::TXT, 4500, txt_data(&["nchan=0x2", "enc=24", "A.0=239.255.1.2", "p.0=4321"]))], now);
        let streams = cache.streams(now);
        assert_eq!(streams[0].name, "Dante: Desk / flow 3 (2 ch)");
        assert_eq!(streams[0].params.sample_rate, 96_000);
        assert_eq!(streams[0].params.address, Ipv4Addr::new(239, 255, 1, 2));
        assert_eq!(streams[0].channel_names, ["Left"]);
    }

    #[test]
    fn records_are_refreshed_withdrawn_and_forgotten() {
        let good = txt_data(&["nchan=2", "enc=24", "a.0=239.255.1.2", "p.0=4321"]);
        let mut cache = Cache::default();
        let start = Instant::now();
        hear(&mut cache, &[(&BUND, mdns::TXT, 4500, good.clone())], start);
        assert_eq!(cache.streams(start)[0].params.sample_rate, dante::USUAL_RATE);
        assert!(!asked(&mut cache, start + Duration::from_secs(30)).iter().any(|q| q.starts_with("3@Desk")));
        assert!(asked(&mut cache, start + REFRESH_AFTER).iter().any(|q| q.starts_with("3@Desk")));
        assert!(!asked(&mut cache, start + REFRESH_AFTER + Duration::from_secs(1)).iter().any(|q| q.starts_with("3@Desk")));
        asked(&mut cache, start + RECORD_LIFETIME);
        assert!(cache.streams(start).is_empty());

        hear(&mut cache, &[(&BUND, mdns::TXT, 4500, good)], start);
        hear(&mut cache, &[(&BUND, mdns::TXT, 0, Vec::new())], start);
        assert!(cache.streams(start).is_empty());

        // A name that never answers is given up; an unreadable flow is reported.
        hear(&mut cache, &[(&BUND[1..], mdns::PTR, 4500, name_data(&BUND))], start);
        asked(&mut cache, start + NAME_LIFETIME);
        assert!(cache.dante.is_empty());
        hear(&mut cache, &[(&BUND, mdns::TXT, 4500, txt_data(&["nchan=2", "enc=24"]))], start);
        let Said::Unreadable(why) = &cache.dante.values().next().unwrap().said else { panic!("readable") };
        assert!(why.contains("a.0") && why.contains("nchan=2"));
    }

    #[test]
    fn a_stored_name_survives_a_changed_detail() {
        let names: Vec<String> =
            ["Dante: Desk / flow 3 (4 ch)", "AES67: Mix [239.69.0.1]", "AES67: Mix [239.69.0.2]"].map(String::from).into();
        assert_eq!(match_name(&names, "Dante: Desk / flow 3 (2 ch)"), Some(&names[0]));
        assert_eq!(match_name(&names, "AES67: Mix [239.69.0.2]"), Some(&names[2]));
        assert_eq!(match_name(&names, "AES67: Mix"), None);
        assert_eq!(match_name(&names, "Dante: Desk / flow 4 (4 ch)"), None);
        assert_eq!(match_name(&names[..2], "AES67: Mix"), Some(&names[1]));
    }
}
