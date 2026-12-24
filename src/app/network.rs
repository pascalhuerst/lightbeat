//! The app's half of the network foundation (`net/`): answering what the
//! server threads ask of the UI thread, publishing who we are, applying what
//! was downloaded from another instance, and the View, Network window.
//!
//! The window is plain layouts only: panels inside an `egui::Window` collapse it.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use eframe::egui;
use egui_phosphor::regular as icon;

use crate::LightBeatApp;
use crate::app::files::{PendingAction, RemoteProject};
use crate::migrate;
use crate::net::bridge::UiRequest;
use crate::net::config::{DEFAULT_PORT, LinkedSetup};
use crate::net::layer::sender::{SenderState, Target};
use crate::net::peers::{self, Peer};
use crate::net::{Info, JobDone, JobKind, Wanted, ids};
use crate::project;
use crate::setup;
use crate::theme;
use crate::widgets::setup_ui;

/// How often the published info (setup hash, project name) is recomputed.
const INFO_EVERY: Duration = Duration::from_secs(1);
/// How often the Desk is described again while a browser looks at it. The
/// sessions read values on their own; this is only for pages, places and names.
const WEB_DESK_EVERY: Duration = Duration::from_millis(200);
/// How often the list of this computer's addresses is read.
const ADDRESSES_EVERY: Duration = Duration::from_secs(5);

struct PinPrompt {
    peer_id: String,
    kind: JobKind,
    text: String,
    /// The PIN is for "Send layers here" and not for a download.
    layers: bool,
}

/// UI state of the Network window and the cache behind the published info.
pub(crate) struct NetworkUi {
    pub open: bool,
    name_buf: String,
    port_buf: u16,
    manual: String,
    pin_prompt: Option<PinPrompt>,
    /// The peer this computer streams its Network stacks to, for this session.
    send_to: Option<String>,
    /// PINs of other instances, for this session only.
    pins: HashMap<String, String>,
    error: Option<String>,
    addresses: Vec<Ipv4Addr>,
    addresses_at: Option<Instant>,
    info: Info,
    info_at: Option<Instant>,
    setup_json: String,
    setup_hash: String,
    /// The status bar's "Update" was clicked for this instance.
    pub update_requested: Option<String>,
    /// When the Desk was last described for the web page.
    web_built_at: Option<Instant>,
}

impl NetworkUi {
    pub fn new(open: bool, name: String, port: u16) -> Self {
        Self {
            open,
            name_buf: name,
            port_buf: port,
            manual: String::new(),
            pin_prompt: None,
            send_to: None,
            pins: HashMap::new(),
            error: None,
            addresses: Vec::new(),
            addresses_at: None,
            info: Info::default(),
            info_at: None,
            setup_json: String::new(),
            setup_hash: String::new(),
            update_requested: None,
            web_built_at: None,
        }
    }
}

impl LightBeatApp {
    /// The name of the open project: its file, else where it came from.
    pub(crate) fn project_label(&self) -> String {
        self.window_title().trim_start_matches("LightBeat - ").to_string()
    }

    /// The setup as other instances get it. The hash in the info is of this
    /// very text.
    fn shared_setup_json(&self) -> String {
        serde_json::to_string(&self.current_setup().for_sharing()).unwrap_or_default()
    }

    /// Called once a frame from `update_frame`.
    pub(crate) fn update_network(&mut self, ctx: &egui::Context) {
        self.answer_network_requests();

        let info = self.network_info();
        let config = self.config.network.clone();
        let window_open = self.network_ui.open;
        self.net.sync(Wanted { config: &config, info, window_open });

        for done in self.net.take_done() {
            self.apply_download(ctx, done);
        }
        if let Some(id) = self.network_ui.update_requested.take() {
            self.network_ui.open = true;
            self.begin_download(JobKind::Setup, &id);
        }

        self.update_web_desk(ctx);
        self.update_layer_sender();
        self.show_network_window(ctx);

        // The lists and the results are polled, so a frame is needed now and
        // then even when nothing else moves.
        if self.network_ui.open || self.net.busy > 0 {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    /// Describe the Desk for the browsers, only while one is connected or on
    /// its way, and not more often than `WEB_DESK_EVERY`.
    fn update_web_desk(&mut self, ctx: &egui::Context) {
        if !self.net.web_wanted() {
            self.network_ui.web_built_at = None;
            return;
        }
        let now = Instant::now();
        if self.network_ui.web_built_at.is_none_or(|t| now.duration_since(t) >= WEB_DESK_EVERY) {
            let published = self.graph.web_desk(&self.config.network.name);
            self.net.web().publish(published);
            self.network_ui.web_built_at = Some(now);
        }
        ctx.request_repaint_after(WEB_DESK_EVERY);
    }

    /// Point the layer sender at the peer the user chose, with the PIN asked
    /// for it. A wrong PIN ends the sending and is forgotten.
    fn update_layer_sender(&mut self) {
        self.net.sender.set_identity(&self.config.network.name, &self.config.network.instance_id);
        if let SenderState::Failed { message, bad_pin: true } = self.net.sender.status().state {
            if let Some(id) = self.network_ui.send_to.take() {
                self.network_ui.pins.remove(&id);
            }
            self.network_ui.error = Some(message);
        }
        let target = self.network_ui.send_to.as_ref().and_then(|id| {
            let peer = self.net.peers.get(id)?;
            let pin = self.network_ui.pins.get(id)?;
            Some(Target {
                instance_id: peer.instance_id.clone(),
                name: peer.name.clone(),
                addresses: peer.addresses.clone(),
                port: peer.port,
                pin: pin.clone(),
            })
        });
        self.net.sender.set_target(target);
    }

    /// "Send layers here" was clicked for a peer.
    fn toggle_layers_to(&mut self, peer_id: &str) {
        if self.network_ui.send_to.as_deref() == Some(peer_id) {
            self.network_ui.send_to = None;
            return;
        }
        // The host knows this computer by its name and id, which exist
        // even when this computer shares nothing itself.
        if self.config.network.ensure_identity() {
            self.save_settings();
        }
        self.network_ui.error = None;
        if self.network_ui.pins.contains_key(peer_id) {
            self.network_ui.send_to = Some(peer_id.to_string());
        } else {
            self.network_ui.pin_prompt =
                Some(PinPrompt { peer_id: peer_id.to_string(), kind: JobKind::Setup, text: String::new(), layers: true });
        }
    }

    /// The warning of the window while layers are on their way: this
    /// computer's own outputs would send the same devices the host does.
    fn layers_warning(&self) -> Option<&'static str> {
        let live = !self.dmx_shared.lock().bypass && self.interface_manager.interfaces.iter().any(|i| i.enabled);
        (self.net.sender.is_sending() && live).then_some(
            "This computer's DMX outputs are on. Its other stacks (Output: Fixtures) send to the same devices as the host, and the two of you will fight over them. Switch Bypass on in the status bar, or turn the outputs off in Setup.",
        )
    }

    fn answer_network_requests(&mut self) {
        for pending in self.net.bridge().take_pending() {
            let reply = match pending.request {
                UiRequest::Setup => Ok(self.shared_setup_json()),
                UiRequest::Project => {
                    let mut file = project::save_graph(&self.graph);
                    file.view = Some(self.view_state());
                    serde_json::to_string(&file).map_err(|e| e.to_string())
                }
            };
            pending.answer(reply);
        }
    }

    /// What `/api/info` says. Only worked out while sharing, and at most once
    /// a second; the hash only when the serialized setup differs.
    fn network_info(&mut self) -> Info {
        if !self.config.network.enabled {
            return Info::default();
        }
        let now = Instant::now();
        if self.network_ui.info_at.is_some_and(|t| now.duration_since(t) < INFO_EVERY) {
            return self.network_ui.info.clone();
        }
        let json = self.shared_setup_json();
        if json != self.network_ui.setup_json {
            self.network_ui.setup_hash = ids::sha256_hex(&json);
            self.network_ui.setup_json = json;
        }
        let info = Info {
            version: crate::version::version().to_string(),
            project_schema: migrate::project::SCHEMA.current(),
            setup_schema: migrate::setup::SCHEMA.current(),
            project_name: self.project_label(),
            setup_hash: self.network_ui.setup_hash.clone(),
            ..Info::default()
        };
        self.network_ui.info = info.clone();
        self.network_ui.info_at = Some(now);
        info
    }

    /// Ask for the PIN if it is not known yet, else start the download.
    fn begin_download(&mut self, kind: JobKind, peer_id: &str) {
        self.network_ui.error = None;
        match self.network_ui.pins.get(peer_id).cloned() {
            Some(pin) => self.net.start_job(kind, peer_id, &pin),
            None => self.network_ui.pin_prompt = Some(PinPrompt { peer_id: peer_id.to_string(), kind, text: String::new(), layers: false }),
        }
    }

    fn apply_download(&mut self, ctx: &egui::Context, done: JobDone) {
        let JobDone { kind, peer_id, peer_name, peer_project, result, bad_pin } = done;
        if bad_pin {
            self.network_ui.pins.remove(&peer_id);
        }
        let body = match result {
            Ok(body) => body,
            Err(e) => {
                self.network_ui.error = Some(format!("{peer_name}: {e}"));
                return;
            }
        };
        match kind {
            JobKind::Setup => match migrate::setup::SCHEMA.parse::<setup::SetupFile>(&body) {
                Ok((imported, _)) => {
                    self.adopt_imported_setup(imported);
                    self.config.network.linked_setup =
                        Some(LinkedSetup { instance_id: peer_id, name: peer_name, setup_hash: ids::sha256_hex(&body) });
                    self.save_settings();
                }
                Err(e) => self.network_ui.error = Some(format!("{peer_name}: not a setup this build can read: {e}")),
            },
            JobKind::Project => match migrate::project::SCHEMA.parse::<project::ProjectFile>(&body) {
                Ok(_) => {
                    let project = if peer_project.is_empty() { "untitled".to_string() } else { peer_project };
                    let title = format!("{project} (from {peer_name})");
                    self.request_action(ctx, PendingAction::OpenRemote(RemoteProject { title, json: body }));
                }
                Err(e) => self.network_ui.error = Some(format!("{peer_name}: not a project this build can read: {e}")),
            },
        }
    }

    /// The instance this setup came from, when its setup is not the one we
    /// took any more: (instance id, name).
    pub(crate) fn linked_setup_update(&self) -> Option<(String, String)> {
        let linked = self.config.network.linked_setup.as_ref()?;
        let info = self.net.peers.get(&linked.instance_id)?.info.as_ref()?;
        peers::linked_setup_changed(linked, info).then(|| (linked.instance_id.clone(), linked.name.clone()))
    }

    fn show_network_window(&mut self, ctx: &egui::Context) {
        if !self.network_ui.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Network")
            .open(&mut open)
            .default_width(480.0)
            .show(ctx, |ui| self.network_contents(ui));
        self.network_ui.open = open;
    }

    fn network_contents(&mut self, ui: &mut egui::Ui) {
        self.share_section(ui);
        ui.separator();
        self.peers_section(ui);
        if let Some(error) = &self.network_ui.error {
            ui.add_space(4.0);
            ui.colored_label(theme::SEM_DANGER, error);
        }
    }

    fn share_section(&mut self, ui: &mut egui::Ui) {
        let mut enabled = self.config.network.enabled;
        let toggled = ui
            .checkbox(&mut enabled, "Share on the network")
            .on_hover_text("Lets other LightBeat instances on this network find this one and load its setup or project, with the PIN. Off until you switch it on.")
            .changed();
        if toggled {
            self.config.network.enabled = enabled;
            self.config.network.ensure_identity();
            self.save_settings();
        }
        ui.colored_label(
            theme::TEXT_DIM,
            "The PIN is the only protection, and the traffic is not encrypted. Meant for a trusted local network.",
        );

        let net_status = if let Some(error) = &self.net.server_error {
            (theme::SEM_DANGER, error.clone())
        } else if let Some(port) = self.net.listening_port() {
            (theme::SEM_SUCCESS, format!("Listening on port {port}"))
        } else if self.config.network.enabled {
            (theme::TEXT_DIM, "Starting...".to_string())
        } else {
            (theme::TEXT_DIM, "Off".to_string())
        };
        ui.colored_label(net_status.0, net_status.1);

        if !self.config.network.enabled {
            return;
        }

        let mut changed = false;
        egui::Grid::new("network_share").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Name");
            let name = ui.text_edit_singleline(&mut self.network_ui.name_buf);
            if name.lost_focus() {
                let trimmed = self.network_ui.name_buf.trim().to_string();
                if !trimmed.is_empty() && trimmed != self.config.network.name {
                    self.config.network.name = trimmed;
                    changed = true;
                }
                self.network_ui.name_buf = self.config.network.name.clone();
            }
            ui.end_row();

            ui.label("Port");
            let port = ui.add(egui::DragValue::new(&mut self.network_ui.port_buf).range(1024..=65535));
            if (port.drag_stopped() || port.lost_focus()) && self.network_ui.port_buf != self.config.network.port {
                self.config.network.port = self.network_ui.port_buf;
                changed = true;
            }
            ui.end_row();

            ui.label("PIN");
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&self.config.network.pin).monospace().strong());
                if ui.small_button("Regenerate").on_hover_text("A new PIN; the one in use stops working at once").clicked() {
                    self.config.network.pin = ids::new_pin();
                    changed = true;
                }
            });
            ui.end_row();
        });
        if changed {
            self.save_settings();
        }

        let now = Instant::now();
        if self.network_ui.addresses_at.is_none_or(|t| now.duration_since(t) >= ADDRESSES_EVERY) {
            self.network_ui.addresses = ids::local_ipv4s();
            self.network_ui.addresses_at = Some(now);
        }
        let port = self.net.listening_port().unwrap_or(self.config.network.port);
        ui.add_space(4.0);
        ui.colored_label(theme::TEXT_DIM, "Other computers can use:");
        if self.network_ui.addresses.is_empty() {
            setup_ui::empty_state(ui, "No network address found.");
        }
        for ip in &self.network_ui.addresses {
            let address = format!("http://{ip}:{port}");
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&address).monospace());
                if ui.small_button(icon::COPY).on_hover_text("Copy").clicked() {
                    ui.ctx().copy_text(address);
                }
            });
        }
        if !self.network_ui.addresses.is_empty() {
            ui.add_space(4.0);
            ui.colored_label(theme::TEXT_DIM, "Desk in a browser (same PIN; play only):");
            for ip in &self.network_ui.addresses {
                let address = format!("http://{ip}:{port}/");
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&address).monospace());
                    if ui.small_button(icon::COPY).on_hover_text("Copy").clicked() {
                        ui.ctx().copy_text(address);
                    }
                });
            }
            let browsers = self.net.web().connected(Instant::now());
            let (color, text) = match browsers {
                0 => (theme::TEXT_DIM, "No browser connected".to_string()),
                1 => (theme::SEM_SUCCESS, "1 browser connected".to_string()),
                n => (theme::SEM_SUCCESS, format!("{n} browsers connected")),
            };
            ui.colored_label(color, text);
        }
        self.guests_section(ui);
    }

    /// Who streams layers here, with the names and rates a Remote Layer can pick.
    fn guests_section(&self, ui: &mut egui::Ui) {
        let guests = self.net.layers().guests(Instant::now());
        if guests.is_empty() {
            ui.colored_label(theme::TEXT_DIM, "No layers coming in");
            return;
        }
        ui.add_space(4.0);
        ui.colored_label(theme::TEXT_DIM, "Layers coming in (shown by a Remote Layer):");
        for guest in &guests {
            if guest.layers.is_empty() {
                ui.colored_label(theme::TEXT_DIM, format!("{}: connected, no layer yet", guest.name));
            }
            for layer in &guest.layers {
                let color = if layer.live { theme::SEM_SUCCESS } else { theme::TEXT_DIM };
                ui.colored_label(color, format!("{} / {}: {} px, {:.0} per second", guest.name, layer.name, layer.pixels, layer.per_second));
            }
        }
    }

    fn peers_section(&mut self, ui: &mut egui::Ui) {
        setup_ui::section(ui, "On this network");
        if let Some(error) = self.net.discovery_error() {
            ui.colored_label(theme::SEM_WARNING, error);
        }

        let peers: Vec<Peer> = self.net.peers.peers.clone();
        let mut action: Option<(JobKind, String)> = None;
        let mut layers_toggle: Option<String> = None;
        if peers.is_empty() {
            setup_ui::empty_state(ui, "No other LightBeat found yet.");
        }
        for peer in &peers {
            ui.add_space(2.0);
            self.peer_row(ui, peer, &mut action, &mut layers_toggle);
        }
        if let Some((kind, id)) = action {
            self.begin_download(kind, &id);
        }
        if let Some(id) = layers_toggle {
            self.toggle_layers_to(&id);
        }
        if let Some(warning) = self.layers_warning() {
            ui.add_space(4.0);
            ui.colored_label(theme::SEM_WARNING, warning);
        }
        self.pin_prompt_row(ui);

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Connect to address");
            let field = ui
                .add(egui::TextEdit::singleline(&mut self.network_ui.manual).hint_text("192.168.1.20:7700").desired_width(160.0));
            let go = ui.add_enabled(self.net.busy == 0, egui::Button::new("Connect")).clicked();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (go || enter) && !self.network_ui.manual.trim().is_empty() {
                let text = self.network_ui.manual.trim().to_string();
                self.net.add_manual(&text);
            }
        });
        if let Some(error) = &self.net.manual_error {
            ui.colored_label(theme::SEM_DANGER, error);
        }
        ui.colored_label(theme::TEXT_DIM, format!("For networks that block discovery. The default port is {DEFAULT_PORT}."));

        self.linked_row(ui);
    }

    fn peer_row(&self, ui: &mut egui::Ui, peer: &Peer, action: &mut Option<(JobKind, String)>, layers_toggle: &mut Option<String>) {
        let project_schema = migrate::project::SCHEMA.current();
        let setup_schema = migrate::setup::SCHEMA.current();
        let fits = peer.info.as_ref().is_none_or(|i| peers::versions_fit(i, project_schema, setup_schema));
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&peer.name).strong());
            if !peer.version.is_empty() {
                ui.colored_label(theme::TEXT_DIM, format!("v{}", peer.version));
            }
            if !fits {
                ui.colored_label(theme::SEM_WARNING, "newer file format")
                    .on_hover_text("This instance is newer than this one; what it sends may be refused. Update LightBeat.");
            }
        });
        let address = peer.addresses.first().map(|ip| format!("{ip}:{}", peer.port)).unwrap_or_default();
        let project = match (&peer.info, &peer.info_error) {
            (Some(info), _) => format!("Project: {}", info.project_name),
            (None, Some(error)) => error.clone(),
            (None, None) => "Asking...".to_string(),
        };
        ui.colored_label(theme::TEXT_DIM, format!("{address}   {project}"));
        ui.horizontal(|ui| {
            if ui.button("Load setup").on_hover_text("Replace this computer's setup with theirs (like Import Setup; Undo brings yours back)").clicked() {
                *action = Some((JobKind::Setup, peer.instance_id.clone()));
            }
            if ui.button("Open project").on_hover_text("Open their project here as an untitled project").clicked() {
                *action = Some((JobKind::Project, peer.instance_id.clone()));
            }
            let mut sending = self.network_ui.send_to.as_deref() == Some(peer.instance_id.as_str());
            if ui
                .checkbox(&mut sending, "Send layers here")
                .on_hover_text("Stream the image of every root Effect Stack whose Output is Network to this computer, where a Remote Layer shows it")
                .clicked()
            {
                *layers_toggle = Some(peer.instance_id.clone());
            }
        });
        if self.network_ui.send_to.as_deref() == Some(peer.instance_id.as_str()) {
            let (color, text) = match self.net.sender.status().state {
                SenderState::Idle | SenderState::Connecting => (theme::TEXT_DIM, "Connecting...".to_string()),
                SenderState::Sending { layers: 0 } => {
                    (theme::TEXT_DIM, "Connected. No stack has Output: Network yet.".to_string())
                }
                SenderState::Sending { layers } => {
                    let word = if layers == 1 { "layer" } else { "layers" };
                    (theme::SEM_SUCCESS, format!("Sending {layers} {word} to {}", peer.name))
                }
                SenderState::Failed { message, .. } => (theme::SEM_DANGER, format!("{message} Trying again."))
            };
            ui.colored_label(color, text);
        }
    }

    fn pin_prompt_row(&mut self, ui: &mut egui::Ui) {
        let Some(mut prompt) = self.network_ui.pin_prompt.take() else { return };
        let name = self.net.peers.get(&prompt.peer_id).map(|p| p.name.clone());
        let Some(name) = name else { return };
        let mut keep = true;
        let mut go = false;
        ui.horizontal(|ui| {
            ui.label(format!("PIN of {name}"));
            let field = ui.add(egui::TextEdit::singleline(&mut prompt.text).desired_width(70.0).char_limit(6));
            field.request_focus();
            let valid = ids::is_valid_pin(&prompt.text);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.add_enabled(valid, egui::Button::new("OK")).clicked() || enter) && valid {
                go = true;
            }
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
        if go {
            self.network_ui.pins.insert(prompt.peer_id.clone(), prompt.text.clone());
            if prompt.layers {
                self.network_ui.send_to = Some(prompt.peer_id.clone());
            } else {
                self.net.start_job(prompt.kind, &prompt.peer_id, &prompt.text);
            }
        } else if keep {
            self.network_ui.pin_prompt = Some(prompt);
        }
    }

    fn linked_row(&mut self, ui: &mut egui::Ui) {
        let Some(linked) = self.config.network.linked_setup.clone() else { return };
        ui.separator();
        let changed = self.linked_setup_update().is_some();
        let mut forget = false;
        let mut update = false;
        ui.horizontal(|ui| {
            ui.label(format!("This setup was loaded from {}.", linked.name));
            if changed {
                ui.colored_label(theme::SEM_WARNING, "It has changed since.");
                update = ui.button("Update").on_hover_text("Load their setup again").clicked();
            }
            forget = ui.small_button("Forget").on_hover_text("Stop watching that instance").clicked();
        });
        if update {
            self.begin_download(JobKind::Setup, &linked.instance_id);
        }
        if forget {
            self.config.network.linked_setup = None;
            self.save_settings();
        }
    }
}
