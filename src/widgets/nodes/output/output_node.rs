//! The Output node: where the picture of one stack or effect leaves the graph.
//! It says which fixtures get it (or that it goes to the network) and how it
//! meets other outputs on the same fixtures. It composes nothing.

use egui::{self, Color32, Ui};

use crate::engine::effects::{Geometry, TargetSpec};
use crate::engine::effects::output::{OutputMode, OutputNodeConfig, OutputProcessNode, OutputTarget};
use crate::engine::types::*;
use crate::objects::channel::ChannelKind;
use crate::objects::group::Group;
use crate::objects::object::Object;
use crate::theme;
use crate::widgets::group_context::{GroupContext, SharedGroupContext};
use crate::widgets::group_space::contents_summary;
use crate::widgets::nodes::node::{Detail, LinkJump, NodeWidget, StackMember, node_identity};
use crate::widgets::nodes::output::effect::{NAME_CLASH, SharedStackNames, link_name_field};
use crate::widgets::nodes::types::UiPortDef;
use crate::widgets::setup_ui;

/// A line of the node's body, unzoomed.
const LINE: f32 = 18.0;

pub struct OutputWidget {
    id: NodeId,
    shared: SharedState,
    group_ctx: SharedGroupContext,
    /// The stacks and outputs in the graph, for the name field.
    names: SharedStackNames,
    config: OutputNodeConfig,
    /// What is sent here, lowest id first; the first is the source.
    senders: Vec<StackMember>,
    /// Other outputs that write some of the same fixtures.
    also_written_by: Vec<String>,
    /// Another stack or output has this one's name.
    name_clash: bool,
    /// Set when the user renames the output, for the graph to retarget.
    renamed_from: Option<String>,
    links: LinkJump,
}

/// Whether effects can draw on an object at all.
fn drawable(object: &Object) -> bool {
    Geometry::is_point(object) || object.channels.iter().any(|c| matches!(c.kind, ChannelKind::LedStrip { .. }))
}

/// The layout of what `config` picks, and the names of its groups. Picked
/// fixtures are laid out as a group of just them would be: strips over the
/// whole axis, the others spread along it.
fn layout_of(config: &OutputNodeConfig, ctx: &GroupContext) -> (Vec<String>, Vec<TargetSpec>) {
    let mut names = Vec::new();
    let mut targets = Vec::new();
    if config.target == OutputTarget::Fixtures {
        let mut picked = Group::new(0, "");
        picked.object_ids =
            ctx.objects.iter().map(|o| o.id).filter(|id| config.fixture_ids.contains(id)).collect();
        targets = Geometry::target_specs(&picked, &ctx.objects);
    } else {
        for id in &config.group_ids {
            let Some(group) = ctx.groups.iter().find(|g| g.id == *id) else { continue };
            names.push(group.name.clone());
            targets.extend(Geometry::target_specs(group, &ctx.objects));
        }
    }
    (names, targets)
}

/// What the output delivers to, in words; None when nothing is picked.
fn target_summary(config: &OutputNodeConfig, ctx: &GroupContext) -> Option<String> {
    let mut picked = Group::new(0, "");
    for spec in &config.targets {
        if !picked.object_ids.contains(&spec.object_id()) {
            picked.object_ids.push(spec.object_id());
        }
    }
    let contents = contents_summary(&picked, &ctx.objects);
    if config.target == OutputTarget::Fixtures {
        return (!config.targets.is_empty()).then_some(contents);
    }
    let groups = config.group_names.len();
    if groups == 0 {
        return None;
    }
    let text = format!("{groups} {}: {contents}", if groups == 1 { "group" } else { "groups" });
    Some(match config.target {
        OutputTarget::Network => format!("Network  ·  {text}"),
        _ => text,
    })
}

impl OutputWidget {
    pub fn new(id: NodeId, shared: SharedState, group_ctx: SharedGroupContext, names: SharedStackNames) -> Self {
        let name = if id.0 == 0 { "Output".to_string() } else { format!("Output {}", id.0) };
        Self {
            id,
            shared,
            group_ctx,
            names,
            config: OutputNodeConfig { name, ..Default::default() },
            senders: Vec::new(),
            also_written_by: Vec::new(),
            name_clash: false,
            renamed_from: None,
            links: LinkJump::default(),
        }
    }

    #[cfg(test)]
    pub fn name_clash(&self) -> bool {
        self.name_clash
    }

    #[cfg(test)]
    pub fn config(&self) -> &OutputNodeConfig {
        &self.config
    }

    #[cfg(test)]
    pub fn also_written_by(&self) -> &[String] {
        &self.also_written_by
    }

    /// Rename as the inspector does, so the graph can move what is sent here.
    pub fn rename(&mut self, name: &str) {
        self.renamed_from.get_or_insert_with(|| self.config.name.clone());
        self.config.name = name.to_string();
        self.push_config();
    }

    /// Restore a saved configuration and send it to the engine.
    pub fn set_config(&mut self, config: OutputNodeConfig) {
        self.config = config;
        self.refresh_targets();
        self.push_config();
    }

    fn push_config(&self) {
        if let Ok(value) = serde_json::to_value(&self.config) {
            self.shared.lock().pending_config = Some(value);
        }
    }

    /// Lay out what is picked again, since groups and fixtures are edited in
    /// the setup. True when that differs from what the engine has.
    fn refresh_targets(&mut self) -> bool {
        let ctx = self.group_ctx.lock();
        let (names, targets) = layout_of(&self.config, &ctx);
        drop(ctx);
        let changed = targets != self.config.targets || names != self.config.group_names;
        self.config.targets = targets;
        self.config.group_names = names;
        changed
    }

    /// The senders after the first, which are not shown.
    fn ignored(&self) -> Option<String> {
        (self.senders.len() > 1)
            .then(|| self.senders[1..].iter().map(|m| m.label.as_str()).collect::<Vec<_>>().join(", "))
    }

    fn what_is_missing(&self) -> &'static str {
        match self.config.target {
            OutputTarget::Fixtures => "no fixture picked",
            _ => "no group picked",
        }
    }

    fn show_target(&mut self, ui: &mut Ui) -> bool {
        let mut changed = setup_ui::choice_combo(ui, ("output_target", self.id.0), "Target", &mut self.config.target, &[
            (OutputTarget::Groups, "Groups", "The members of the groups picked below"),
            (OutputTarget::Fixtures, "Fixtures", "Fixtures picked one by one"),
            (OutputTarget::Network, "Network", "Send the picture to another LightBeat, where a Remote Layer shows it. Nothing is written to the fixtures here. Pick the host in View, Network."),
        ]);
        let (groups, fixtures): (Vec<(u32, String)>, Vec<(u32, String)>) = {
            let ctx = self.group_ctx.lock();
            (
                ctx.groups.iter().map(|g| (g.id, g.name.clone())).collect(),
                ctx.objects.iter().filter(|o| drawable(o)).map(|o| (o.id, o.name.clone())).collect(),
            )
        };
        if self.config.target == OutputTarget::Network {
            ui.colored_label(
                theme::TEXT_DIM,
                "The groups only give the picture its shape; both computers need the same setup and groups.",
            );
        }
        let (heading, items, picked) = if self.config.target == OutputTarget::Fixtures {
            ("Fixtures", fixtures, &mut self.config.fixture_ids)
        } else {
            ("Groups", groups, &mut self.config.group_ids)
        };
        setup_ui::section(ui, heading);
        for (id, name) in &items {
            let mut on = picked.contains(id);
            if ui.checkbox(&mut on, name).changed() {
                if on {
                    picked.push(*id);
                } else {
                    picked.retain(|p| p != id);
                }
                changed = true;
            }
        }
        if items.is_empty() {
            ui.colored_label(theme::TEXT_DIM, format!("No {} in the setup yet.", heading.to_lowercase()));
        }
        if changed {
            self.refresh_targets();
        }
        changed
    }
}

impl NodeWidget for OutputWidget {
    fn restore_from_save(&mut self, data: Option<&serde_json::Value>, _params: &[(usize, ParamValue)]) {
        if let Some(data) = data
            && let Ok(config) = serde_json::from_value::<OutputNodeConfig>(data.clone())
        {
            self.set_config(config);
        }
    }

    node_identity!("Output");
    fn title(&self) -> &str { &self.config.name }
    fn description(&self) -> &'static str {
        "Puts the picture of one stack or effect on the lights: on groups, on single fixtures, or over the network to another LightBeat. Outputs on the same fixtures lie by priority."
    }

    fn ui_inputs(&self) -> Vec<UiPortDef> {
        UiPortDef::from_defs(&OutputProcessNode::ports())
    }
    fn ui_outputs(&self) -> Vec<UiPortDef> { vec![] }

    fn min_width(&self) -> f32 { 210.0 }
    fn min_content_height(&self) -> f32 {
        let extra = usize::from(self.senders.len() > 1)
            + usize::from(!self.also_written_by.is_empty())
            + usize::from(self.name_clash);
        (2 + extra) as f32 * LINE
    }

    fn accent_color(&self) -> Option<Color32> {
        Some(theme::link_color(&self.config.name))
    }
    fn link_key(&self) -> Option<String> {
        Some(format!("stack:{}", self.config.name))
    }
    fn stack_name(&self) -> Option<String> {
        Some(self.config.name.clone())
    }
    fn output_fixtures(&self) -> Option<Vec<u32>> {
        let mut ids: Vec<u32> = if self.config.target == OutputTarget::Network {
            Vec::new()
        } else {
            self.config.targets.iter().map(TargetSpec::object_id).collect()
        };
        ids.sort_unstable();
        ids.dedup();
        Some(ids)
    }
    fn set_name_clash(&mut self, clash: bool) { self.name_clash = clash; }
    fn set_also_written_by(&mut self, others: Vec<String>) {
        self.also_written_by = others;
    }
    fn take_stack_rename(&mut self) -> Option<(String, String)> {
        self.renamed_from.take().map(|from| (from, self.config.name.clone()))
    }
    fn take_jump(&mut self) -> Option<NodeId> { self.links.take() }

    fn set_stack_members(&mut self, mut members: Vec<StackMember>) {
        members.sort_by_key(|m| m.node_id.0);
        let senders: Vec<u64> = members.iter().map(|m| m.node_id.0).collect();
        let mut changed = self.refresh_targets();
        changed |= senders != self.config.senders;
        self.config.senders = senders;
        self.senders = members;
        if changed {
            self.push_config();
        }
    }

    fn show_content(&mut self, ui: &mut Ui, zoom: f32) {
        // Far away the title and its colour say enough.
        if Detail::of(zoom) == Detail::Minimal {
            return;
        }
        if self.name_clash {
            ui.colored_label(theme::SEM_WARNING, NAME_CLASH);
        }
        match target_summary(&self.config, &self.group_ctx.lock()) {
            Some(text) => ui.colored_label(theme::TEXT_DIM, text),
            None => ui.colored_label(theme::SEM_WARNING, self.what_is_missing()),
        };
        match self.senders.first() {
            Some(source) => ui.colored_label(theme::TEXT, format!("{} {}", egui_phosphor::regular::ARROW_BEND_DOWN_RIGHT, source.label)),
            None => ui.colored_label(theme::SEM_WARNING, "nothing sent here"),
        };
        if let Some(ignored) = self.ignored() {
            ui.colored_label(theme::SEM_WARNING, format!("ignored: {ignored}"));
        }
        if !self.also_written_by.is_empty() {
            ui.colored_label(theme::TEXT_DIM, format!("also written by: {}", self.also_written_by.join(", ")));
        }
    }

    fn show_inspector(&mut self, ui: &mut Ui) {
        if let Some(name) = link_name_field(ui, self.id, &self.config.name, &self.names) {
            self.rename(&name);
        }
        if self.name_clash {
            ui.colored_label(theme::SEM_WARNING, NAME_CLASH);
        }

        setup_ui::section(ui, "Source");
        match self.senders.first() {
            Some(source) => {
                let text = format!("{} {}", egui_phosphor::regular::ARROW_SQUARE_OUT, source.label);
                if ui.add(egui::Button::new(text).truncate()).on_hover_text("Go to this node").clicked() {
                    self.links.request(source.node_id);
                }
            }
            None => {
                ui.colored_label(theme::SEM_WARNING, "Nothing sent here: pick this output under Send to in a stack or an effect.");
            }
        }
        if let Some(ignored) = self.ignored() {
            ui.colored_label(theme::SEM_WARNING, format!("An output shows one source. Ignored: {ignored}. Send them to a stack, and the stack here."));
        }

        ui.add_space(4.0);
        let mut changed = self.show_target(ui);

        if self.config.target != OutputTarget::Network {
            ui.add_space(4.0);
            setup_ui::section(ui, "Other outputs on the same fixtures");
            ui.horizontal(|ui| {
                ui.label("Priority");
                changed |= ui
                    .add(egui::DragValue::new(&mut self.config.priority).speed(0.1))
                    .on_hover_text("Higher lies on top")
                    .changed();
            });
            changed |= setup_ui::choice_combo(ui, ("output_mode", self.id.0), "Mode", &mut self.config.mode, &[
                (OutputMode::Override, "Override (highest priority wins)", "Covers the lower outputs; where the picture is transparent they show"),
                (OutputMode::Htp, "HTP (brightest wins)", "Each of red, green and blue takes the brighter of this and what is below"),
                (OutputMode::Add, "Add", "Adds its light to what is below"),
            ]);
            if !self.also_written_by.is_empty() {
                ui.colored_label(theme::TEXT_DIM, format!("Also written by: {}", self.also_written_by.join(", ")));
            }
        }
        ui.colored_label(
            theme::TEXT_DIM,
            "White (above) is the level of the white LEDs of fixtures set to \"Separate level\" in their fixture type.",
        );

        if changed {
            self.push_config();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::channel::{Channel, PixelFormat};
    use crate::objects::fixture::{DmxAddress, Fixture};
    use crate::widgets::group_context::new_shared_group_context;
    use crate::widgets::nodes::output::effect::new_shared_stack_names;

    fn context() -> SharedGroupContext {
        let mut strip = Fixture::new(1, "strip");
        strip.add_channel(Channel::led_strip("px", 10, PixelFormat::rgb()));
        let mut lamp = Fixture::new(2, "lamp");
        lamp.add_channel(Channel::dimmer("Dimmer"));
        let ctx = new_shared_group_context();
        {
            let mut c = ctx.lock();
            c.objects = vec![
                Object::new(1, "left", &strip, DmxAddress::default()),
                Object::new(2, "lamp a", &lamp, DmxAddress::default()),
                Object::new(3, "lamp b", &lamp, DmxAddress::default()),
            ];
            let mut group = Group::new(7, "Shelf");
            group.object_ids = vec![1, 2];
            c.groups = vec![group];
        }
        ctx
    }

    fn output(ctx: &SharedGroupContext) -> OutputWidget {
        OutputWidget::new(NodeId(9), new_shared_state(1, 0), ctx.clone(), new_shared_stack_names())
    }

    #[test]
    fn each_target_lays_out_what_it_picks_and_says_so() {
        let ctx = context();
        let mut w = output(&ctx);
        assert_eq!(target_summary(w.config(), &ctx.lock()), None);

        w.set_config(OutputNodeConfig { name: "O".into(), group_ids: vec![7], ..Default::default() });
        assert_eq!(w.output_fixtures(), Some(vec![1, 2]));
        assert_eq!(target_summary(w.config(), &ctx.lock()).as_deref(), Some("1 group: 1 strip, 10 LEDs, 1 fixture"));

        w.set_config(OutputNodeConfig { name: "O".into(), target: OutputTarget::Fixtures, fixture_ids: vec![3, 2], ..Default::default() });
        assert_eq!(w.output_fixtures(), Some(vec![2, 3]));
        let positions: Vec<f32> = w
            .config()
            .targets
            .iter()
            .filter_map(|t| match t {
                TargetSpec::Fixture { position, .. } => Some(*position),
                TargetSpec::Strip { .. } => None,
            })
            .collect();
        assert_eq!(positions, [0.0, 1.0], "picked fixtures spread along the axis");
        assert_eq!(target_summary(w.config(), &ctx.lock()).as_deref(), Some("2 fixtures"));

        // A network output borrows the groups' shape and writes nothing here.
        w.set_config(OutputNodeConfig { name: "O".into(), target: OutputTarget::Network, group_ids: vec![7], ..Default::default() });
        assert_eq!(w.output_fixtures(), Some(Vec::new()));
        assert_eq!(w.config().targets.len(), 2);
    }

    #[test]
    fn the_sender_with_the_lowest_id_is_the_source_and_the_rest_are_named() {
        let mut w = output(&context());
        let member = |id: u64, label: &str| StackMember { node_id: NodeId(id), label: label.into(), kind: "Stack", type_name: "Effect Stack" };
        w.set_stack_members(vec![member(5, "late"), member(2, "early")]);
        assert_eq!(w.config().senders, [2, 5]);
        assert_eq!(w.ignored().as_deref(), Some("late"));
        assert!(w.shared.lock().pending_config.take().is_some());
        w.set_stack_members(vec![member(2, "early"), member(5, "late")]);
        assert!(w.shared.lock().pending_config.is_none(), "a quiet frame sends nothing");
    }
}
