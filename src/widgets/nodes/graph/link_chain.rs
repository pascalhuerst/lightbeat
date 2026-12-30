//! Which nodes light up together when one of a chain of stacks is selected.
//!
//! Nodes that share a `link_key` pulse together: an effect carries the key of
//! the stack it is sent to, a stack its own. A stack sent to another stack is
//! one more step of the same path, so the highlight follows the sending: up
//! to where the picture ends and down to everything that feeds it.

use std::collections::{HashMap, HashSet};

use super::NodeGraph;

const PREFIX: &str = "stack:";

/// `selected` plus the keys of every stack on the way from what feeds the
/// selected ones to where they end up. `parent_of` maps a stack's name to the
/// name it is sent to. Stacks sent to the same place are not each other's
/// path, so siblings stay out.
pub fn chain_keys(selected: &HashSet<String>, parent_of: &HashMap<String, String>) -> HashSet<String> {
    let mut keys = selected.clone();
    let mut add = |name: &str| keys.insert(format!("{PREFIX}{name}"));
    for start in selected.iter().filter_map(|key| key.strip_prefix(PREFIX)) {
        // Up. A loop cannot last (the graph breaks it), but may exist for a frame.
        let mut at = start;
        while let Some(parent) = parent_of.get(at) {
            if !add(parent) {
                break;
            }
            at = parent;
        }
        // Down.
        let mut frontier = vec![start];
        while let Some(current) = frontier.pop() {
            for (child, _) in parent_of.iter().filter(|(_, parent)| parent.as_str() == current) {
                if add(child) {
                    frontier.push(child);
                }
            }
        }
    }
    keys
}

impl NodeGraph {
    /// The link keys to highlight for the selection of the open level.
    pub(super) fn highlighted_link_keys(&self) -> HashSet<String> {
        let level = self.active();
        let selected: HashSet<String> =
            self.selected_nodes.iter().filter_map(|&i| level.nodes.get(i).and_then(|n| n.link_key())).collect();
        if !selected.iter().any(|key| key.starts_with(PREFIX)) {
            return selected;
        }
        // Sending is by name across levels, so the path may pass through a
        // stack that is in another level.
        let parent_of: HashMap<String, String> = self
            .levels
            .iter()
            .flat_map(|l| l.nodes.iter())
            .filter_map(|n| Some((n.stack_name()?, n.linked_stack()?)))
            .collect();
        chain_keys(&selected, &parent_of)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| format!("{PREFIX}{n}")).collect()
    }

    #[test]
    fn a_selected_stack_lights_the_whole_path_but_not_its_siblings() {
        // Sparks -> Colour -> Master, and Strobe -> Master.
        let parent_of: HashMap<String, String> =
            [("Sparks", "Colour"), ("Colour", "Master"), ("Strobe", "Master")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        assert_eq!(chain_keys(&keys(&["Sparks"]), &parent_of), keys(&["Sparks", "Colour", "Master"]));
        assert_eq!(chain_keys(&keys(&["Colour"]), &parent_of), keys(&["Sparks", "Colour", "Master"]));
        assert_eq!(chain_keys(&keys(&["Master"]), &parent_of), keys(&["Sparks", "Colour", "Master", "Strobe"]));
        assert_eq!(chain_keys(&keys(&["Strobe"]), &parent_of), keys(&["Strobe", "Master"]));
    }

    #[test]
    fn other_keys_pass_through_and_a_loop_ends() {
        let mut selected = keys(&["A"]);
        selected.insert("portal:x".to_string());
        let parent_of: HashMap<String, String> = [("A", "B"), ("B", "A")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        let mut expected = keys(&["A", "B"]);
        expected.insert("portal:x".to_string());
        assert_eq!(chain_keys(&selected, &parent_of), expected);
    }
}
