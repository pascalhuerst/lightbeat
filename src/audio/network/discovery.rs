//! What is announced on the network: Dante flows over mDNS and AES67 streams
//! over SAP. One background thread, started the first time somebody asks; it
//! only listens, so it then runs until the program ends.

use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent};
use parking_lot::Mutex;

use super::dante::{self, Bundle, Channel};
use super::{StreamParams, Wire, sap, sdp, socket};

/// Announcements repeat about every 30 s; a few may get lost.
const SESSION_LIFETIME: Duration = Duration::from_secs(300);
const REJOIN_EVERY: Duration = Duration::from_secs(60);
const DANTE_PREFIX: &str = "Dante: ";
const AES67_PREFIX: &str = "AES67: ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub name: String,
    pub params: StreamParams,
    /// Channel names, where they are announced.
    pub channel_names: Vec<String>,
}

#[derive(Default)]
struct Cache {
    /// By mDNS full name.
    bundles: BTreeMap<String, Bundle>,
    channels: HashMap<String, Channel>,
    /// Announcements that could not be understood, with why and what they said.
    unreadable: BTreeMap<String, String>,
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

    fn resolved(&mut self, service: &mdns_sd::ResolvedService) {
        let fullname = service.get_fullname().to_string();
        let txt: HashMap<String, String> = service
            .get_properties()
            .iter()
            .map(|p| (p.key().to_ascii_lowercase(), p.val_str().to_string()))
            .collect();
        let instance = |kind: &str| {
            mdns_sd::instance_name_unescaped(fullname.strip_suffix(kind).unwrap_or(&fullname).trim_end_matches('.'))
        };
        if fullname.ends_with(dante::CHANNEL_SERVICE) {
            if let Some(channel) = dante::channel(&instance(dante::CHANNEL_SERVICE), &txt) {
                self.channels.insert(fullname, channel);
            }
            return;
        }
        let name = instance(dante::BUNDLE_SERVICE);
        match dante::bundle(&name, &txt) {
            Ok(bundle) => {
                self.unreadable.remove(&name);
                self.bundles.insert(fullname, bundle);
            }
            Err(why) => {
                let mut said: Vec<String> = txt.iter().map(|(k, v)| format!("{k}={v}")).collect();
                said.sort();
                self.unreadable.insert(name, format!("{why} ({})", said.join(" ")));
            }
        }
    }

    fn removed(&mut self, fullname: &str) {
        self.bundles.remove(fullname);
        self.channels.remove(fullname);
    }

    fn streams(&mut self, now: Instant) -> Vec<Stream> {
        self.sessions.retain(|_, (_, heard)| now.duration_since(*heard) < SESSION_LIFETIME);
        let dante = self.bundles.values().map(|b| Stream {
            name: dante_name(b),
            params: StreamParams {
                wire: Wire::Dante,
                address: b.address,
                port: b.port,
                channels: b.channels,
                encoding: b.encoding,
                sample_rate: b.sample_rate,
            },
            channel_names: dante::channel_names(b, self.channels.values()),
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
    let unreadable = cache.unreadable.iter().map(|(name, why)| format!("Dante flow {name} cannot be read: {why}"));
    cache.errors.iter().cloned().chain(unreadable).collect()
}

fn sap_socket() -> std::io::Result<UdpSocket> {
    let bind = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, sap::PORT);
    socket::open(bind, true, Duration::from_millis(250))
}

fn browse(daemon: &ServiceDaemon) -> Result<Vec<Receiver<ServiceEvent>>, mdns_sd::Error> {
    [dante::BUNDLE_SERVICE, dante::CHANNEL_SERVICE].iter().map(|s| daemon.browse(s)).collect()
}

fn listen() {
    let mut errors = Vec::new();
    let sap = sap_socket()
        .map_err(|e| errors.push(format!("AES67 streams cannot be found ({e}); type the address.")))
        .ok();
    let mdns = ServiceDaemon::new()
        .and_then(|daemon| browse(&daemon).map(|receivers| (daemon, receivers)))
        .map_err(|e| errors.push(format!("Dante flows cannot be found ({e}); type the address.")))
        .ok();
    cache().lock().errors = errors;

    let mut datagram = vec![0u8; 65_536];
    let mut joined: Option<Instant> = None;
    loop {
        match &sap {
            Some(socket) => {
                if joined.is_none_or(|at| at.elapsed() >= REJOIN_EVERY) {
                    for group in sap::GROUPS {
                        // Without a network there is nothing to hear; the next round tries again.
                        let _ = socket::join(socket, group);
                    }
                    joined = Some(Instant::now());
                }
                if let Ok(length) = socket.recv(&mut datagram) {
                    cache().lock().hear_sap(&datagram[..length], Instant::now());
                }
            }
            None => thread::sleep(Duration::from_millis(250)),
        }
        let Some((_, receivers)) = &mdns else { continue };
        for receiver in receivers {
            for event in receiver.try_iter() {
                match event {
                    ServiceEvent::ServiceResolved(service) => cache().lock().resolved(&service),
                    ServiceEvent::ServiceRemoved(_, fullname) => cache().lock().removed(&fullname),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::network::Encoding;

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
            sample_rate: 48_000,
        };
        assert_eq!(dante_name(&bundle), "Dante: Desk / flow 3 (2 ch)");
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
