//! The contract for whoever writes help texts. Two kinds of test:
//!
//! * always on: the files parse, every `## See` target and every entry's name
//!   exists, and the nodes in `HELP_COMPLETE_CATEGORIES` / `HELP_COMPLETE_NODES`
//!   are completely documented;
//! * `help_is_complete_for_every_node` (ignored): the to-do list. It prints
//!   everything that is missing, for every node (or one category), in one go:
//!
//!   `cargo test help_is_complete -- --ignored --nocapture`
//!   `LIGHTBEAT_HELP_CATEGORY=math cargo test help_is_complete -- --ignored --nocapture`
//!
//! A category whose texts are all written goes into `HELP_COMPLETE_CATEGORIES`
//! so that it stays that way.

use std::collections::HashSet;

use crate::app::registry::{CATEGORIES, NodeContext, NodeDescriptor, node_table, test_context};
use crate::engine::types::{NodeId, new_shared_state};

use super::facts::facts_of;
use super::files;
use super::page::node_page;
use super::parse::{Block, Library};

/// Categories whose every node has a complete entry. Move a category here
/// when its file is done; the always-on test then holds it to it.
const HELP_COMPLETE_CATEGORIES: &[&str] = &[];

/// Nodes that are complete although their category is not yet.
const HELP_COMPLETE_NODES: &[&str] = &["LFO", "Fader", "Bus Merge", "Effect Stack", "Color Picker"];

/// What is missing for `desc`, one line per thing: `node | kind | name`.
fn missing(lib: &Library, desc: &NodeDescriptor, ctx: &NodeContext) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |kind: &str, name: &str| out.push(format!("{} | {} | {}", desc.name, kind, name));
    // Without an entry the ports and settings are listed too, so the writer
    // sees what the entry has to cover.
    match lib.node(desc.name) {
        None => add("entry", "no `# Node: ...` entry"),
        Some(entry) => {
            let empty = |blocks: &[Block]| blocks.iter().all(|b| matches!(b, Block::Paragraph(t) if t.trim().is_empty()));
            if entry.lead.is_empty() || empty(&entry.lead) {
                add("lead", "the text under the title");
            }
            if entry.why.is_empty() || empty(&entry.why) {
                add("section", "Why");
            }
            if entry.how.is_empty() {
                add("section", "How");
            }
        }
    }

    let widget = (desc.widget)(NodeId(1), new_shared_state(desc.channels.0, desc.channels.1), ctx);
    widget.apply_default_promoted();
    let engine = (desc.engine)(NodeId(0), ctx);
    let facts = facts_of(widget.as_ref(), desc.category, &engine.params(), true);
    let page = node_page(lib, &facts, &|_| false);
    for p in page.inputs.iter().filter(|p| p.text.is_empty()) {
        add("input", &p.name);
    }
    for p in page.outputs.iter().filter(|p| p.text.is_empty()) {
        add("output", &p.name);
    }
    for s in page.settings.iter().filter(|s| s.text.is_empty()) {
        add("setting", &s.name);
    }
    out
}

fn see_targets(lib: &Library) -> Vec<(String, String)> {
    let nodes = lib.nodes().iter().map(|n| (format!("{}:{}", n.file, n.line), n.see.clone()));
    let topics = lib.topics().iter().map(|t| (format!("{}:{}", t.file, t.line), t.see.clone()));
    nodes.chain(topics).flat_map(|(at, see)| see.into_iter().map(move |s| (at.clone(), s))).collect()
}

fn library() -> Library {
    let (lib, errors) = files::build();
    assert!(errors.is_empty(), "the help files have mistakes:\n{}", errors.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n"));
    lib
}

#[test]
fn the_help_files_parse() {
    library();
}

#[test]
fn every_file_is_listed_for_every_category() {
    let names: HashSet<&str> = files::FILES.iter().map(|(n, _)| *n).collect();
    assert!(names.contains("common.txt") && names.contains("topics.txt"));
    for category in CATEGORIES {
        let file = format!("nodes-{}.txt", category.to_lowercase());
        assert!(names.contains(file.as_str()), "{file} is not in help::files::FILES");
    }
    assert_eq!(names.len(), CATEGORIES.len() + 2, "a file that is neither a category nor common/topics");
}

#[test]
fn every_help_file_on_disk_is_listed() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("help");
    let listed: HashSet<&str> = files::FILES.iter().map(|(n, _)| *n).collect();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(listed.contains(name.as_str()), "help/{name} exists but is not in help::files::FILES");
    }
}

#[test]
fn entries_are_for_node_types_that_exist() {
    let lib = library();
    let types: HashSet<&str> = node_table().iter().map(|d| d.name).collect();
    let bad: Vec<String> = lib
        .nodes()
        .iter()
        .filter(|n| !types.contains(n.type_name.as_str()))
        .map(|n| format!("{}:{}: \"{}\" is not a node type in node_table()", n.file, n.line, n.type_name))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn every_see_target_is_a_topic_or_a_node_type() {
    let lib = library();
    let types: HashSet<&str> = node_table().iter().map(|d| d.name).collect();
    let bad: Vec<String> = see_targets(&lib)
        .into_iter()
        .filter(|(_, s)| lib.topic(s).is_none() && !types.contains(s.as_str()))
        .map(|(at, s)| format!("{at}: See \"{s}\" is neither a topic id nor a node type"))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_shared_texts_cover_the_snapshot_ports() {
    let lib = library();
    for name in [crate::engine::snapshots::SELECT_NAME, crate::engine::snapshots::FADE_NAME] {
        assert!(lib.port_text("", super::parse::Side::Input, name).is_some(), "common.txt has no port text for {name}");
    }
}

#[test]
fn the_nodes_declared_complete_are_complete() {
    let lib = library();
    let ctx = test_context();
    let mut problems = Vec::new();
    for desc in node_table() {
        let complete = HELP_COMPLETE_CATEGORIES.contains(&desc.category) || HELP_COMPLETE_NODES.contains(&desc.name);
        if complete {
            problems.extend(missing(&lib, &desc, &ctx));
        }
    }
    for name in HELP_COMPLETE_NODES {
        assert!(node_table().iter().any(|d| d.name == *name), "HELP_COMPLETE_NODES lists \"{name}\", which is not a node type");
    }
    assert!(problems.is_empty(), "help texts missing:\n{}", problems.join("\n"));
}

/// The to-do list. Prints every gap of every node, or of one category when
/// `LIGHTBEAT_HELP_CATEGORY` is set (any case), then fails if there is any.
#[test]
#[ignore = "the to-do list for the help writers: cargo test help_is_complete -- --ignored --nocapture"]
fn help_is_complete_for_every_node() {
    let lib = library();
    let ctx = test_context();
    let only = std::env::var("LIGHTBEAT_HELP_CATEGORY").ok().map(|c| c.to_lowercase());
    if let Some(c) = &only {
        assert!(CATEGORIES.iter().any(|k| k.to_lowercase() == *c), "LIGHTBEAT_HELP_CATEGORY={c} is not one of {CATEGORIES:?}");
    }
    let mut todo = Vec::new();
    let mut nodes = 0;
    for desc in node_table() {
        if only.as_ref().is_some_and(|c| desc.category.to_lowercase() != *c) {
            continue;
        }
        nodes += 1;
        todo.extend(missing(&lib, &desc, &ctx));
    }
    println!("node | what | name");
    for line in &todo {
        println!("{line}");
    }
    println!("{} gaps in {nodes} nodes", todo.len());
    assert!(todo.is_empty(), "{} help texts are missing (listed above)", todo.len());
}
