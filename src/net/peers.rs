//! The list of other instances found on the network: merging what mDNS and
//! manual addresses report, expiry, and when to ask a peer for its info again.
//! All pure, with the clock passed in.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use super::Info;
use super::config::LinkedSetup;

/// A peer that has not been heard of for this long is dropped (mDNS ones).
pub const PEER_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct Peer {
    pub instance_id: String,
    pub name: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub version: String,
    pub last_seen: Instant,
    /// Typed in by the user: never expires.
    pub manual: bool,
    /// The mDNS name, to match a removal.
    pub fullname: Option<String>,
    pub info: Option<Info>,
    pub info_asked: Option<Instant>,
    pub info_error: Option<String>,
}

/// What a browse event or a typed address says about a peer.
#[derive(Clone, Debug)]
pub struct Found {
    pub instance_id: String,
    pub name: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub version: String,
    pub manual: bool,
    pub fullname: Option<String>,
}

#[derive(Default)]
pub struct PeerList {
    pub peers: Vec<Peer>,
}

impl PeerList {
    /// Add or refresh a peer. Ourselves (`own_id`) is never listed.
    pub fn upsert(&mut self, found: Found, own_id: &str, now: Instant) {
        if found.instance_id == own_id || found.instance_id.is_empty() || found.addresses.is_empty() {
            return;
        }
        match self.peers.iter_mut().find(|p| p.instance_id == found.instance_id) {
            Some(p) => {
                p.name = found.name;
                p.addresses = found.addresses;
                p.port = found.port;
                p.version = found.version;
                p.last_seen = now;
                p.manual |= found.manual;
                if found.fullname.is_some() {
                    p.fullname = found.fullname;
                }
            }
            None => self.peers.push(Peer {
                instance_id: found.instance_id,
                name: found.name,
                addresses: found.addresses,
                port: found.port,
                version: found.version,
                last_seen: now,
                manual: found.manual,
                fullname: found.fullname,
                info: None,
                info_asked: None,
                info_error: None,
            }),
        }
        self.peers.sort_by_key(|p| p.name.to_lowercase());
    }

    pub fn remove_fullname(&mut self, fullname: &str) {
        self.peers.retain(|p| p.manual || p.fullname.as_deref() != Some(fullname));
    }

    pub fn expire(&mut self, now: Instant) {
        self.peers.retain(|p| p.manual || now.duration_since(p.last_seen) < PEER_TTL);
    }

    /// Forget what browsing found (browsing stopped), keeping typed addresses.
    pub fn drop_discovered(&mut self) {
        self.peers.retain(|p| p.manual);
    }

    pub fn get(&self, instance_id: &str) -> Option<&Peer> {
        self.peers.iter().find(|p| p.instance_id == instance_id)
    }

    /// Peers whose info should be fetched now: never asked, or asked longer ago
    /// than `every`. `only` restricts it to one instance (the linked one while
    /// the window is closed).
    pub fn due_for_info(&self, now: Instant, every: Duration, only: Option<&str>) -> Vec<String> {
        self.peers
            .iter()
            .filter(|p| only.is_none_or(|id| p.instance_id == id))
            .filter(|p| p.info_asked.is_none_or(|t| now.duration_since(t) >= every))
            .map(|p| p.instance_id.clone())
            .collect()
    }

    pub fn mark_asked(&mut self, instance_id: &str, now: Instant) {
        if let Some(p) = self.peers.iter_mut().find(|p| p.instance_id == instance_id) {
            p.info_asked = Some(now);
        }
    }

    pub fn set_info(&mut self, instance_id: &str, info: Info, now: Instant) {
        if let Some(p) = self.peers.iter_mut().find(|p| p.instance_id == instance_id) {
            p.info = Some(info);
            p.info_error = None;
            p.last_seen = now;
        }
    }

    pub fn set_info_error(&mut self, instance_id: &str, error: String) {
        if let Some(p) = self.peers.iter_mut().find(|p| p.instance_id == instance_id) {
            p.info_error = Some(error);
        }
    }
}

/// True when the instance a setup was loaded from now has another setup.
pub fn linked_setup_changed(linked: &LinkedSetup, info: &Info) -> bool {
    info.instance_id == linked.instance_id && !info.setup_hash.is_empty() && info.setup_hash != linked.setup_hash
}

/// Whether a peer's formats can be read by this build. A newer format is
/// refused by the schema when it is parsed; this only warns beforehand.
pub fn versions_fit(info: &Info, project_schema: u32, setup_schema: u32) -> bool {
    info.project_schema <= project_schema && info.setup_schema <= setup_schema
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(id: &str, name: &str) -> Found {
        Found {
            instance_id: id.into(),
            name: name.into(),
            addresses: vec![IpAddr::from([10, 0, 0, 5])],
            port: 7700,
            version: "1".into(),
            manual: false,
            fullname: Some(format!("{name}._lightbeat._tcp.local.")),
        }
    }

    #[test]
    fn ourselves_and_empty_records_are_not_listed() {
        let mut l = PeerList::default();
        let now = Instant::now();
        l.upsert(found("me", "Me"), "me", now);
        l.upsert(Found { addresses: vec![], ..found("x", "X") }, "me", now);
        l.upsert(found("", "Nameless"), "me", now);
        assert!(l.peers.is_empty());
    }

    #[test]
    fn the_same_instance_is_one_entry_that_follows_changes() {
        let mut l = PeerList::default();
        let t0 = Instant::now();
        l.upsert(found("a", "Stage"), "me", t0);
        l.upsert(Found { port: 7701, ..found("a", "Stage left") }, "me", t0 + Duration::from_secs(1));
        assert_eq!(l.peers.len(), 1);
        assert_eq!((l.peers[0].name.as_str(), l.peers[0].port), ("Stage left", 7701));
    }

    #[test]
    fn peers_are_sorted_by_name() {
        let mut l = PeerList::default();
        let now = Instant::now();
        l.upsert(found("b", "bravo"), "me", now);
        l.upsert(found("a", "Alpha"), "me", now);
        assert_eq!(l.peers[0].name, "Alpha");
    }

    #[test]
    fn discovered_peers_expire_and_typed_ones_do_not() {
        let mut l = PeerList::default();
        let t0 = Instant::now();
        l.upsert(found("a", "A"), "me", t0);
        l.upsert(Found { manual: true, fullname: None, ..found("b", "B") }, "me", t0);
        l.expire(t0 + PEER_TTL + Duration::from_secs(1));
        assert_eq!(l.peers.len(), 1);
        assert_eq!(l.peers[0].instance_id, "b");
    }

    #[test]
    fn a_removal_matches_by_the_mdns_name() {
        let mut l = PeerList::default();
        let now = Instant::now();
        l.upsert(found("a", "A"), "me", now);
        l.remove_fullname("A._lightbeat._tcp.local.");
        assert!(l.peers.is_empty());
    }

    #[test]
    fn info_is_asked_again_after_the_interval() {
        let mut l = PeerList::default();
        let t0 = Instant::now();
        l.upsert(found("a", "A"), "me", t0);
        l.upsert(found("b", "B"), "me", t0);
        let every = Duration::from_secs(5);
        assert_eq!(l.due_for_info(t0, every, None).len(), 2);
        l.mark_asked("a", t0);
        assert_eq!(l.due_for_info(t0 + Duration::from_secs(1), every, None), vec!["b".to_string()]);
        assert_eq!(l.due_for_info(t0 + every, every, Some("a")), vec!["a".to_string()]);
    }

    #[test]
    fn a_changed_hash_of_the_linked_instance_is_noticed() {
        let linked = LinkedSetup { instance_id: "a".into(), name: "A".into(), setup_hash: "h1".into() };
        let info = |id: &str, hash: &str| Info { instance_id: id.into(), setup_hash: hash.into(), ..Info::default() };
        assert!(!linked_setup_changed(&linked, &info("a", "h1")));
        assert!(linked_setup_changed(&linked, &info("a", "h2")));
        assert!(!linked_setup_changed(&linked, &info("b", "h2")));
        assert!(!linked_setup_changed(&linked, &info("a", "")));
    }

    #[test]
    fn newer_formats_do_not_fit() {
        let info = Info { project_schema: 5, setup_schema: 2, ..Info::default() };
        assert!(versions_fit(&info, 5, 2));
        assert!(!versions_fit(&info, 4, 2));
        assert!(!versions_fit(&info, 5, 1));
    }
}
