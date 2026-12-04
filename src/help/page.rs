//! What a help page contains, decided without any drawing: which blocks a
//! node page has for a node whose ports are dynamic or promoted, where each
//! text comes from, and what a node without a text shows instead.

use crate::engine::snapshots::{FADE_NAME, SELECT_NAME};
use crate::engine::types::PortType;

use super::parse::{Block, Library, Side, TopicSection};

/// Why a port exists, which decides where its text comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortSource {
    /// One of the node's own ports.
    Own,
    /// A setting turned into an input; holds the setting's name.
    Setting(String),
    /// The input that picks a snapshot.
    SnapshotSelect,
    /// The phase input that fades to the picked snapshot.
    SnapshotFade,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortFacts {
    pub name: String,
    pub port_type: PortType,
    pub lanes: usize,
    pub source: PortSource,
}

/// What the page needs to know about a node, taken from the real thing (its
/// ports as they are now, its settings as the inspector shows them).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeFacts {
    pub type_name: String,
    pub title: String,
    pub category: String,
    pub description: String,
    pub inputs: Vec<PortFacts>,
    pub outputs: Vec<PortFacts>,
    pub settings: Vec<String>,
}

pub fn type_label(port_type: PortType) -> &'static str {
    match port_type {
        PortType::Logic => "Logic",
        PortType::Phase => "Phase",
        PortType::Untyped => "Number",
        PortType::Any => "Any",
        PortType::Color => "Color",
        PortType::Position => "Position",
        PortType::Palette => "Palette",
        PortType::Gradient => "Gradient",
    }
}

/// The text of a port, written or made up. `None` when nobody wrote one (a
/// port of the node's own that neither the node nor the shared list knows).
pub fn port_text(lib: &Library, type_name: &str, side: Side, port: &PortFacts) -> Option<String> {
    match &port.source {
        PortSource::Own => lib.port_text(type_name, side, &port.name).map(str::to_string),
        PortSource::Setting(setting) => Some(match lib.setting_text(type_name, setting) {
            Some(text) => format!("The setting {setting} as an input: {text}"),
            None => format!("The setting {setting} as an input. A wire into it sets the value."),
        }),
        PortSource::SnapshotSelect => lib.port_text(type_name, side, SELECT_NAME).map(str::to_string),
        PortSource::SnapshotFade => lib.port_text(type_name, side, FADE_NAME).map(str::to_string),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortEntry {
    /// Position in the node's port list, which is where its dot is.
    pub index: usize,
    pub name: String,
    pub port_type: PortType,
    pub lanes: usize,
    /// Empty when nobody wrote one.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingEntry {
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Topic(String),
    Node(String),
}

/// A button of the "See also" row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeeLink {
    pub label: String,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodePage {
    pub type_name: String,
    pub title: String,
    pub category: String,
    pub lead: Vec<Block>,
    pub why: Vec<Block>,
    pub how: Vec<String>,
    pub inputs: Vec<PortEntry>,
    pub outputs: Vec<PortEntry>,
    pub settings: Vec<SettingEntry>,
    pub see: Vec<SeeLink>,
    /// False when the node has no entry yet and the page is made from its
    /// description and the shared texts.
    pub written: bool,
}

fn ports(lib: &Library, type_name: &str, side: Side, list: &[PortFacts]) -> Vec<PortEntry> {
    list.iter()
        .enumerate()
        .map(|(index, p)| PortEntry {
            index,
            name: p.name.clone(),
            port_type: p.port_type,
            lanes: p.lanes,
            text: port_text(lib, type_name, side, p).unwrap_or_default(),
        })
        .collect()
}

/// Turns the names of a `## See` list into buttons: a topic id or a node
/// type. What is neither is left out, so the page never has a dead button
/// (the coverage test is what tells the writer).
pub fn see_links(lib: &Library, names: &[String], node_exists: &dyn Fn(&str) -> bool) -> Vec<SeeLink> {
    names
        .iter()
        .filter_map(|name| {
            if let Some(topic) = lib.topic(name) {
                Some(SeeLink { label: topic.title.clone(), target: Target::Topic(topic.id.clone()) })
            } else if node_exists(name) {
                Some(SeeLink { label: name.clone(), target: Target::Node(name.clone()) })
            } else {
                None
            }
        })
        .collect()
}

pub fn node_page(lib: &Library, facts: &NodeFacts, node_exists: &dyn Fn(&str) -> bool) -> NodePage {
    let help = lib.node(&facts.type_name);
    let name = &facts.type_name;
    let lead = match help {
        Some(h) if !h.lead.is_empty() => h.lead.clone(),
        _ if !facts.description.is_empty() => vec![Block::Paragraph(facts.description.clone())],
        _ => vec![Block::Paragraph("Nobody has written a help text for this node yet.".to_string())],
    };
    let settings = facts
        .settings
        .iter()
        .map(|s| SettingEntry { name: s.clone(), text: lib.setting_text(name, s).unwrap_or_default().to_string() })
        .collect();
    NodePage {
        type_name: facts.type_name.clone(),
        title: facts.title.clone(),
        category: facts.category.clone(),
        lead,
        why: help.map(|h| h.why.clone()).unwrap_or_default(),
        how: help.map(|h| h.how.clone()).unwrap_or_default(),
        inputs: ports(lib, name, Side::Input, &facts.inputs),
        outputs: ports(lib, name, Side::Output, &facts.outputs),
        settings,
        see: help.map(|h| see_links(lib, &h.see, node_exists)).unwrap_or_default(),
        written: help.is_some(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopicPage {
    pub id: String,
    pub title: String,
    pub lead: Vec<Block>,
    pub sections: Vec<TopicSection>,
    pub see: Vec<SeeLink>,
}

pub fn topic_page(lib: &Library, id: &str, node_exists: &dyn Fn(&str) -> bool) -> Option<TopicPage> {
    let t = lib.topic(id)?;
    Some(TopicPage {
        id: t.id.clone(),
        title: t.title.clone(),
        lead: t.lead.clone(),
        sections: t.sections.clone(),
        see: see_links(lib, &t.see, node_exists),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexNode {
    pub type_name: String,
    /// Whether the node has a help entry.
    pub written: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexPage {
    pub topics: Vec<(String, String)>,
    pub categories: Vec<(String, Vec<IndexNode>)>,
}

/// The topic index: every topic, then the node types by category in the order
/// `nodes` (category, type name) lists them.
pub fn index_page(lib: &Library, nodes: &[(String, String)]) -> IndexPage {
    let mut categories: Vec<(String, Vec<IndexNode>)> = Vec::new();
    for (category, type_name) in nodes {
        let entry = IndexNode { type_name: type_name.clone(), written: lib.node(type_name).is_some() };
        match categories.iter_mut().find(|(c, _)| c == category) {
            Some((_, list)) => list.push(entry),
            None => categories.push((category.clone(), vec![entry])),
        }
    }
    IndexPage { topics: lib.topics().iter().map(|t| (t.id.clone(), t.title.clone())).collect(), categories }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\
# Ports
- trigger: Common trigger.
- in N: Common numbered.
- Snapshot select: Picks the snapshot.

# Settings
- Rate: Common rate.

# Node: Thing
It is a thing.

## Why
To have a thing.

## How
- Use it.

## Inputs
- in 1: Own first.

## Outputs
- out: Own out.

## Settings
- Mode: Own mode.

## See
- bus
- Other
- Nowhere

# Topic: bus | Buses
A bus.
";

    fn lib() -> Library {
        let (lib, errors) = Library::build(&[("t.txt", TEXT)]);
        assert!(errors.is_empty(), "{errors:?}");
        lib
    }

    fn port(name: &str, source: PortSource) -> PortFacts {
        PortFacts { name: name.into(), port_type: PortType::Untyped, lanes: 1, source }
    }

    fn facts(type_name: &str) -> NodeFacts {
        NodeFacts {
            type_name: type_name.into(),
            title: type_name.into(),
            category: "Math".into(),
            description: "The description.".into(),
            inputs: vec![
                port("in 1", PortSource::Own),
                port("in 2", PortSource::Own),
                port("trigger", PortSource::Own),
                port("Mode", PortSource::Setting("Mode".into())),
                port("Rate", PortSource::Setting("Rate".into())),
                port("Odd", PortSource::Setting("Odd".into())),
                port("Snapshot select", PortSource::SnapshotSelect),
                port("Snapshot fade", PortSource::SnapshotFade),
                port("mystery", PortSource::Own),
            ],
            outputs: vec![port("out", PortSource::Own)],
            settings: vec!["Mode".into(), "Rate".into(), "Odd".into()],
        }
    }

    fn exists(name: &str) -> bool {
        name == "Other"
    }

    #[test]
    fn a_written_node_page_has_the_entry_texts() {
        let page = node_page(&lib(), &facts("Thing"), &exists);
        assert!(page.written);
        assert_eq!(page.lead, vec![Block::Paragraph("It is a thing.".into())]);
        assert_eq!(page.why, vec![Block::Paragraph("To have a thing.".into())]);
        assert_eq!(page.how, vec!["Use it."]);
        assert_eq!(page.category, "Math");
    }

    #[test]
    fn every_port_gets_a_block_with_its_index_and_the_most_specific_text() {
        let page = node_page(&lib(), &facts("Thing"), &exists);
        let texts: Vec<(usize, &str, &str)> = page.inputs.iter().map(|p| (p.index, p.name.as_str(), p.text.as_str())).collect();
        assert_eq!(texts[0], (0, "in 1", "Own first."));
        assert_eq!(texts[1], (1, "in 2", "Common numbered."));
        assert_eq!(texts[2], (2, "trigger", "Common trigger."));
        assert_eq!(texts[8], (8, "mystery", ""), "no text: an empty one, the view says so");
        assert_eq!(page.outputs[0].text, "Own out.");
    }

    #[test]
    fn a_promoted_port_says_it_is_a_setting_and_quotes_the_setting() {
        let page = node_page(&lib(), &facts("Thing"), &exists);
        assert_eq!(page.inputs[3].text, "The setting Mode as an input: Own mode.");
        assert_eq!(page.inputs[4].text, "The setting Rate as an input: Common rate.", "the shared setting text counts");
        assert_eq!(page.inputs[5].text, "The setting Odd as an input. A wire into it sets the value.");
    }

    #[test]
    fn the_snapshot_ports_use_the_shared_text() {
        let page = node_page(&lib(), &facts("Thing"), &exists);
        assert_eq!(page.inputs[6].text, "Picks the snapshot.");
        assert_eq!(page.inputs[7].text, "", "no shared text for fade in this test library");
    }

    #[test]
    fn settings_are_listed_in_the_order_given_with_texts_when_there_are_some() {
        let page = node_page(&lib(), &facts("Thing"), &exists);
        let got: Vec<(&str, &str)> = page.settings.iter().map(|s| (s.name.as_str(), s.text.as_str())).collect();
        assert_eq!(got, vec![("Mode", "Own mode."), ("Rate", "Common rate."), ("Odd", "")]);
    }

    #[test]
    fn see_also_resolves_topics_and_nodes_and_drops_the_rest() {
        let page = node_page(&lib(), &facts("Thing"), &exists);
        assert_eq!(
            page.see,
            vec![
                SeeLink { label: "Buses".into(), target: Target::Topic("bus".into()) },
                SeeLink { label: "Other".into(), target: Target::Node("Other".into()) },
            ]
        );
    }

    #[test]
    fn a_node_without_an_entry_falls_back_to_its_description_and_the_shared_texts() {
        let page = node_page(&lib(), &facts("Unwritten"), &exists);
        assert!(!page.written);
        assert_eq!(page.lead, vec![Block::Paragraph("The description.".into())]);
        assert!(page.why.is_empty() && page.how.is_empty() && page.see.is_empty());
        assert_eq!(page.inputs[2].text, "Common trigger.");
        assert_eq!(page.inputs.len(), 9, "all ports are listed");
        assert_eq!(page.settings[1].text, "Common rate.");
    }

    #[test]
    fn a_node_with_nothing_at_all_still_has_a_lead() {
        let mut f = facts("Unwritten");
        f.description.clear();
        let page = node_page(&lib(), &f, &exists);
        assert_eq!(page.lead, vec![Block::Paragraph("Nobody has written a help text for this node yet.".into())]);
    }

    #[test]
    fn a_topic_page_and_a_missing_one() {
        let p = topic_page(&lib(), "bus", &exists).unwrap();
        assert_eq!(p.title, "Buses");
        assert!(topic_page(&lib(), "nope", &exists).is_none());
    }

    #[test]
    fn the_index_groups_nodes_by_category_in_the_order_given() {
        let nodes = vec![
            ("Math".to_string(), "Thing".to_string()),
            ("Signal".to_string(), "LFO".to_string()),
            ("Math".to_string(), "Add".to_string()),
        ];
        let index = index_page(&lib(), &nodes);
        assert_eq!(index.topics, vec![("bus".to_string(), "Buses".to_string())]);
        assert_eq!(index.categories.len(), 2);
        assert_eq!(index.categories[0].0, "Math");
        assert_eq!(
            index.categories[0].1,
            vec![
                IndexNode { type_name: "Thing".into(), written: true },
                IndexNode { type_name: "Add".into(), written: false }
            ]
        );
    }

    #[test]
    fn type_labels_use_the_user_facing_names() {
        assert_eq!(type_label(PortType::Untyped), "Number");
        assert_eq!(type_label(PortType::Phase), "Phase");
    }
}
