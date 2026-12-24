//! Owner of audio input streams + analyzer threads. Pattern mirrors
//! `InputControllerManager`: persistent configs in SetupFile, runtime state
//! kept here for the engine and UI to read.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use parking_lot::Mutex;

use serde::{Deserialize, Serialize};

use crate::audio::analyzers::{
    AnalyzerConfig, AnalyzerHandle, AnalyzerKind, AnalyzerWorker, SharedAnalyzerFrame, SharedPeak,
};
use crate::audio::backend::{
    AudioBackendKind, DEFAULT_SAMPLE_RATE, InputStream, StreamRequest, backend_for, mk_subscriber,
};
use crate::audio::network;
use crate::audio::network::stream::Link;
use crate::engine::types::{ParamDef, ParamValue};

// ---------- persistent config (SetupFile) ----------------------------------

fn default_enabled() -> bool { true }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInputConfig {
    pub id: u32,
    pub name: String,
    /// When false, the manager does not open a stream for this input, does
    /// not spawn analyzer threads, and the device is left alone. Flip back
    /// to true to claim the device again.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Which audio backend owns this input. Defaults to Cpal so setups that
    /// predate the backend selector still load unchanged.
    #[serde(default)]
    pub backend: AudioBackendKind,
    /// Backend-specific device display name; empty = no mapping yet.
    pub device_name: String,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub buffer_size_frames: Option<u32>,
    #[serde(default)]
    pub analyzers: Vec<AnalyzerConfig>,
}

// ---------- runtime --------------------------------------------------------

pub struct AudioInputRuntime {
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    pub backend: AudioBackendKind,
    pub device_name: String,
    pub sample_rate: Option<u32>,
    pub buffer_size_frames: Option<u32>,
    /// Desired analyzer kinds. Source of truth for reconcile and save.
    pub analyzer_kinds: Vec<AnalyzerKind>,
    /// Live per-analyzer handles (thread-safe param access). Populated by
    /// reconcile when the stream opens; kept in lockstep with
    /// `analyzer_kinds`. Empty until a stream is up.
    pub analyzer_handles: Vec<AnalyzerHandle>,
    /// Shared frame produced by the analyzer worker — holds the latest
    /// delay-aligned snapshot of all analyzer outputs. `None` until the
    /// stream is up.
    pub analyzer_frame: Option<SharedAnalyzerFrame>,
    /// Peak of the input's own samples, for the level meter of the Setup tab.
    /// `None` until the stream is up.
    pub peak: Option<SharedPeak>,
    pub status: ConnectionStatus,
    /// Negotiated sample rate from the backend once the stream opens (0 until then).
    pub actual_sample_rate: u32,
    pub actual_buffer_frames: usize,
    /// Audio Input node id currently bound to this input (None = available).
    /// Used by the node inspector to enforce exclusive selection.
    pub bound_to: Option<u64>,
    /// The open network stream, for the Setup page.
    pub network: Option<Link>,
    /// Why the last attempt to open failed.
    pub error: Option<String>,
}

impl AudioInputRuntime {
    pub(crate) fn from_config(c: &AudioInputConfig) -> Self {
        Self {
            id: c.id,
            name: c.name.clone(),
            enabled: c.enabled,
            backend: c.backend,
            device_name: c.device_name.clone(),
            sample_rate: c.sample_rate,
            buffer_size_frames: c.buffer_size_frames,
            analyzer_kinds: c.analyzers.iter().map(|a| a.kind).collect(),
            analyzer_handles: Vec::new(),
            analyzer_frame: None,
            peak: None,
            status: ConnectionStatus::Disconnected,
            actual_sample_rate: 0,
            actual_buffer_frames: 0,
            bound_to: None,
            network: None,
            error: None,
        }
    }

    pub fn to_config(&self) -> AudioInputConfig {
        AudioInputConfig {
            id: self.id,
            name: self.name.clone(),
            enabled: self.enabled,
            backend: self.backend,
            device_name: self.device_name.clone(),
            sample_rate: self.sample_rate,
            buffer_size_frames: self.buffer_size_frames,
            analyzers: self
                .analyzer_kinds
                .iter()
                .map(|k| AnalyzerConfig::new(*k))
                .collect(),
        }
    }

    pub fn analyzer_param_defs(&self) -> Vec<ParamDef> {
        let mut defs = Vec::new();
        for (i, h) in self.analyzer_handles.iter().enumerate() {
            let prefix = format!("a{}.", i);
            for mut def in h.current_params() {
                let name = match &mut def {
                    ParamDef::Float { name, .. } => name,
                    ParamDef::Int { name, .. } => name,
                    ParamDef::Bool { name, .. } => name,
                    ParamDef::Choice { name, .. } => name,
                };
                *name = format!("{}{}", prefix, name).into();
                defs.push(def);
            }
        }
        defs
    }

    /// Route a `set_param` call by global index to (analyzer_index, local_index).
    pub fn route_param(&self, global_index: usize) -> Option<(usize, usize)> {
        let mut acc = 0usize;
        for (ai, h) in self.analyzer_handles.iter().enumerate() {
            let n = h.current_params().len();
            if global_index < acc + n {
                return Some((ai, global_index - acc));
            }
            acc += n;
        }
        None
    }

    pub fn set_param(&self, global_index: usize, value: ParamValue) {
        if let Some((ai, local)) = self.route_param(global_index) {
            self.analyzer_handles[ai].set_param(local, value);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connected,
    Waiting,
    Disabled,
}

pub type SharedAudioInputs = Arc<Mutex<Vec<AudioInputRuntime>>>;

// ---------- manager --------------------------------------------------------

pub struct AudioInputManager {
    pub shared: SharedAudioInputs,
    /// Active per-input streams. Dropped when the corresponding input is
    /// removed or its config (backend/device/rate/buffer) changes.
    streams: Vec<ActiveStream>,
    /// Cached device names per backend so we don't re-enumerate on every UI
    /// frame (backend enumeration can be slow and stderr-noisy).
    cached_devices: HashMap<AudioBackendKind, Vec<String>>,
    /// When `poll_network` last looked for announced streams.
    network_checked: Instant,
}

struct ActiveStream {
    input_id: u32,
    backend: AudioBackendKind,
    device_name: String,
    /// What the user *requested*. Compared against the desired config to
    /// decide whether the stream needs to be reopened. The backend may
    /// negotiate a different actual rate, but that's irrelevant for matching.
    requested_sample_rate: Option<u32>,
    buffer_size: Option<u32>,
    /// Analyzer kinds active on this stream's worker. Used so a change in
    /// analyzer set forces a worker rebuild.
    analyzer_kinds: Vec<AnalyzerKind>,
    _stream: InputStream,
    _worker: AnalyzerWorker,
}

impl AudioInputManager {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(Vec::new())),
            streams: Vec::new(),
            cached_devices: HashMap::new(),
            network_checked: Instant::now(),
        }
    }

    /// Common sample rates to offer in the UI. The backend negotiates the
    /// closest one the device actually supports — no per-device probing.
    pub const COMMON_SAMPLE_RATES: &'static [u32] = &[44_100, 48_000, 88_200, 96_000, 192_000];

    /// Mark `input_id` as bound to `node_id`, clearing any previous binding
    /// that node held. Used by the Audio Input node widget to enforce
    /// exclusive selection. Pass `input_id = 0` to release without binding
    /// to anything new.
    pub fn rebind(shared: &SharedAudioInputs, node_id: u64, input_id: u32) {
        let mut state = shared.lock();
        for c in state.iter_mut() {
            if c.bound_to == Some(node_id) {
                c.bound_to = None;
            }
        }
        if input_id != 0
            && let Some(c) = state.iter_mut().find(|c| c.id == input_id) {
                c.bound_to = Some(node_id);
            }
    }

    /// Release `node_id`'s binding (called from widget Drop).
    pub fn release(shared: &SharedAudioInputs, node_id: u64) {
        let mut state = shared.lock();
        for c in state.iter_mut() {
            if c.bound_to == Some(node_id) {
                c.bound_to = None;
            }
        }
    }

    /// Cached device names for a specific backend — used by the UI's device
    /// dropdown. Refreshed by `force_rescan` or the throttled scan in
    /// `tick_reconnect`.
    pub fn cached_devices_for(&self, backend: AudioBackendKind) -> &[String] {
        self.cached_devices.get(&backend).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Force a fresh device enumeration across all backends (UI "Refresh" button).
    pub fn force_rescan(&mut self) {
        self.rescan_devices();
        self.reconcile();
    }

    fn rescan_devices(&mut self) {
        let network_used = self.shared.lock().iter().any(|c| c.backend == AudioBackendKind::Network);
        for kind in AudioBackendKind::ALL {
            // Listing the network starts to listen for announcements, which
            // nobody without a network input needs.
            if *kind == AudioBackendKind::Network && !network_used {
                continue;
            }
            let names = backend_for(*kind).list_input_names();
            self.cached_devices.insert(*kind, names);
        }
    }

    /// Replace the entire input set (called on setup load/undo/redo).
    pub fn set_inputs(&mut self, inputs: &[AudioInputConfig]) {
        self.streams.clear();
        let mut state = self.shared.lock();
        *state = inputs.iter().map(AudioInputRuntime::from_config).collect();
        drop(state);
        self.reconcile();
    }

    pub fn export(&self) -> Vec<AudioInputConfig> {
        let state = self.shared.lock();
        state.iter().map(AudioInputRuntime::to_config).collect()
    }

    pub fn add_input(&mut self, name: String) -> u32 {
        let mut state = self.shared.lock();
        let id = state.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        state.push(AudioInputRuntime {
            id,
            name,
            enabled: true,
            backend: AudioBackendKind::default(),
            device_name: String::new(),
            sample_rate: Some(DEFAULT_SAMPLE_RATE),
            buffer_size_frames: None,
            analyzer_kinds: Vec::new(),
            analyzer_handles: Vec::new(),
            analyzer_frame: None,
            peak: None,
            status: ConnectionStatus::Disconnected,
            actual_sample_rate: 0,
            actual_buffer_frames: 0,
            bound_to: None,
            network: None,
            error: None,
        });
        drop(state);
        self.reconcile();
        id
    }

    pub fn remove_input(&mut self, id: u32) {
        let mut state = self.shared.lock();
        state.retain(|c| c.id != id);
        drop(state);
        self.reconcile();
    }

    pub fn rename(&mut self, id: u32, name: String) {
        let mut state = self.shared.lock();
        if let Some(c) = state.iter_mut().find(|c| c.id == id) {
            c.name = name;
        }
    }

    /// Enable or disable the input. When disabled, the stream is torn down
    /// (the device is released) and no analyzers run. When re-enabled,
    /// reconcile opens a fresh stream on the next tick.
    pub fn set_enabled(&mut self, id: u32, enabled: bool) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                if c.enabled == enabled { return; }
                c.enabled = enabled;
                if !enabled {
                    c.analyzer_handles.clear(); c.analyzer_frame = None; c.network = None; c.error = None;
                    c.status = ConnectionStatus::Disabled;
                    c.actual_sample_rate = 0;
                    c.actual_buffer_frames = 0;
                }
            }
        }
        self.reconcile();
    }

    /// Switch the backend for an input. Clears the device-name mapping since
    /// device names aren't portable across backends.
    pub fn set_backend(&mut self, id: u32, backend: AudioBackendKind) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                if c.backend == backend { return; }
                c.backend = backend;
                c.device_name = String::new();
                c.status = ConnectionStatus::Disconnected;
                c.analyzer_handles.clear(); c.analyzer_frame = None; c.network = None; c.error = None;
            }
        }
        self.reconcile();
    }

    pub fn set_device(&mut self, id: u32, device_name: String) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                c.device_name = device_name;
                c.status = ConnectionStatus::Disconnected;
                c.analyzer_handles.clear(); c.analyzer_frame = None; c.network = None; c.error = None; // analyzer threads are tied to a stream — start fresh
            }
        }
        self.reconcile();
    }

    pub fn set_sample_rate(&mut self, id: u32, rate: Option<u32>) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                c.sample_rate = rate;
                c.analyzer_handles.clear(); c.analyzer_frame = None; c.network = None; c.error = None;
            }
        }
        self.reconcile();
    }

    pub fn set_buffer_size(&mut self, id: u32, frames: Option<u32>) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == id) {
                c.buffer_size_frames = frames;
            }
        }
        self.reconcile();
    }

    pub fn add_analyzer(&mut self, input_id: u32, kind: AnalyzerKind) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == input_id) {
                c.analyzer_kinds.push(kind);
            }
        }
        // Streams are immutable after creation — drop the existing stream so
        // reconcile re-opens it with the new subscriber set.
        self.streams.retain(|s| s.input_id != input_id);
        self.reconcile();
    }

    pub fn remove_analyzer(&mut self, input_id: u32, analyzer_index: usize) {
        {
            let mut state = self.shared.lock();
            if let Some(c) = state.iter_mut().find(|c| c.id == input_id)
                && analyzer_index < c.analyzer_kinds.len() {
                    c.analyzer_kinds.remove(analyzer_index);
                }
        }
        self.streams.retain(|s| s.input_id != input_id);
        self.reconcile();
    }

    /// Called every frame. A network stream is waiting while no packets come,
    /// and may be announced at any time, also with other settings than before,
    /// so unlike a sound card it is looked for without a Rescan.
    pub fn poll_network(&mut self) {
        {
            let mut state = self.shared.lock();
            for c in state.iter_mut() {
                if let Some(link) = &c.network {
                    c.status = if link.stats.receiving() { ConnectionStatus::Connected } else { ConnectionStatus::Waiting };
                    c.actual_buffer_frames = self.streams.iter()
                        .find(|s| s.input_id == c.id)
                        .map_or(0, |s| s._stream.observed_chunk_frames());
                }
            }
        }
        if self.network_checked.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.network_checked = Instant::now();
        let wanted: Vec<u32> = self.shared.lock()
            .iter()
            .filter(|c| c.enabled && c.backend == AudioBackendKind::Network && !c.device_name.is_empty())
            .map(|c| c.id)
            .collect();
        if wanted.is_empty() {
            return;
        }
        let names = backend_for(AudioBackendKind::Network).list_input_names();
        self.cached_devices.insert(AudioBackendKind::Network, names);
        // A stream that is announced differently now is opened again. One that
        // is no longer announced stays: its packets may well still come.
        self.streams.retain(|s| {
            s._stream.network().is_none_or(|link| {
                network::resolve(&s.device_name).map_or(true, |now| now == link.params)
            })
        });
        if wanted.iter().any(|id| !self.streams.iter().any(|s| s.input_id == *id)) {
            self.reconcile_internal(Some(AudioBackendKind::Network));
        }
    }

    /// Names of enabled inputs that have a device configured but no open
    /// stream. Device lists are only re-enumerated on setup changes and
    /// `force_rescan`, never on a timer: enumerating ALSA probes every
    /// device and prints to stderr each time.
    pub fn missing_inputs(&self) -> Vec<String> {
        let state = self.shared.lock();
        state
            .iter()
            // A network stream that is open but silent is not missing.
            .filter(|c| c.enabled && c.status == ConnectionStatus::Waiting && c.network.is_none())
            .map(|c| c.name.clone())
            .collect()
    }

    fn reconcile(&mut self) {
        self.rescan_devices();
        self.reconcile_internal(None);
    }

    /// `only` limits which backend's missing streams are opened.
    fn reconcile_internal(&mut self, only: Option<AudioBackendKind>) {
        // Snapshot desired configs from the persistent kind list (not the
        // live `analyzers` vec — that's only populated after a successful
        // stream open).
        let desired: Vec<(u32, bool, AudioBackendKind, String, Option<u32>, Option<u32>, Vec<AnalyzerKind>)> = {
            let state = self.shared.lock();
            state
                .iter()
                .map(|c| {
                    (
                        c.id,
                        c.enabled,
                        c.backend,
                        c.device_name.clone(),
                        c.sample_rate,
                        c.buffer_size_frames,
                        c.analyzer_kinds.clone(),
                    )
                })
                .collect()
        };

        // Drop streams whose configured request no longer matches (disabled,
        // backend/device changed, analyzer set changed, device disappeared).
        // We compare the *request*, not the negotiated rate — the backend
        // may pick a different rate when the device can't honor the
        // request, and we don't want that to cause a respawn loop.
        let cached = self.cached_devices.clone();
        self.streams.retain(|s| {
            desired.iter().any(|(id, enabled, backend, name, sr, bs, kinds)| {
                *id == s.input_id
                    && *enabled
                    && *backend == s.backend
                    && *name == s.device_name
                    && *sr == s.requested_sample_rate
                    && *bs == s.buffer_size
                    && *kinds == s.analyzer_kinds
                    // An open network stream does not depend on being announced.
                    && (s.backend == AudioBackendKind::Network
                        || cached.get(&s.backend)
                            .is_some_and(|names| backend_for(s.backend).has_device(&s.device_name, names)))
            })
        });

        // Clear stale analyzer handles/frame on inputs whose stream was just
        // dropped. The worker thread exits when the stream closes (the audio
        // subscriber's senders are dropped), so keeping the handles around
        // would just leak frozen values.
        {
            let live_ids: Vec<u32> = self.streams.iter().map(|s| s.input_id).collect();
            let mut state = self.shared.lock();
            for c in state.iter_mut() {
                if !live_ids.contains(&c.id) {
                    c.analyzer_handles.clear();
                    c.analyzer_frame = None;
                    c.peak = None;
                    c.network = None;
                }
            }
        }

        // Open streams for desired configs that don't have one yet.
        for (id, enabled, backend, device_name, sr, bs, kinds) in &desired {
            if !*enabled {
                let mut state = self.shared.lock();
                if let Some(c) = state.iter_mut().find(|c| c.id == *id) {
                    c.status = ConnectionStatus::Disabled;
                    c.actual_sample_rate = 0;
                    c.actual_buffer_frames = 0;
                }
                continue;
            }
            if device_name.is_empty() {
                let mut state = self.shared.lock();
                if let Some(c) = state.iter_mut().find(|c| c.id == *id) {
                    c.status = ConnectionStatus::Disconnected;
                }
                continue;
            }
            let already_open = self.streams.iter().any(|s| s.input_id == *id);
            if already_open || only.is_some_and(|o| o != *backend) {
                continue;
            }
            let available_for_backend = cached.get(backend).cloned().unwrap_or_default();
            if !backend_for(*backend).has_device(device_name, &available_for_backend) {
                let mut state = self.shared.lock();
                if let Some(c) = state.iter_mut().find(|c| c.id == *id) {
                    c.status = ConnectionStatus::Waiting;
                }
                continue;
            }

            // One subscriber for the single worker thread.
            let (tx, rx) = mk_subscriber();

            let request = StreamRequest {
                sample_rate: *sr,
                buffer_size_frames: *bs,
            };
            let backend_impl = backend_for(*backend);
            match backend_impl.open_input(device_name, request, vec![tx]) {
                Ok(stream) => {
                    let actual_sr = stream.sample_rate;
                    let actual_bs = stream.observed_chunk_frames();

                    // One worker thread for this input — runs all analyzers
                    // in lockstep per chunk and emits a phase-aligned frame.
                    let worker = AnalyzerWorker::spawn(rx, actual_sr, kinds);
                    let handles = worker.handles.clone();
                    let frame = worker.frame.clone();
                    let peak = worker.peak.clone();
                    let link = stream.network().cloned();

                    self.streams.push(ActiveStream {
                        input_id: *id,
                        backend: *backend,
                        device_name: device_name.clone(),
                        requested_sample_rate: *sr,
                        buffer_size: *bs,
                        analyzer_kinds: kinds.clone(),
                        _stream: stream,
                        _worker: worker,
                    });

                    let mut state = self.shared.lock();
                    if let Some(c) = state.iter_mut().find(|c| c.id == *id) {
                        c.analyzer_handles = handles;
                        c.analyzer_frame = Some(frame);
                        c.peak = Some(peak);
                        // Nothing has arrived over the network yet.
                        c.status = if link.is_some() { ConnectionStatus::Waiting } else { ConnectionStatus::Connected };
                        c.network = link;
                        c.error = None;
                        c.actual_sample_rate = actual_sr;
                        c.actual_buffer_frames = actual_bs;
                    }
                }
                Err(e) => {
                    let mut state = self.shared.lock();
                    if let Some(c) = state.iter_mut().find(|c| c.id == *id) {
                        c.status = ConnectionStatus::Waiting;
                        // Network streams are retried every few seconds; say it once.
                        if c.error.as_ref() != Some(&e) {
                            eprintln!("[audio/{}] open '{}': {}", backend.label(), device_name, e);
                            c.error = Some(e);
                        }
                    }
                }
            }
        }
    }
}
