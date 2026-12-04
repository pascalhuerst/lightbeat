//! A node widget seen as the help page needs it.

use crate::engine::types::{ParamDef, PromotedKind};
use crate::widgets::nodes::node::NodeWidget;

use super::page::{NodeFacts, PortFacts, PortSource};

/// The ports of `node` as they are now (promoted settings and snapshot inputs
/// included, which is why each port says where it came from) and the settings
/// the inspector lists for `params`. `all` also lists the settings a mode
/// hides; the live page leaves them out, the coverage test needs them.
pub fn facts_of(node: &dyn NodeWidget, category: &str, params: &[ParamDef], all: bool) -> NodeFacts {
    // These lock the node's shared state themselves, so none of them may be
    // called under the lock taken below.
    let own = node.ui_inputs().len();
    let inputs_full = node.ui_inputs_full();
    let outputs = node.ui_outputs();
    let hidden = if all { Vec::new() } else { node.hidden_param_indices() };
    let promoted = node.shared_state().lock().promoted.clone();

    let inputs = inputs_full
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let source = match i.checked_sub(own).and_then(|k| promoted.get(k)) {
                None => PortSource::Own,
                Some(p) => match p.kind {
                    PromotedKind::SnapshotSelect => PortSource::SnapshotSelect,
                    PromotedKind::SnapshotFade => PortSource::SnapshotFade,
                    _ => PortSource::Setting(node.param_display(&p.name).1),
                },
            };
            PortFacts { name: p.def.name.clone(), port_type: p.def.port_type, lanes: p.def.lanes, source }
        })
        .collect();
    let outputs = outputs
        .iter()
        .map(|p| PortFacts { name: p.def.name.clone(), port_type: p.def.port_type, lanes: p.def.lanes, source: PortSource::Own })
        .collect();

    let settings = params
        .iter()
        .enumerate()
        .filter(|(i, _)| !hidden.contains(i))
        .map(|(_, p)| node.param_display(p.name()).1)
        .collect();

    NodeFacts {
        type_name: node.type_name().to_string(),
        title: node.display_title().to_string(),
        category: category.to_string(),
        description: node.description().to_string(),
        inputs,
        outputs,
        settings,
    }
}
