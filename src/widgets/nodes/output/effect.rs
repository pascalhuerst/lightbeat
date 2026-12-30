//! The widget every effect node shares.
//!
//! An effect's ports and parameters come from its engine side (`EffectKind`),
//! so one widget serves Fill, Wave Loop, Ripple Burst and whatever comes
//! next. What it adds is the link to a stack: picked in the inspector, shown
//! by the node's colour, and highlighted together with the stack.

use std::sync::Arc;
use parking_lot::Mutex;

use egui::{self, Color32, Sense, Ui, Vec2};

use crate::engine::effects::bar::Bar;
use crate::engine::effects::chase::Chase;
use crate::engine::effects::comet::Comet;
use crate::engine::effects::direction;
use crate::engine::effects::fill::Fill;
use crate::engine::effects::flash::Flash;
use crate::engine::effects::node::{EffectDisplay, EffectKind, EffectStatus};
use crate::engine::effects::ripple::Ripple;
use crate::engine::effects::spark::SparkBurst;
use crate::engine::effects::wave::Wave;
use crate::engine::types::*;
use crate::net::layer::hub::LayerHub;
use crate::theme;
use crate::widgets::nodes::node::{Detail, LinkJump, LinkedNode, NodeWidget, node_identity};
use crate::widgets::nodes::types::UiPortDef;

/// The stacks in the graph and which stack each is sent to, kept up to date
/// by the graph.
#[derive(Debug, Default, Clone)]
pub struct StackRegistry {
    pub names: Vec<String>,
    /// Stack name to the name of the stack it is sent to.
    pub parent_of: std::collections::HashMap<String, String>,
}

impl StackRegistry {
    /// Every stack that is sent to `name`, directly or through others.
    pub fn descendants_of(&self, name: &str) -> std::collections::HashSet<String> {
        let mut found = std::collections::HashSet::new();
        let mut frontier = vec![name.to_string()];
        while let Some(current) = frontier.pop() {
            for (child, parent) in &self.parent_of {
                if *parent == current && found.insert(child.clone()) {
                    frontier.push(child.clone());
                }
            }
        }
        found
    }

    /// Every stack in tree order, roots first and each followed by what is
    /// sent to it, with its depth. Stacks in a loop (the graph breaks those)
    /// are left out rather than followed forever.
    pub fn tree(&self) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let is_root = |n: &String| self.parent_of.get(n).is_none_or(|p| p.is_empty() || !self.names.contains(p));
        let mut stack: Vec<(usize, &String)> = self.names.iter().filter(|n| is_root(n)).rev().map(|n| (0, n)).collect();
        while let Some((depth, name)) = stack.pop() {
            if out.len() > self.names.len() {
                break;
            }
            out.push((depth, name.clone()));
            for child in self.names.iter().filter(|c| self.parent_of.get(*c) == Some(name)).rev() {
                stack.push((depth + 1, child));
            }
        }
        out
    }

    /// The stacks `name` may be sent to: not itself, and not one that is
    /// (even indirectly) sent to it, which would make a loop.
    pub fn parents_for(&self, name: &str) -> Vec<String> {
        let below = self.descendants_of(name);
        self.names.iter().filter(|n| n.as_str() != name && !below.contains(*n)).cloned().collect()
    }
}

pub type SharedStackNames = Arc<Mutex<StackRegistry>>;

pub fn new_shared_stack_names() -> SharedStackNames {
    Arc::new(Mutex::new(StackRegistry::default()))
}

/// What differs between effects.
#[derive(Clone, Copy)]
pub struct EffectSpec {
    pub type_name: &'static str,
    /// "Loop" follows a phase, "Burst" is spawned by a trigger.
    pub kind: &'static str,
    pub description: &'static str,
    pub inputs: fn() -> Vec<PortDef>,
}

pub const FILL: EffectSpec = EffectSpec {
    type_name: "Fill",
    kind: "Loop",
    description: "A solid colour, or a gradient across the group. A base for other layers.",
    inputs: || Fill::default().inputs(),
};

pub const BAR_LOOP: EffectSpec = EffectSpec {
    type_name: "Bar",
    kind: "Loop",
    description: "A bar of light at a position on the group. Position, width and softness can be promoted to inputs, for example to follow an LFO or a fader.",
    inputs: || Bar::default().inputs(),
};

pub const WAVE_LOOP: EffectSpec = EffectSpec {
    type_name: "Wave Loop",
    kind: "Loop",
    description: "A wave that travels across the group in time with the phase it is given, for example the beat clock's bar phase.",
    inputs: || Wave::default().inputs(),
};

pub const RIPPLE_BURST: EffectSpec = EffectSpec {
    type_name: "Ripple Burst",
    kind: "Burst",
    description: "A ring of light that spreads from a point each time it is triggered.",
    inputs: || Ripple::default().inputs(),
};

pub const SPARK_BURST: EffectSpec = EffectSpec {
    type_name: "Spark Burst",
    kind: "Burst",
    description: "Sparks thrown from a point each time it is triggered. They fly off at random speeds, slow down, flicker and burn out; the gradient runs from their birth to their death.",
    inputs: || SparkBurst::default().inputs(),
};

pub const COMET_BURST: EffectSpec = EffectSpec {
    type_name: "Comet Burst",
    kind: "Burst",
    description: "A head of light that crosses the group once each time it is triggered, with a tail fading out behind it. The gradient runs from the head to the end of the tail.",
    inputs: || Comet::default().inputs(),
};

pub const FLASH_BURST: EffectSpec = EffectSpec {
    type_name: "Flash Burst",
    kind: "Burst",
    description: "Lights the whole group each time it is triggered and lets it fade out. A new trigger starts again at full.",
    inputs: || Flash::default().inputs(),
};

pub const CHASE_LOOP: EffectSpec = EffectSpec {
    type_name: "Chase Loop",
    kind: "Loop",
    description: "Evenly spaced segments of light that move one spacing for every cycle of the phase they are given, for example the beat clock's beat phase.",
    inputs: || Chase::default().inputs(),
};

pub const REMOTE_LAYER: EffectSpec = EffectSpec {
    type_name: "Remote Layer",
    kind: "Remote",
    description: "The image another LightBeat on the network sends from one of its Effect Stacks, as a layer of a stack here. Both computers need the same setup and groups.",
    inputs: Vec::new,
};

/// Where a Remote Layer takes its picture from, by name.
#[derive(Clone, Default, PartialEq)]
struct RemoteSource {
    guest: String,
    layer: String,
}

pub struct EffectWidget {
    id: NodeId,
    shared: SharedState,
    spec: EffectSpec,
    names: SharedStackNames,
    stack: String,
    /// The user's name for this effect, shown as its title and in its
    /// stack's list; empty means the type name stands.
    name: String,
    links: LinkJump,
    /// What guests send, for a Remote Layer; None for every other effect.
    layers: Option<Arc<LayerHub>>,
    source: RemoteSource,
}

impl EffectWidget {
    pub fn new(id: NodeId, shared: SharedState, spec: EffectSpec, names: SharedStackNames) -> Self {
        Self {
            id,
            shared,
            spec,
            names,
            stack: String::new(),
            name: String::new(),
            links: LinkJump::default(),
            layers: None,
            source: RemoteSource::default(),
        }
    }

    /// Make this a Remote Layer's widget: its inspector picks from what
    /// the guests in `layers` send.
    pub fn with_layers(mut self, layers: Arc<LayerHub>) -> Self {
        self.layers = Some(layers);
        self
    }

    #[cfg(test)]
    pub fn stack(&self) -> &str {
        &self.stack
    }

    pub fn set_stack(&mut self, name: &str) {
        self.stack = name.to_string();
        self.push_config();
    }

    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
        self.push_config();
    }

    fn push_config(&self) {
        let mut config = serde_json::json!({ "stack": self.stack, "name": self.name });
        if self.layers.is_some() {
            config["guest"] = self.source.guest.clone().into();
            config["layer"] = self.source.layer.clone().into();
        }
        self.shared.lock().pending_config = Some(config);
    }

    fn set_source(&mut self, guest: &str, layer: &str) {
        self.source = RemoteSource { guest: guest.to_string(), layer: layer.to_string() };
        self.push_config();
    }

    fn display(&self) -> Option<(bool, f32, Option<EffectStatus>)> {
        let shared = self.shared.lock();
        shared
            .display
            .as_ref()
            .and_then(|d| d.downcast_ref::<EffectDisplay>())
            .map(|d| (d.linked, d.level, d.status.clone()))
    }

    /// The guest and layer pickers of a Remote Layer.
    fn show_source(&mut self, ui: &mut Ui, layers: &LayerHub, status: Option<&EffectStatus>) {
        let guests = layers.guests(std::time::Instant::now());
        let mut picked: Option<(String, String)> = None;
        ui.horizontal(|ui| {
            ui.label("Guest");
            let current = if self.source.guest.is_empty() { "(none)".to_string() } else { self.source.guest.clone() };
            egui::ComboBox::from_id_salt(("remote_guest", self.id.0)).selected_text(current).show_ui(ui, |ui| {
                for g in &guests {
                    if ui.selectable_label(self.source.guest == g.name, &g.name).clicked() {
                        // A new guest has other layer names.
                        picked = Some((g.name.clone(), String::new()));
                    }
                }
                if !self.source.guest.is_empty() && !guests.iter().any(|g| g.name == self.source.guest) {
                    ui.colored_label(theme::TEXT_DIM, format!("{} (not connected)", self.source.guest));
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label("Layer");
            let current = if self.source.layer.is_empty() { "(none)".to_string() } else { self.source.layer.clone() };
            egui::ComboBox::from_id_salt(("remote_layer", self.id.0)).selected_text(current).show_ui(ui, |ui| {
                let sent: Vec<&str> =
                    guests.iter().filter(|g| g.name == self.source.guest).flat_map(|g| g.layers.iter().map(|l| l.name.as_str())).collect();
                for name in &sent {
                    if ui.selectable_label(self.source.layer == *name, *name).clicked() {
                        picked = Some((self.source.guest.clone(), name.to_string()));
                    }
                }
                if !self.source.layer.is_empty() && !sent.contains(&self.source.layer.as_str()) {
                    ui.colored_label(theme::TEXT_DIM, format!("{} (not connected)", self.source.layer));
                }
            });
        });
        if let Some(status) = status {
            ui.colored_label(if status.warning { theme::SEM_WARNING } else { theme::TEXT_DIM }, &status.text);
        }
        ui.colored_label(
            theme::TEXT_DIM,
            "The guest sets one of its root Effect Stacks to Output: Network and sends layers to this computer from View, Network.",
        );
        if let Some((guest, layer)) = picked {
            self.set_source(&guest, &layer);
        }
    }
}

impl NodeWidget for EffectWidget {
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, crate::engine::types::ParamValue)]) {
        let text = |key: &str| data.and_then(|d| d.get(key)).and_then(|v| v.as_str()).map(str::to_string);
        if let Some(name) = text("name") {
            self.name = name;
        }
        if self.layers.is_some() {
            self.source = RemoteSource { guest: text("guest").unwrap_or_default(), layer: text("layer").unwrap_or_default() };
        }
        if let Some(stack) = text("stack") {
            self.set_stack(&stack);
        }
    }

    fn title(&self) -> &str { &self.name }

    node_identity!(by |w| w.spec.type_name);
    fn description(&self) -> &'static str { self.spec.description }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        (self.spec.inputs)().iter().map(UiPortDef::from_def).collect()
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> { vec![] }

    fn min_width(&self) -> f32 { 150.0 }

    /// The angle only counts for the direction "Angle".
    fn hidden_param_indices(&self) -> Vec<usize> {
        let shared = self.shared.lock();
        let by_angle = shared.current_params.iter().any(|p| {
            matches!(p, ParamDef::Choice { name, value, options } if name == "Direction" && options.get(*value).is_some_and(|o| o == direction::DIRECTIONS[direction::ANGLE]))
        });
        if by_angle {
            return Vec::new();
        }
        shared.current_params.iter().position(|p| p.name() == direction::ANGLE_PARAM).into_iter().collect()
    }
    // A Remote Layer has a second line for what it is waiting for or
    // complaining about.
    fn min_content_height(&self) -> f32 { if self.layers.is_some() { 42.0 } else { 24.0 } }

    fn accent_color(&self) -> Option<Color32> {
        (!self.stack.is_empty()).then(|| theme::link_color(&self.stack))
    }
    fn link_key(&self) -> Option<String> {
        (!self.stack.is_empty()).then(|| format!("stack:{}", self.stack))
    }
    fn linked_stack(&self) -> Option<String> {
        (!self.stack.is_empty()).then(|| self.stack.clone())
    }
    fn effect_kind(&self) -> &'static str { self.spec.kind }
    fn set_link_peers(&mut self, peers: Vec<LinkedNode>) { self.links.set_peers(peers); }
    fn take_jump(&mut self) -> Option<NodeId> { self.links.take() }
    fn rename_linked_stack(&mut self, from: &str, to: &str) {
        if self.stack == from {
            self.set_stack(to);
        }
    }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        let detail = Detail::of(zoom);
        let (linked, level, status) = self.display().unwrap_or((false, 0.0, None));
        ui.horizontal(|ui| {
            // A named effect shows its type as text below, which leaves no room for the icon.
            if detail >= Detail::Reduced && (self.name.is_empty() || detail != Detail::Full) {
                let icon = match self.spec.kind {
                    "Burst" => egui_phosphor::regular::LIGHTNING,
                    "Remote" => egui_phosphor::regular::BROADCAST,
                    _ => egui_phosphor::regular::WAVE_SINE,
                };
                ui.colored_label(theme::TEXT_DIM, icon);
            }
            if detail == Detail::Full {
                // The title shows the name, so the type moves in here.
                if !self.name.is_empty() {
                    ui.colored_label(theme::TEXT_DIM, self.spec.type_name);
                }
                if self.stack.is_empty() {
                    ui.colored_label(theme::SEM_WARNING, "no stack");
                } else if !linked {
                    ui.colored_label(theme::SEM_WARNING, format!("{} (not found)", self.stack));
                } else {
                    ui.colored_label(theme::TEXT, &self.stack);
                }
            }
            // The activity bar is what reads from afar.
            let (r, p) = ui.allocate_painter(Vec2::new(18.0, 8.0) * zoom, Sense::hover());
            p.rect_filled(r.rect, zoom, theme::BG_DEEP);
            let mut bar = r.rect;
            bar.set_width(r.rect.width() * level.clamp(0.0, 1.0));
            p.rect_filled(bar, zoom, theme::SEM_SUCCESS);
        });
        if self.layers.is_some() && detail == Detail::Full {
            match &status {
                Some(s) => ui.colored_label(if s.warning { theme::SEM_WARNING } else { theme::TEXT_DIM }, &s.text),
                None => ui.colored_label(theme::TEXT_DIM, "waiting"),
            };
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Name");
            let mut name = self.name.clone();
            // The id `node::name_edit` uses, for the reason given there; built
            // by hand for the hint text.
            let field = egui::TextEdit::singleline(&mut name)
                .id(egui::Id::new(("node_name", self.id.0)))
                .hint_text(self.spec.type_name)
                .desired_width(140.0);
            if ui.add(field).on_hover_text("Shown on the node and in its stack's list").changed() {
                self.set_name(&name);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Stack");
            let names = self.names.lock().names.clone();
            let current = if self.stack.is_empty() { "(none)".to_string() } else { self.stack.clone() };
            let mut picked: Option<String> = None;
            egui::ComboBox::from_id_salt(("effect_stack_pick", self.id.0))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.stack.is_empty(), "(none)").clicked() {
                        picked = Some(String::new());
                    }
                    for name in &names {
                        if ui.selectable_label(&self.stack == name, name).clicked() {
                            picked = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = picked {
                self.set_stack(&name);
            }
        });
        if let Some(layers) = self.layers.clone() {
            let status = self.display().and_then(|d| d.2);
            self.show_source(ui, &layers, status.as_ref());
        }
        if !self.stack.is_empty() {
            ui.colored_label(theme::TEXT_DIM, "Blend, opacity, order, mute and solo are set in the stack.");
        }
        self.links.show(ui, "Go to stack");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_stack_tree_lists_roots_first_with_what_is_sent_to_each() {
        let mut reg = StackRegistry {
            names: ["Main", "Scenes", "Pulse", "Solo"].iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        reg.parent_of.insert("Scenes".into(), "Main".into());
        reg.parent_of.insert("Pulse".into(), "Scenes".into());
        let tree = reg.tree();
        let tree: Vec<(usize, &str)> = tree.iter().map(|(d, n)| (*d, n.as_str())).collect();
        assert_eq!(tree, vec![(0, "Main"), (1, "Scenes"), (2, "Pulse"), (0, "Solo")]);
    }

    use super::*;

    fn ripple() -> EffectWidget {
        EffectWidget::new(NodeId(3), new_shared_state(48, 0), RIPPLE_BURST, new_shared_stack_names())
    }

    #[test]
    fn the_angle_shows_only_for_the_direction_that_reads_it() {
        let w = EffectWidget::new(NodeId(4), new_shared_state(48, 0), WAVE_LOOP, new_shared_stack_names());
        let mut wave = Wave::default();
        w.shared.lock().current_params = wave.params();
        assert_eq!(w.hidden_param_indices(), [4]);
        wave.set_param(2, ParamValue::Choice(direction::ANGLE));
        w.shared.lock().current_params = wave.params();
        assert!(w.hidden_param_indices().is_empty());
        assert!(ripple().hidden_param_indices().is_empty(), "an effect without a direction hides nothing");
    }

    #[test]
    fn ports_come_from_the_engine_side_effect() {
        let w = ripple();
        let names: Vec<String> = w.ui_inputs().into_iter().map(|p| p.def.name).collect();
        assert_eq!(names, ["trigger", "gradient"]);
        let channels = total_channels(&w.ui_inputs().iter().map(|p| p.def.clone()).collect::<Vec<_>>());
        assert!(channels <= 48, "the shared state is big enough ({channels} channels)");
    }

    #[test]
    fn linking_sets_the_link_key_and_tells_the_engine() {
        let mut w = ripple();
        assert_eq!(w.link_key(), None);
        w.set_stack("Shelf");
        assert_eq!(w.link_key().as_deref(), Some("stack:Shelf"));
        assert_eq!(w.linked_stack().as_deref(), Some("Shelf"));
        let sent = w.shared.lock().pending_config.take().unwrap();
        assert_eq!(sent["stack"], "Shelf");
    }

    #[test]
    fn a_name_is_the_title_and_survives_saving() {
        let mut w = ripple();
        assert_eq!(w.display_title(), "Ripple Burst");
        w.set_name("Kick ring");
        assert_eq!(w.display_title(), "Kick ring");
        let sent = w.shared.lock().pending_config.clone().unwrap();
        assert_eq!(sent, serde_json::json!({ "stack": "", "name": "Kick ring" }));

        let mut loaded = ripple();
        loaded.restore_from_save(Some(&serde_json::json!({ "stack": "Main", "name": "Kick ring" })), &[]);
        assert_eq!((loaded.display_title(), loaded.stack()), ("Kick ring", "Main"));
        // A project from before effects had names.
        let mut old = ripple();
        old.restore_from_save(Some(&serde_json::json!({ "stack": "Main" })), &[]);
        assert_eq!(old.display_title(), "Ripple Burst");
    }

    #[test]
    fn a_renamed_stack_takes_its_effects_along() {
        let mut w = ripple();
        w.set_stack("Old");
        w.rename_linked_stack("Other", "X");
        assert_eq!(w.stack(), "Old");
        w.rename_linked_stack("Old", "New");
        assert_eq!(w.stack(), "New");
    }

    #[test]
    fn every_effect_spec_matches_its_engine_node() {
        use crate::engine::effects::node::EffectKind;
        assert_eq!(FILL.type_name, Fill::default().type_name());
        assert_eq!(WAVE_LOOP.type_name, Wave::default().type_name());
        assert_eq!(BAR_LOOP.type_name, Bar::default().type_name());
        assert_eq!(RIPPLE_BURST.type_name, Ripple::default().type_name());
        assert_eq!(COMET_BURST.type_name, Comet::default().type_name());
        assert_eq!(FLASH_BURST.type_name, Flash::default().type_name());
        assert_eq!(CHASE_LOOP.type_name, Chase::default().type_name());
    }
}
