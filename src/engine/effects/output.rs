//! Output: where one stack's (or effect's) picture leaves the graph. It
//! composes nothing. It owns the layout the picture is drawn on, and says how
//! the picture is delivered: to which fixtures and how it meets the other
//! outputs on them, or to another LightBeat.

use std::any::Any;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::color::BlendMode;
use crate::dmx_io::SharedObjectStore;
use crate::engine::param_spec::FloatParam;
use crate::engine::types::*;

use super::hub::OutputEntry;
use super::{EffectHub, Geometry, RenderGate, TargetSpec};

/// The level every white LED of a fixture in "Separate level" mode gets.
const WHITE: FloatParam = FloatParam::new("White", 0.0, 1.0, 0.01, "").clamped();

/// What an output delivers to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputTarget {
    /// The members of the picked groups.
    #[default]
    Groups,
    /// Fixtures picked one by one.
    Fixtures,
    /// Another LightBeat, which shows it as a layer (`net::layer`). The groups
    /// only give the picture its shape; the fixtures here are left alone.
    Network,
}

/// How an output lies on what the outputs below it put on a fixture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    #[default]
    Override,
    Htp,
    Add,
}

impl OutputMode {
    pub fn blend(self) -> BlendMode {
        match self {
            OutputMode::Override => BlendMode::Override,
            OutputMode::Htp => BlendMode::Max,
            OutputMode::Add => BlendMode::Add,
        }
    }
}

/// Everything the UI sets on an output.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputNodeConfig {
    /// The name stacks and effects send to.
    pub name: String,
    pub target: OutputTarget,
    pub group_ids: Vec<u32>,
    pub group_names: Vec<String>,
    /// The fixtures of the `Fixtures` target.
    pub fixture_ids: Vec<u32>,
    /// The layout made from the groups or fixtures, worked out by the UI.
    pub targets: Vec<TargetSpec>,
    /// Higher lies on top.
    pub priority: i32,
    pub mode: OutputMode,
    /// The nodes sent here, lowest id first, as the graph found them. Only the
    /// first is shown: an output has one source.
    pub senders: Vec<u64>,
}

pub struct OutputProcessNode {
    id: NodeId,
    hub: EffectHub,
    store: SharedObjectStore,
    config: OutputNodeConfig,
    inputs: Vec<PortDef>,
    amount: f32,
    amount_wired: bool,
    white: f32,
    /// The senders last judged as wanted or not, so that the ones that left
    /// can be forgotten.
    judged: Vec<u64>,
    gate: RenderGate,
    geometry: Option<Arc<Geometry>>,
    /// Name under which the geometry is currently published.
    published_name: String,
}

impl OutputProcessNode {
    pub fn new(id: NodeId, hub: EffectHub, store: SharedObjectStore) -> Self {
        Self {
            id,
            hub,
            store,
            config: OutputNodeConfig::default(),
            inputs: Self::ports(),
            amount: 1.0,
            amount_wired: false,
            white: 0.0,
            judged: Vec::new(),
            gate: RenderGate::new(),
            geometry: None,
            published_name: String::new(),
        }
    }

    pub fn ports() -> Vec<PortDef> {
        vec![PortDef::new("amount", PortType::Untyped)]
    }

    /// Tell the senders whether anything shows them: only the first does, and
    /// only while `shown`.
    fn judge(&mut self, shown: bool) {
        let mut hub = self.hub.lock();
        for (i, id) in self.config.senders.iter().enumerate() {
            let dimmed = hub.stacks.get(id).is_some_and(|s| s.amount <= 0.0);
            hub.judge(self.id.0, *id, i == 0 && shown && !dimmed);
        }
        for id in self.judged.iter().filter(|id| !self.config.senders.contains(id)) {
            hub.withdraw_verdict(self.id.0, *id);
        }
        self.judged.clone_from(&self.config.senders);
    }

    /// Take the picture and the layout out of the hub.
    fn withdraw(&mut self) {
        let mut hub = self.hub.lock();
        hub.outputs.remove(&self.id.0);
        if !self.published_name.is_empty() {
            hub.geometry.remove(&self.published_name);
        }
        self.published_name.clear();
        self.geometry = None;
    }
}

impl Drop for OutputProcessNode {
    fn drop(&mut self) {
        self.withdraw();
        let mut hub = self.hub.lock();
        for id in &self.judged {
            hub.withdraw_verdict(self.id.0, *id);
        }
    }
}

impl ProcessNode for OutputProcessNode {
    fn max_lanes(&self) -> usize { 1 }

    fn node_id(&self) -> NodeId { self.id }
    fn type_name(&self) -> &'static str { "Output" }
    fn inputs(&self) -> &[PortDef] { &self.inputs }
    fn outputs(&self) -> &[PortDef] { &[] }

    fn params(&self) -> Vec<ParamDef> { vec![WHITE.def(self.white)] }

    fn set_param(&mut self, index: usize, value: ParamValue) {
        if index == 0 {
            self.white = WHITE.apply(&value);
        }
    }

    fn write_input(&mut self, channel: usize, value: f32) {
        if channel == 0 {
            self.amount = value.clamp(0.0, 1.0);
        }
    }

    fn read_input(&self, channel: usize) -> f32 {
        if channel == 0 { self.amount } else { 0.0 }
    }

    fn set_input_connections(&mut self, connected: &[bool]) {
        self.amount_wired = connected.first().copied().unwrap_or(false);
    }

    fn process(&mut self) {
        if !self.gate.due() {
            return;
        }
        if self.config.name.is_empty() || self.config.targets.is_empty() {
            self.withdraw();
            self.judge(false);
            return;
        }
        // Pixel counts change when a fixture is edited, so look them up each frame.
        let resolved = Geometry::resolve(&self.config.targets, &self.store.lock());
        let same = self.geometry.as_deref() == Some(&resolved);
        let geometry = match &self.geometry {
            Some(g) if same => g.clone(),
            _ => Arc::new(resolved),
        };
        let mut hub = self.hub.lock();
        // Missing also when another node of this name took its entry with it.
        if !same || self.published_name != self.config.name || !hub.geometry.contains_key(&self.config.name) {
            if !self.published_name.is_empty() && self.published_name != self.config.name {
                hub.geometry.remove(&self.published_name);
            }
            hub.geometry.insert(self.config.name.clone(), geometry.clone());
            self.published_name.clone_from(&self.config.name);
            self.geometry = Some(geometry.clone());
        }
        drop(hub);

        let amount = if self.amount_wired { self.amount } else { 1.0 };
        self.judge(amount > 0.0);
        self.hub.lock().outputs.insert(
            self.id.0,
            OutputEntry {
                name: self.config.name.clone(),
                source: self.config.senders.first().copied(),
                amount,
                white: self.white,
                network: self.config.target == OutputTarget::Network,
                mode: self.config.mode,
                priority: self.config.priority,
                geometry,
                refreshed: std::time::Instant::now(),
            },
        );
    }

    fn save_data(&self) -> Option<serde_json::Value> {
        serde_json::to_value(&self.config).ok()
    }

    fn load_data(&mut self, data: &serde_json::Value) {
        if let Ok(config) = serde_json::from_value::<OutputNodeConfig>(data.clone()) {
            self.config = config;
        }
    }

    fn as_any(&self) -> &dyn Any { self }
    fn as_any_mut(&mut self) -> Option<&mut dyn Any> { Some(self) }
}
