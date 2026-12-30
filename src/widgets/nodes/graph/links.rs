use super::*;

/// What the last full run of `reconcile_effect_stacks` saw, and who it told.
pub(super) struct StackSig {
    hash: u64,
    registry_set: bool,
    /// (level, node index, members) of every stack and output that was told.
    members: Vec<(usize, usize, Vec<crate::widgets::nodes::node::StackMember>)>,
}

impl NodeGraph {
    /// Names of the Portal Sends anywhere in the graph.
    fn portal_send_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.levels.iter()
            .flat_map(|l| l.nodes.iter())
            .filter(|n| n.type_name() == "Portal Send" && !n.title().is_empty())
            .map(|n| n.title().to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The nodes the node at `index` of `level` is linked to by name, on any
    /// reachable level: a Portal Send's Receives, a Receive's Send, the stack
    /// or output an effect or a stack is sent to. The registries only hold names, so
    /// this is where the levels are searched.
    pub(super) fn link_peers_of(&self, level: usize, index: usize) -> Vec<LinkedNode> {
        let node = &self.levels[level].nodes[index];
        if node.type_name() == "Subgraph" {
            return self.instance_peers_of(level, index);
        }
        let own = node.node_id();
        let name = node.title().to_string();
        let wanted: Box<dyn Fn(&dyn NodeWidget) -> bool> = match node.type_name() {
            "Portal Send" if !name.is_empty() => Box::new(move |n| n.type_name() == "Portal Receive" && n.title() == name),
            "Portal Receive" if !name.is_empty() => Box::new(move |n| n.type_name() == "Portal Send" && n.title() == name),
            _ => match node.linked_stack() {
                Some(stack) => Box::new(move |n| n.stack_name().as_deref() == Some(stack.as_str())),
                None => return Vec::new(),
            },
        };
        let mut peers = Vec::new();
        for (li, lvl) in self.levels.iter().enumerate() {
            let Some(titles) = self.level_titles(li) else { continue };
            let prefix: String = titles.iter().map(|t| format!("{t} / ")).collect();
            for n in &lvl.nodes {
                if n.node_id() != own && wanted(n.as_ref()) {
                    peers.push(LinkedNode { node_id: n.node_id(), path: format!("{prefix}{}", n.display_title()) });
                }
            }
        }
        peers
    }

    /// Open the level holding node `id` and select and centre it.
    pub fn go_to_node(&mut self, id: NodeId) -> bool {
        let found = (0..self.levels.len()).find(|&li| {
            self.level_chain(li).is_some() && self.levels[li].nodes.iter().any(|n| n.node_id() == id)
        });
        match found {
            Some(li) => {
                self.go_to(li, &find::FindTarget::Node(id));
                true
            }
            None => false,
        }
    }

    /// Hand the one selected node the list its inspector shows jumps from.
    pub(super) fn refresh_link_peers(&mut self) {
        if let [i] = self.selected_nodes[..]
            && i < self.active().nodes.len()
        {
            let peers = self.link_peers_of(self.active_level, i);
            self.active_mut().nodes[i].set_link_peers(peers);
        }
    }

    /// Carry out jumps asked for by a double-click or by a node's own buttons.
    /// True when it went somewhere.
    pub(super) fn handle_jumps(&mut self) -> bool {
        let mut target = self.pending_jump.take();
        for node in self.active_mut().nodes.iter_mut() {
            if let Some(id) = node.take_jump() {
                target = Some(id);
            }
        }
        match target {
            Some(id) => self.go_to_node(id),
            None => false,
        }
    }

    pub(super) fn show_portal_prompt(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.portal_prompt.take() else { return };
        let taken = self.portal_send_names();
        let mut create: Option<String> = None;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new(if prompt.receive { "Portal Receive" } else { "Portal Send" })
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if prompt.receive {
                    if taken.is_empty() {
                        ui.label("There is no Portal Send yet. Add one first and give it a name.");
                    } else {
                        ui.label("Receive from which Portal Send?");
                        for name in &taken {
                            if ui.button(name).clicked() {
                                create = Some(name.clone());
                            }
                        }
                    }
                } else {
                    ui.label("Name of the portal (a Portal Receive finds it by this name):");
                    let r = ui.text_edit_singleline(&mut prompt.name);
                    if !prompt.focused {
                        r.request_focus();
                        prompt.focused = true;
                    }
                    let name = prompt.name.trim().to_string();
                    let duplicate = taken.contains(&name);
                    if duplicate {
                        ui.colored_label(theme::SEM_DANGER, "A Portal Send with this name exists.");
                    }
                    let ok = !name.is_empty() && !duplicate;
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.add_enabled(ok, egui::Button::new("Add")).clicked() || (enter && ok) {
                        create = Some(name);
                    }
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        if let Some(name) = create {
            let id = self.alloc_id();
            let mut node = (self.registry[prompt.registry_idx].factory)(id);
            node.set_name(&name);
            let idx = self.add_node(node, prompt.pos);
            self.selected_nodes = vec![idx];
        } else if !cancel {
            self.portal_prompt = Some(prompt);
        }
    }

    pub fn set_stack_names(&mut self, names: crate::widgets::nodes::output::effect::SharedStackNames) {
        self.stack_names = Some(names);
    }

    /// A hash of everything `reconcile_effect_stacks` reads: what is sent to
    /// by name, where each node is sent, how effects are labelled and which
    /// fixtures the outputs write.
    fn stack_links_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for level in &self.levels {
            level.nodes.len().hash(&mut h);
            for node in &level.nodes {
                node.node_id().hash(&mut h);
                let stack = node.stack_name();
                let link = node.linked_stack();
                if stack.is_none() && link.is_none() {
                    continue;
                }
                stack.hash(&mut h);
                link.hash(&mut h);
                node.display_title().hash(&mut h);
                node.effect_kind().hash(&mut h);
                node.output_fixtures().hash(&mut h);
            }
        }
        h.finish()
    }

    /// Effects and stacks are sent to a stack or an output by name, and that
    /// one lists them. Every frame: move them along when it is renamed, tell
    /// each stack and output what points at it (in any level), and publish the
    /// names.
    pub(super) fn reconcile_effect_stacks(&mut self) {
        use crate::widgets::nodes::node::StackMember;

        let mut renames = Vec::new();
        for level in self.levels.iter_mut() {
            for node in level.nodes.iter_mut() {
                if let Some(rename) = node.take_stack_rename() {
                    renames.push(rename);
                }
            }
        }
        for (from, to) in &renames {
            // With two of one name, renaming one is how that is put right:
            // what is sent to the name stays with the one that keeps it.
            if self.levels.iter().flat_map(|l| l.nodes.iter()).any(|n| n.stack_name().as_ref() == Some(from)) {
                continue;
            }
            for level in self.levels.iter_mut() {
                for node in level.nodes.iter_mut() {
                    node.rename_linked_stack(from, to);
                }
            }
        }

        let hash = self.stack_links_hash();
        let registry_set = self.stack_names.is_some();
        if let Some(prev) = self.stack_sig.take()
            && prev.hash == hash && prev.registry_set == registry_set {
                // Nothing that links or lists changed. A stack or output still
                // gets its members again: for an output that call also notices
                // edits to the groups it writes to, which are not part of the
                // signature.
                for (li, ni, members) in &prev.members {
                    self.levels[*li].nodes[*ni].set_stack_members(members.clone());
                }
                self.stack_sig = Some(prev);
                return;
            }

        let mut stacks: Vec<String> = Vec::new();
        let mut outputs: Vec<String> = Vec::new();
        let mut parent_of: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        // (stack it is sent to, what it is, and its own name if it is a stack)
        let mut effects: Vec<(String, StackMember, Option<String>)> = Vec::new();
        for level in &self.levels {
            for node in &level.nodes {
                let stack = node.stack_name();
                if let Some(name) = &stack {
                    if node.output_fixtures().is_some() {
                        outputs.push(name.clone());
                    } else {
                        stacks.push(name.clone());
                    }
                }
                if let Some(link) = node.linked_stack() {
                    if let Some(name) = &stack {
                        parent_of.insert(name.clone(), link.clone());
                    }
                    effects.push((
                        link,
                        StackMember {
                            node_id: node.node_id(),
                            label: node.display_title().to_string(),
                            kind: node.effect_kind(),
                            type_name: node.type_name(),
                        },
                        stack.clone(),
                    ));
                }
            }
        }
        // A stack sent (even through others) to itself would never end; let it go.
        let looping: Vec<String> = parent_of
            .keys()
            .filter(|start| {
                let mut at = (*start).clone();
                for _ in 0..=parent_of.len() {
                    match parent_of.get(&at) {
                        Some(up) if up == *start => return true,
                        Some(up) => at = up.clone(),
                        None => return false,
                    }
                }
                true
            })
            .cloned()
            .collect();
        for level in self.levels.iter_mut() {
            for node in level.nodes.iter_mut() {
                if node.stack_name().is_some_and(|n| looping.contains(&n)) {
                    node.break_stack_link();
                }
            }
        }
        for name in &looping {
            parent_of.remove(name);
        }
        effects.retain(|(_, _, own)| own.as_ref().is_none_or(|n| !looping.contains(n)));

        // Projects from before names were checked can have two of one name.
        let mut uses: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for name in stacks.iter().chain(&outputs) {
            *uses.entry(name).or_default() += 1;
        }
        for level in self.levels.iter_mut() {
            for node in level.nodes.iter_mut() {
                if let Some(name) = node.stack_name() {
                    node.set_name_clash(uses.get(name.as_str()).is_some_and(|n| *n > 1));
                }
            }
        }

        // Outputs on one fixture lie on each other by priority; each says
        // with whom it shares.
        let written: Vec<(NodeId, String, Vec<u32>)> = self
            .levels
            .iter()
            .flat_map(|l| l.nodes.iter())
            .filter_map(|n| Some((n.node_id(), n.stack_name()?, n.output_fixtures()?)))
            .collect();
        for level in self.levels.iter_mut() {
            for node in level.nodes.iter_mut() {
                let Some(mine) = node.output_fixtures() else { continue };
                let own = node.node_id();
                let others: Vec<String> = written
                    .iter()
                    .filter(|(id, _, theirs)| *id != own && theirs.iter().any(|f| mine.contains(f)))
                    .map(|(_, name, _)| name.clone())
                    .collect();
                node.set_also_written_by(others);
            }
        }

        // A loop was just broken, so the next frame must look again.
        let remember = looping.is_empty();
        if stacks.is_empty() && outputs.is_empty() && effects.is_empty() {
            if let Some(reg) = &self.stack_names {
                *reg.lock() = Default::default();
            }
            if remember {
                self.stack_sig = Some(StackSig { hash, registry_set, members: Vec::new() });
            }
            return;
        }
        let mut told = Vec::new();
        for (li, level) in self.levels.iter_mut().enumerate() {
            for (ni, node) in level.nodes.iter_mut().enumerate() {
                if let Some(name) = node.stack_name() {
                    let members: Vec<StackMember> = effects.iter().filter(|(l, _, _)| *l == name).map(|(_, m, _)| m.clone()).collect();
                    told.push((li, ni, members.clone()));
                    node.set_stack_members(members);
                }
            }
        }
        if remember {
            self.stack_sig = Some(StackSig { hash, registry_set, members: told });
        }
        stacks.sort();
        stacks.dedup();
        outputs.sort();
        outputs.dedup();
        if let Some(reg) = &self.stack_names {
            let mut reg = reg.lock();
            reg.fed = effects.iter().filter(|(to, _, _)| outputs.contains(to)).map(|(to, _, _)| to.clone()).collect();
            reg.names = stacks;
            reg.outputs = outputs;
            reg.parent_of = parent_of;
        }
    }
}

#[cfg(test)]
mod stack_tree_tests {
    use super::*;
    use crate::engine::types::new_shared_state;
    use crate::widgets::group_context::new_shared_group_context;
    use crate::widgets::nodes::output::effect::new_shared_stack_names;
    use crate::widgets::nodes::output::effect_stack::EffectStackWidget;
    use crate::widgets::nodes::output::output_node::OutputWidget;
    use crate::engine::effects::output::{OutputNodeConfig, OutputTarget};
    use crate::objects::channel::{Channel, PixelFormat};
    use crate::objects::fixture::{DmxAddress, Fixture};
    use crate::objects::object::Object;

    fn graph() -> (NodeGraph, crate::widgets::nodes::output::effect::SharedStackNames) {
        let mut g = NodeGraph::new();
        let names = new_shared_stack_names();
        g.set_stack_names(names.clone());
        let n = names.clone();
        g.register_node("Effect", "Effect Stack", move |id| {
            Box::new(EffectStackWidget::new(id, new_shared_state(3, 0), n.clone()))
        });
        let (n, ctx) = (names.clone(), new_shared_group_context());
        // Strips 1 to 3 for the outputs to pick.
        let mut strip = Fixture::new(1, "strip");
        strip.add_channel(Channel::led_strip("px", 4, PixelFormat::rgb()));
        ctx.lock().objects = (1..=3).map(|id| Object::new(id, "o", &strip, DmxAddress::default())).collect();
        g.register_node("Output", "Output", move |id| {
            Box::new(OutputWidget::new(id, new_shared_state(1, 0), ctx.clone(), n.clone()))
        });
        (g, names)
    }

    /// A stack with a name and where it is sent.
    fn add(g: &mut NodeGraph, id: u64, name: &str, parent: &str) -> usize {
        let node = g.create_from_registry("Effect Stack", NodeId(id)).unwrap();
        let i = g.add_node(node, Pos2::ZERO);
        let w = g.node_mut(i).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap();
        let mut config = w.config().clone();
        config.name = name.into();
        config.parent = parent.into();
        w.set_config(config);
        i
    }

    /// An output with a name over strips `objects`.
    fn add_output(g: &mut NodeGraph, id: u64, name: &str, objects: &[u32]) -> usize {
        let node = g.create_from_registry("Output", NodeId(id)).unwrap();
        let i = g.add_node(node, Pos2::ZERO);
        let config = OutputNodeConfig {
            name: name.into(),
            target: OutputTarget::Fixtures,
            fixture_ids: objects.to_vec(),
            ..Default::default()
        };
        output(g, i).set_config(config);
        i
    }

    fn output(g: &mut NodeGraph, i: usize) -> &mut OutputWidget {
        g.node_mut(i).as_any_mut().downcast_mut::<OutputWidget>().unwrap()
    }

    fn parent(g: &mut NodeGraph, i: usize) -> String {
        g.node_mut(i).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap().config().parent.clone()
    }

    #[test]
    fn a_stack_is_listed_by_the_stack_it_is_sent_to_and_the_registry_knows_the_tree() {
        let (mut g, names) = graph();
        let shelf = add_output(&mut g, 10, "Shelf", &[1]);
        add_output(&mut g, 11, "Floor", &[2]);
        add(&mut g, 1, "Master", "Shelf");
        add(&mut g, 2, "Colour", "Master");
        add(&mut g, 3, "Sparks", "Colour");
        g.reconcile_effect_stacks();

        let reg = names.lock().clone();
        assert_eq!(reg.parent_of.get("Sparks").map(String::as_str), Some("Colour"));
        assert_eq!(reg.outputs, ["Floor", "Shelf"]);
        // Master may be sent to neither of the stacks below it, which would loop.
        assert_eq!(reg.parents_for("Master", "Shelf"), ["Floor", "Shelf"]);
        assert_eq!(reg.parents_for("Colour", "Master"), ["Master", "Floor"], "Shelf has its source already");
        assert_eq!(reg.targets_for_effect("Colour"), ["Colour", "Master", "Sparks", "Floor"]);
        assert_eq!(output(&mut g, shelf).config().senders, [1]);
    }

    #[test]
    fn a_second_sender_of_an_output_is_kept_out_by_its_higher_id() {
        let (mut g, _) = graph();
        let out = add_output(&mut g, 10, "Shelf", &[1]);
        add(&mut g, 7, "Late", "Shelf");
        add(&mut g, 2, "Early", "Shelf");
        g.reconcile_effect_stacks();
        assert_eq!(output(&mut g, out).config().senders, [2, 7]);
    }

    #[test]
    fn a_loop_is_broken_by_letting_the_stacks_go_of_their_parent() {
        let (mut g, _) = graph();
        let a = add(&mut g, 1, "A", "B");
        let b = add(&mut g, 2, "B", "A");
        g.reconcile_effect_stacks();
        assert_eq!((parent(&mut g, a).as_str(), parent(&mut g, b).as_str()), ("", ""));
        assert_eq!(add(&mut g, 3, "C", "C"), 2);
        g.reconcile_effect_stacks();
        assert_eq!(parent(&mut g, 2), "", "a stack sent to itself too");
    }

    #[test]
    fn a_pasted_output_and_stack_get_free_names_and_stay_together() {
        let (mut g, names) = graph();
        let out = add_output(&mut g, 10, "Shelf", &[1]);
        let stack = add(&mut g, 11, "Mix", "Shelf");
        g.reconcile_effect_stacks();
        // What the engine hands back for copying.
        for i in [out, stack] {
            let shared = g.node_mut(i).shared_state();
            let mut s = shared.lock();
            s.save_data = s.pending_config.clone();
        }
        g.selected_nodes = vec![out, stack];
        g.copy_selected();
        g.paste(Pos2::new(400.0, 0.0));
        g.reconcile_effect_stacks();

        let reg = names.lock().clone();
        assert_eq!(reg.outputs, ["Shelf", "Shelf 2"]);
        assert_eq!(reg.names, ["Mix", "Mix 2"]);
        assert_eq!(reg.parent_of.get("Mix 2").map(String::as_str), Some("Shelf 2"));
        assert_eq!(output(&mut g, out).config().senders, [11]);
    }

    #[test]
    fn two_of_one_name_are_told_and_renaming_one_leaves_what_is_sent_with_the_other() {
        let (mut g, _) = graph();
        let out = add_output(&mut g, 10, "Shelf", &[1]);
        let a = add(&mut g, 1, "Mix", "Shelf");
        let b = add(&mut g, 2, "Mix", "");
        let c = add(&mut g, 3, "Shelf", "");
        let child = add(&mut g, 4, "Colour", "Mix");
        g.reconcile_effect_stacks();
        let clash = |g: &mut NodeGraph, i: usize| g.node_mut(i).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap().name_clash();
        assert!(clash(&mut g, a) && clash(&mut g, b));
        assert!(clash(&mut g, c) && output(&mut g, out).name_clash(), "a stack and an output share the names");
        assert!(!clash(&mut g, child));

        g.node_mut(b).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap().rename("Other");
        g.node_mut(c).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap().rename("Wall");
        g.reconcile_effect_stacks();
        assert!(!clash(&mut g, a) && !clash(&mut g, b) && !clash(&mut g, c));
        assert!(!output(&mut g, out).name_clash());
        assert_eq!(parent(&mut g, child), "Mix");
        assert_eq!(parent(&mut g, a), "Shelf");
    }

    #[test]
    fn outputs_on_the_same_fixtures_are_told_about_each_other() {
        let (mut g, _) = graph();
        let a = add_output(&mut g, 1, "A", &[1, 2]);
        let b = add_output(&mut g, 2, "B", &[2]);
        let c = add_output(&mut g, 3, "C", &[3]);
        g.reconcile_effect_stacks();
        assert_eq!(output(&mut g, a).also_written_by(), ["B"]);
        assert_eq!(output(&mut g, b).also_written_by(), ["A"]);
        assert!(output(&mut g, c).also_written_by().is_empty());
    }

    #[test]
    fn renaming_a_stack_or_an_output_moves_what_is_sent_to_it() {
        let (mut g, _) = graph();
        let out = add_output(&mut g, 10, "Shelf", &[1]);
        let master = add(&mut g, 1, "Master", "Shelf");
        let child = add(&mut g, 2, "Colour", "Master");
        g.node_mut(master).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap().rename("Mix");
        output(&mut g, out).rename("Wall");
        g.reconcile_effect_stacks();
        assert_eq!(parent(&mut g, child), "Mix");
        assert_eq!(parent(&mut g, master), "Wall");
    }

    #[test]
    fn a_rename_is_still_followed_after_an_unchanged_frame() {
        let (mut g, names) = graph();
        let master = add(&mut g, 1, "Master", "");
        let child = add(&mut g, 2, "Colour", "Master");
        g.reconcile_effect_stacks();
        g.reconcile_effect_stacks();
        assert!(g.stack_sig.is_some(), "the second frame had nothing to do");
        g.node_mut(master).as_any_mut().downcast_mut::<EffectStackWidget>().unwrap().rename("Shelf");
        g.reconcile_effect_stacks();
        assert_eq!(parent(&mut g, child), "Shelf");
        assert_eq!(names.lock().parent_of.get("Colour").map(String::as_str), Some("Shelf"));
    }

    #[test]
    fn a_stack_and_its_effects_and_child_stacks_can_be_jumped_between() {
        use crate::widgets::nodes::output::effect::{EffectWidget, RIPPLE_BURST};
        let (mut g, names) = graph();
        let out = add_output(&mut g, 10, "Shelf", &[1]);
        let master = add(&mut g, 1, "Master", "Shelf");
        let child = add(&mut g, 2, "Colour", "Master");
        let mut fx = EffectWidget::new(NodeId(3), new_shared_state(48, 0), RIPPLE_BURST, names);
        fx.set_stack("Master");
        let effect = g.add_node(Box::new(fx), Pos2::ZERO);

        let ids = |peers: Vec<LinkedNode>| peers.iter().map(|p| p.node_id.0).collect::<Vec<_>>();
        assert_eq!(ids(g.link_peers_of(0, effect)), vec![1], "an effect goes to its stack");
        assert_eq!(ids(g.link_peers_of(0, child)), vec![1], "a stack goes to the stack it is sent to");
        assert_eq!(ids(g.link_peers_of(0, master)), vec![10], "and on to the output");
        assert!(g.link_peers_of(0, out).is_empty(), "an output is the end of the way");
    }

    #[test]
    fn a_portal_send_and_its_receives_find_each_other_on_every_level() {
        use crate::widgets::nodes::meta::portal::{PortalReceiveWidget, PortalSendWidget};
        use crate::widgets::nodes::meta::subgraph::SubgraphWidget;
        let named = |name: &str| serde_json::json!({ "name": name, "bound_name": name });
        let mut g = NodeGraph::new();
        let mut sub = SubgraphWidget::new(NodeId(1), new_shared_state(0, 0));
        sub.restore_from_save(Some(&serde_json::json!({ "name": "Lights" })), &[]);
        g.add_node(Box::new(sub), Pos2::ZERO);
        let mut send = PortalSendWidget::new(NodeId(2), new_shared_state(1, 0));
        send.restore_from_save(Some(&named("beat")), &[]);
        let send = g.add_node(Box::new(send), Pos2::ZERO);
        g.navigate_into_by_index(0);
        let mut receive = PortalReceiveWidget::new(NodeId(3), new_shared_state(0, 1), Default::default());
        receive.restore_from_save(Some(&named("beat")), &[]);
        let receive = g.add_node(Box::new(receive), Pos2::new(300.0, 100.0));
        let mut other = PortalReceiveWidget::new(NodeId(4), new_shared_state(0, 1), Default::default());
        other.restore_from_save(Some(&named("other")), &[]);
        g.add_node(Box::new(other), Pos2::ZERO);

        let from_receive = g.link_peers_of(1, receive);
        assert_eq!(from_receive, vec![LinkedNode { node_id: NodeId(2), path: "beat".into() }]);
        g.navigate_to_level(0);
        let from_send = g.link_peers_of(0, send);
        assert_eq!(from_send, vec![LinkedNode { node_id: NodeId(3), path: "Lights / beat".into() }]);

        // Jumping from the root into the subgraph, and back out again.
        assert!(g.go_to_node(NodeId(3)));
        assert_eq!(g.active_level_index(), 1);
        g.pending_jump = Some(NodeId(2));
        g.handle_jumps();
        assert_eq!(g.active_level_index(), 0);
        assert_eq!(g.active().states[g.selected_nodes[0]].id, NodeId(2));
        assert!(!g.go_to_node(NodeId(99)));
    }
}

/// What one node says about the stacks, outputs and effects, for
/// `light_path_of`.
struct StackFacts {
    /// The name it is sent to by, for a stack or an output.
    name: Option<String>,
    /// The name it is sent to (an effect or a stack).
    link: Option<String>,
    is_effect: bool,
    /// Some for an output: whether it writes any fixture.
    writes: Option<bool>,
}

/// How far the graph is on the way from nothing to light: the Setup's Start
/// page shows it as the last two steps of its checklist.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LightPath {
    pub has_output: bool,
    /// An output that has fixtures to write.
    pub output_with_target: bool,
    pub has_effect: bool,
    /// An effect that reaches such an output, directly or through stacks.
    pub effect_on_output: bool,
}

fn light_path_of(nodes: &[StackFacts]) -> LightPath {
    let reaches_light = |effect: &StackFacts| {
        let mut link = effect.link.as_deref();
        // Bounded, so that a loop of stacks ends.
        for _ in 0..=nodes.len() {
            let Some(at) = link.and_then(|name| nodes.iter().find(|n| n.name.as_deref() == Some(name))) else { break };
            if at.writes == Some(true) {
                return true;
            }
            link = at.link.as_deref();
        }
        false
    };
    LightPath {
        has_output: nodes.iter().any(|n| n.writes.is_some()),
        output_with_target: nodes.iter().any(|n| n.writes == Some(true)),
        has_effect: nodes.iter().any(|n| n.is_effect),
        effect_on_output: nodes.iter().any(|n| n.is_effect && reaches_light(n)),
    }
}

impl NodeGraph {
    /// Read from the nodes of every level when asked, which is only while the
    /// Start page is on screen.
    pub fn light_path(&self) -> LightPath {
        let facts: Vec<StackFacts> = self
            .levels
            .iter()
            .flat_map(|l| l.nodes.iter())
            .map(|n| StackFacts {
                name: n.stack_name(),
                link: n.linked_stack(),
                is_effect: n.stack_name().is_none() && !n.effect_kind().is_empty(),
                writes: n.output_fixtures().map(|f| !f.is_empty()),
            })
            .collect();
        light_path_of(&facts)
    }
}

#[cfg(test)]
mod light_path_tests {
    use super::*;

    fn output(name: &str, writes: bool) -> StackFacts {
        StackFacts { name: Some(name.into()), link: None, is_effect: false, writes: Some(writes) }
    }

    fn stack(name: &str, link: Option<&str>) -> StackFacts {
        StackFacts { name: Some(name.into()), link: link.map(Into::into), is_effect: false, writes: None }
    }

    fn effect(link: Option<&str>) -> StackFacts {
        StackFacts { name: None, link: link.map(Into::into), is_effect: true, writes: None }
    }

    #[test]
    fn nothing_is_done_in_an_empty_graph() {
        assert_eq!(light_path_of(&[]), LightPath::default());
    }

    #[test]
    fn an_output_needs_something_to_write() {
        let p = light_path_of(&[output("A", false), stack("S", Some("A"))]);
        assert!(p.has_output && !p.output_with_target);
        assert!(light_path_of(&[output("A", true)]).output_with_target);
    }

    #[test]
    fn an_effect_counts_when_it_reaches_an_output_that_writes() {
        let lone = light_path_of(&[effect(None)]);
        assert!(lone.has_effect && !lone.effect_on_output);
        assert!(!light_path_of(&[output("A", true), effect(Some("Gone"))]).effect_on_output);
        assert!(!light_path_of(&[stack("S", None), effect(Some("S"))]).effect_on_output);
        assert!(!light_path_of(&[output("A", false), effect(Some("A"))]).effect_on_output);
        assert!(light_path_of(&[output("A", true), effect(Some("A"))]).effect_on_output);
        let through = [output("A", true), stack("S", Some("A")), stack("T", Some("S")), effect(Some("T"))];
        assert!(light_path_of(&through).effect_on_output);
    }

    #[test]
    fn a_stack_sent_to_a_stack_is_not_an_effect_and_a_loop_ends() {
        let p = light_path_of(&[stack("A", Some("B")), stack("B", Some("A"))]);
        assert!(!p.has_effect && !p.effect_on_output);
        assert!(!light_path_of(&[stack("A", Some("B")), stack("B", Some("A")), effect(Some("A"))]).effect_on_output);
    }
}
