//! The network foundation: a small HTTP server, mDNS discovery and a client
//! for talking to other LightBeat instances. Off until the user switches it on
//! (View, Network). Plain threads, no async runtime; the UI thread only reads
//! shared state and polls channels. See CLAUDE.md section 3h.
//!
//! - `router`: (method, path) to a `Route`, pure.
//! - `server`: the HTTP server and its per-request threads.
//! - `bridge`: how those threads ask the UI thread for the project and setup.
//! - `lockout`: the wrong-PIN rule.
//! - `discovery`, `peers`: mDNS and the list of found instances.
//! - `client`: fetching from another instance (blocking, on worker threads).

pub mod bridge;
pub mod client;
pub mod config;
pub mod discovery;
pub mod ids;
pub mod layer;
pub mod lockout;
pub mod peers;
pub mod router;
pub mod server;
pub mod web;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::{Deserialize, Serialize};

use bridge::UiBridge;
use config::NetworkConfig;
use discovery::{Announce, Discovery, Event};
use peers::{Found, PeerList};
use server::{HttpServer, Shared};

pub const SERVICE_TYPE: &str = "_lightbeat._tcp.local.";

/// How often a listed peer is asked for its info again.
const INFO_EVERY: Duration = Duration::from_secs(5);
/// While the window is closed only the linked instance is watched, less often.
const LINKED_INFO_EVERY: Duration = Duration::from_secs(10);

/// The answer of `/api/info`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Info {
    pub app: String,
    pub instance_id: String,
    pub name: String,
    pub version: String,
    pub project_schema: u32,
    pub setup_schema: u32,
    pub project_name: String,
    /// SHA-256 of exactly the text `/api/setup` serves.
    pub setup_hash: String,
}

impl Default for Info {
    fn default() -> Self {
        Self {
            app: "lightbeat".to_string(),
            instance_id: String::new(),
            name: String::new(),
            version: String::new(),
            project_schema: 0,
            setup_schema: 0,
            project_name: String::new(),
            setup_hash: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Setup,
    Project,
}

impl JobKind {
    fn path(self) -> &'static str {
        match self {
            JobKind::Setup => "/api/setup",
            JobKind::Project => "/api/project",
        }
    }
}

/// A finished download from another instance.
pub struct JobDone {
    pub kind: JobKind,
    pub peer_id: String,
    pub peer_name: String,
    pub peer_project: String,
    pub result: Result<String, String>,
    /// The download failed because of the PIN.
    pub bad_pin: bool,
}

/// What a worker thread found out, waiting to be merged into the list.
enum Fetched {
    Info { instance_id: String, result: Result<Info, String> },
    Manual { result: Result<(Info, Vec<IpAddr>, u16), String> },
}

/// What the UI wants of the network this frame.
pub struct Wanted<'a> {
    pub config: &'a NetworkConfig,
    /// What to publish about this instance; `instance_id` and `name` are filled in here.
    pub info: Info,
    /// The Network window is open.
    pub window_open: bool,
}

pub struct NetService {
    shared: Arc<Shared>,
    /// Sends this computer's Network stacks to one host.
    pub sender: layer::sender::LayerSender,
    server: Option<HttpServer>,
    /// What the last start was attempted for, so that a failure is not retried
    /// every frame.
    attempted: Option<(bool, u16)>,
    pub server_error: Option<String>,
    discovery: Discovery,
    pub peers: PeerList,
    own_id: String,
    published: Option<(String, Info)>,
    fetched_tx: Sender<Fetched>,
    fetched_rx: Receiver<Fetched>,
    jobs_tx: Sender<JobDone>,
    jobs_rx: Receiver<JobDone>,
    /// Downloads and manual connections in progress.
    pub busy: usize,
    /// The last problem of a manual connection.
    pub manual_error: Option<String>,
}

impl NetService {
    pub fn new(ctx: egui::Context, effects: crate::engine::effects::EffectHub) -> Self {
        let bridge = UiBridge::new();
        bridge.set_context(ctx);
        let (fetched_tx, fetched_rx) = unbounded();
        let (jobs_tx, jobs_rx) = unbounded();
        Self {
            shared: Shared::new(bridge),
            sender: layer::sender::LayerSender::start(effects),
            server: None,
            attempted: None,
            server_error: None,
            discovery: Discovery::default(),
            peers: PeerList::default(),
            own_id: String::new(),
            published: None,
            fetched_tx,
            fetched_rx,
            jobs_tx,
            jobs_rx,
            busy: 0,
            manual_error: None,
        }
    }

    pub fn bridge(&self) -> &Arc<UiBridge> {
        &self.shared.bridge
    }

    /// What the web Desk's sessions share with the UI thread.
    pub fn web(&self) -> &Arc<web::hub::WebDesk> {
        &self.shared.web
    }

    /// What guests streamed in, for the Remote Layer nodes and the window.
    pub fn layers(&self) -> &Arc<layer::hub::LayerHub> {
        &self.shared.layers
    }

    /// The UI should describe the Desk now: the server runs and a browser is
    /// connected or about to be.
    pub fn web_wanted(&self) -> bool {
        self.server.is_some() && self.shared.web.wanted(Instant::now())
    }

    pub fn listening_port(&self) -> Option<u16> {
        self.server.as_ref().map(HttpServer::port)
    }

    pub fn discovery_error(&self) -> Option<&str> {
        self.discovery.error.as_deref()
    }

    /// Called every frame: make the server, announcement and browsing match
    /// the settings, and merge what the worker threads found.
    pub fn sync(&mut self, wanted: Wanted) {
        let cfg = wanted.config;
        let now = Instant::now();
        self.own_id = cfg.instance_id.clone();

        self.sync_server(cfg);

        let announce = (self.server.is_some()).then(|| Announce {
            name: cfg.name.clone(),
            port: self.listening_port().unwrap_or(cfg.port),
            instance_id: cfg.instance_id.clone(),
        });
        let linked_id = cfg.linked_setup.as_ref().map(|l| l.instance_id.as_str());
        let browse = wanted.window_open || linked_id.is_some();
        self.discovery.sync(announce.as_ref(), browse);
        if !self.discovery.is_browsing() && self.peers.peers.iter().any(|p| !p.manual) {
            self.peers.drop_discovered();
        }

        let info = Info { instance_id: cfg.instance_id.clone(), name: cfg.name.clone(), ..wanted.info };
        if self.published.as_ref() != Some(&(cfg.pin.clone(), info.clone())) {
            self.shared.publish(&cfg.pin, info.clone());
            self.published = Some((cfg.pin.clone(), info));
        }

        for event in self.discovery.poll() {
            match event {
                Event::Found(found) => self.peers.upsert(found, &self.own_id, now),
                Event::Removed(fullname) => self.peers.remove_fullname(&fullname),
            }
        }
        self.merge_fetched(now);
        self.peers.expire(now);

        let (every, only) = if wanted.window_open { (INFO_EVERY, None) } else { (LINKED_INFO_EVERY, linked_id) };
        for id in self.peers.due_for_info(now, every, only) {
            self.peers.mark_asked(&id, now);
            if let Some(peer) = self.peers.get(&id) {
                let (addresses, port, tx) = (peer.addresses.clone(), peer.port, self.fetched_tx.clone());
                std::thread::spawn(move || {
                    let result = client::fetch_info(&addresses, port);
                    let _ = tx.send(Fetched::Info { instance_id: id, result });
                });
            }
        }
    }

    fn sync_server(&mut self, cfg: &NetworkConfig) {
        let key = (cfg.enabled, cfg.port);
        if self.attempted == Some(key) {
            return;
        }
        self.attempted = Some(key);
        // Dropping the old server stops it and frees the port first.
        self.server = None;
        // Tokens do not outlive the service: a browser logs in again.
        self.shared.web.end_all_sessions();
        self.server_error = None;
        if !cfg.enabled {
            return;
        }
        match HttpServer::start(cfg.port, self.shared.clone()) {
            Ok(s) => self.server = Some(s),
            Err(e) => self.server_error = Some(format!("Could not listen on {e}")),
        }
    }

    fn merge_fetched(&mut self, now: Instant) {
        for message in self.fetched_rx.try_iter().collect::<Vec<_>>() {
            match message {
                Fetched::Info { instance_id, result: Ok(info) } => self.peers.set_info(&instance_id, info, now),
                Fetched::Info { instance_id, result: Err(e) } => self.peers.set_info_error(&instance_id, e),
                Fetched::Manual { result } => {
                    self.busy = self.busy.saturating_sub(1);
                    match result {
                        Ok((info, _, _)) if info.instance_id == self.own_id => {
                            self.manual_error = Some("That is this instance.".to_string());
                        }
                        Ok((info, addresses, port)) => {
                            let id = info.instance_id.clone();
                            self.peers.upsert(
                                Found {
                                    instance_id: id.clone(),
                                    name: info.name.clone(),
                                    addresses,
                                    port,
                                    version: info.version.clone(),
                                    manual: true,
                                    fullname: None,
                                },
                                &self.own_id,
                                now,
                            );
                            self.peers.set_info(&id, info, now);
                            self.peers.mark_asked(&id, now);
                            self.manual_error = None;
                        }
                        Err(e) => self.manual_error = Some(e),
                    }
                }
            }
        }
    }

    /// "Connect to address": look the address up and ask it who it is.
    pub fn add_manual(&mut self, text: &str) {
        self.busy += 1;
        self.manual_error = None;
        let (text, tx) = (text.to_string(), self.fetched_tx.clone());
        std::thread::spawn(move || {
            let result = client::resolve(&text).and_then(|(addresses, port)| {
                let info = client::fetch_info(&addresses, port)?;
                Ok((info, addresses, port))
            });
            let _ = tx.send(Fetched::Manual { result });
        });
    }

    /// Download the setup or the project of a listed peer.
    pub fn start_job(&mut self, kind: JobKind, peer_id: &str, pin: &str) {
        let Some(peer) = self.peers.get(peer_id) else { return };
        self.busy += 1;
        let (addresses, port, pin, tx) = (peer.addresses.clone(), peer.port, pin.to_string(), self.jobs_tx.clone());
        let (peer_id, peer_name) = (peer.instance_id.clone(), peer.name.clone());
        let peer_project = peer.info.as_ref().map(|i| i.project_name.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            let mut result = Err("It has no address.".to_string());
            let mut bad_pin = false;
            for ip in addresses {
                match client::fetch_private(ip, port, kind.path(), &pin) {
                    Ok(body) => {
                        result = Ok(body);
                        break;
                    }
                    Err(client::FetchError::Unreachable(m)) => result = Err(m),
                    Err(client::FetchError::Refused(m)) => {
                        result = Err(m);
                        break;
                    }
                    Err(client::FetchError::BadPin(m)) => {
                        result = Err(m);
                        bad_pin = true;
                        break;
                    }
                }
            }
            let _ = tx.send(JobDone { kind, peer_id, peer_name, peer_project, result, bad_pin });
        });
    }

    /// Finished downloads, for the app to apply.
    pub fn take_done(&mut self) -> Vec<JobDone> {
        let done: Vec<JobDone> = self.jobs_rx.try_iter().collect();
        self.busy = self.busy.saturating_sub(done.len());
        done
    }

    /// Stop everything (exit).
    pub fn shutdown(&mut self) {
        self.server = None;
        self.attempted = None;
        self.discovery.stop();
    }
}
