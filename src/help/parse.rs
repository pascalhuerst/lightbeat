//! The help file format. See `help/` and the "Help" section of CLAUDE.md.
//!
//! ```text
//! # Node: LFO                 one entry per node type (the name as in node_table())
//! Lead paragraph.
//!
//! ## Why                      Why, How, Inputs, Outputs, Settings, See
//! ...
//!
//! # Topic: bus | Buses        one entry per concept: an id and a title
//! Lead paragraph.
//!
//! ## Any heading
//! Paragraphs and `- ` bullets.
//!
//! # Ports                     shared texts (help/common.txt), `- name: text`
//! # Settings
//! ```
//!
//! Every mistake in a file becomes a `ParseError` with the file and the line,
//! and all of them are collected, so one test run lists everything a writer has
//! to fix.

use std::collections::HashMap;
use std::fmt;

use super::markup;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub file: String,
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(String),
    Bullets(Vec<String>),
}

/// A `- name: text` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeHelp {
    pub type_name: String,
    pub lead: Vec<Block>,
    pub why: Vec<Block>,
    pub how: Vec<String>,
    pub inputs: Vec<Item>,
    pub outputs: Vec<Item>,
    pub settings: Vec<Item>,
    pub see: Vec<String>,
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopicSection {
    pub heading: String,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    pub id: String,
    pub title: String,
    pub lead: Vec<Block>,
    pub sections: Vec<TopicSection>,
    pub see: Vec<String>,
    pub file: String,
    pub line: usize,
}

/// The ports and settings whose meaning does not depend on the node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Common {
    pub ports: Vec<Item>,
    pub settings: Vec<Item>,
}

#[derive(Debug, Default)]
struct Parsed {
    nodes: Vec<NodeHelp>,
    topics: Vec<Topic>,
    common: Common,
}

enum Head {
    Node(String),
    Topic { id: String, title: String },
    Ports,
    Settings,
}

type Lines = Vec<(usize, String)>;

struct RawSection {
    heading: String,
    line: usize,
    lines: Lines,
}

struct RawEntry {
    head: Head,
    line: usize,
    lead: Lines,
    sections: Vec<RawSection>,
}

struct Ctx<'a> {
    file: &'a str,
    errors: Vec<ParseError>,
}

impl Ctx<'_> {
    fn err(&mut self, line: usize, message: impl Into<String>) {
        self.errors.push(ParseError { file: self.file.to_string(), line, message: message.into() });
    }

    /// A text with a lone `*` or backtick would be drawn wrongly; say so now.
    fn check_markup(&mut self, line: usize, text: &str) {
        if !markup::is_balanced(text) {
            self.err(line, format!("a `*` or a backtick has no partner in \"{text}\" (write \\* or \\` for the character itself)"));
        }
    }
}

fn is_kebab(id: &str) -> bool {
    !id.is_empty()
        && id.split('-').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
}

fn parse_head(ctx: &mut Ctx, line: usize, text: &str) -> Option<Head> {
    let text = text.trim();
    if let Some(name) = text.strip_prefix("Node:") {
        let name = name.trim();
        if name.is_empty() {
            ctx.err(line, "`# Node:` needs the node's type name");
            return None;
        }
        return Some(Head::Node(name.to_string()));
    }
    if let Some(rest) = text.strip_prefix("Topic:") {
        let Some((id, title)) = rest.split_once('|') else {
            ctx.err(line, "`# Topic:` needs an id and a title: `# Topic: bus | Buses`");
            return None;
        };
        let (id, title) = (id.trim(), title.trim());
        if !is_kebab(id) {
            ctx.err(line, format!("topic id \"{id}\" must be kebab-case (lowercase letters, digits and single hyphens)"));
            return None;
        }
        if title.is_empty() {
            ctx.err(line, "the topic has no title after the `|`");
            return None;
        }
        return Some(Head::Topic { id: id.to_string(), title: title.to_string() });
    }
    match text {
        "Ports" => Some(Head::Ports),
        "Settings" => Some(Head::Settings),
        _ => {
            ctx.err(
                line,
                format!("unknown heading \"# {text}\"; expected `# Node: <type name>`, `# Topic: <id> | <title>`, `# Ports` or `# Settings`"),
            );
            None
        }
    }
}

/// Cuts a file into entries and their sections; the content stays raw.
fn split(ctx: &mut Ctx, text: &str) -> Vec<RawEntry> {
    let mut entries: Vec<RawEntry> = Vec::new();
    // False after a heading that failed: its lines are skipped, not misread.
    let mut skipping = false;
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let l = raw.trim_end();
        if let Some(rest) = l.strip_prefix("## ").or(if l == "##" { Some("") } else { None }) {
            let heading = rest.trim();
            if skipping {
                continue;
            }
            match entries.last_mut() {
                None => ctx.err(line, "a `##` section before any `#` entry"),
                Some(_) if heading.is_empty() => ctx.err(line, "a `##` section needs a name"),
                Some(entry) => entry.sections.push(RawSection { heading: heading.to_string(), line, lines: Vec::new() }),
            }
        } else if l.starts_with("###") {
            ctx.err(line, "only `#` and `##` headings exist");
        } else if let Some(rest) = l.strip_prefix("# ") {
            match parse_head(ctx, line, rest) {
                Some(head) => {
                    skipping = false;
                    entries.push(RawEntry { head, line, lead: Vec::new(), sections: Vec::new() });
                }
                None => skipping = true,
            }
        } else if l.starts_with('#') {
            ctx.err(line, "a heading needs a space after the `#`");
        } else if skipping {
            continue;
        } else if let Some(entry) = entries.last_mut() {
            match entry.sections.last_mut() {
                Some(section) => section.lines.push((line, l.to_string())),
                None => entry.lead.push((line, l.to_string())),
            }
        } else if !l.trim().is_empty() {
            ctx.err(line, "text before the first `#` heading");
        }
    }
    entries
}

enum RawBlock {
    Paragraph(usize, String),
    Bullets(Vec<(usize, String)>),
}

/// Paragraphs (separated by blank lines) and bullet lists. A line that
/// follows a bullet without a blank line continues that bullet, so a long
/// bullet can be wrapped in the file.
fn raw_blocks(lines: &Lines) -> Vec<RawBlock> {
    let mut out = Vec::new();
    let mut paragraph: Option<(usize, String)> = None;
    let mut bullets: Vec<(usize, String)> = Vec::new();
    for (line, l) in lines {
        let t = l.trim();
        let bullet = t.strip_prefix("- ").or(if t == "-" { Some("") } else { None });
        if t.is_empty() {
            if let Some((n, p)) = paragraph.take() {
                out.push(RawBlock::Paragraph(n, p));
            }
            if !bullets.is_empty() {
                out.push(RawBlock::Bullets(std::mem::take(&mut bullets)));
            }
        } else if let Some(text) = bullet {
            if let Some((n, p)) = paragraph.take() {
                out.push(RawBlock::Paragraph(n, p));
            }
            bullets.push((*line, text.trim().to_string()));
        } else if let Some(last) = bullets.last_mut() {
            last.1.push(' ');
            last.1.push_str(t);
        } else if let Some((_, p)) = paragraph.as_mut() {
            p.push(' ');
            p.push_str(t);
        } else {
            paragraph = Some((*line, t.to_string()));
        }
    }
    if let Some((n, p)) = paragraph {
        out.push(RawBlock::Paragraph(n, p));
    }
    if !bullets.is_empty() {
        out.push(RawBlock::Bullets(bullets));
    }
    out
}

fn blocks(ctx: &mut Ctx, lines: &Lines) -> Vec<Block> {
    let mut out = Vec::new();
    for block in raw_blocks(lines) {
        match block {
            RawBlock::Paragraph(line, text) => {
                ctx.check_markup(line, &text);
                out.push(Block::Paragraph(text));
            }
            RawBlock::Bullets(items) => {
                let mut texts = Vec::new();
                for (line, text) in items {
                    if text.is_empty() {
                        ctx.err(line, "an empty bullet");
                        continue;
                    }
                    ctx.check_markup(line, &text);
                    texts.push(text);
                }
                if !texts.is_empty() {
                    out.push(Block::Bullets(texts));
                }
            }
        }
    }
    out
}

/// The bullets of a section that takes nothing else (How, See, the item lists).
fn bullets_only(ctx: &mut Ctx, section: &str, lines: &Lines) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for block in raw_blocks(lines) {
        match block {
            RawBlock::Paragraph(line, text) => {
                ctx.err(line, format!("{section} takes `- ` bullets only, found the text \"{text}\""));
            }
            RawBlock::Bullets(items) => {
                for (line, text) in items {
                    if text.is_empty() {
                        ctx.err(line, "an empty bullet");
                    } else {
                        ctx.check_markup(line, &text);
                        out.push((line, text));
                    }
                }
            }
        }
    }
    out
}

fn texts(ctx: &mut Ctx, section: &str, lines: &Lines) -> Vec<String> {
    bullets_only(ctx, section, lines).into_iter().map(|(_, t)| t).collect()
}

/// A name and its text: the name ends at the first `: `, unless it is written
/// in backticks, which is how a name that holds a `: ` itself is given
/// (the Audio Input's `Clock: beat`).
fn name_and_text(text: &str) -> Option<(&str, &str)> {
    match text.strip_prefix('`') {
        Some(rest) => rest.split_once("`: "),
        None => text.split_once(": "),
    }
}

/// `- name: text` lines.
fn items(ctx: &mut Ctx, section: &str, lines: &Lines) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for (line, text) in bullets_only(ctx, section, lines) {
        let Some((name, body)) = name_and_text(&text) else {
            ctx.err(line, format!("{section} lines look like `- name: text`, found \"{text}\""));
            continue;
        };
        let (name, body) = (name.trim(), body.trim());
        if name.is_empty() || body.is_empty() {
            ctx.err(line, format!("{section} lines need both a name and a text, found \"{text}\""));
            continue;
        }
        if out.iter().any(|i| i.name == name) {
            ctx.err(line, format!("\"{name}\" is listed twice under {section}"));
            continue;
        }
        out.push(Item { name: name.to_string(), text: body.to_string() });
    }
    out
}

const NODE_SECTIONS: &str = "Why, How, Inputs, Outputs, Settings, See";

fn node_entry(ctx: &mut Ctx, name: String, entry: RawEntry) -> NodeHelp {
    let mut node = NodeHelp {
        type_name: name,
        lead: blocks(ctx, &entry.lead),
        why: Vec::new(),
        how: Vec::new(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        settings: Vec::new(),
        see: Vec::new(),
        file: ctx.file.to_string(),
        line: entry.line,
    };
    let mut seen: Vec<String> = Vec::new();
    for section in &entry.sections {
        if seen.contains(&section.heading) {
            ctx.err(section.line, format!("the section \"{}\" appears twice in this entry", section.heading));
            continue;
        }
        seen.push(section.heading.clone());
        match section.heading.as_str() {
            "Why" => node.why = blocks(ctx, &section.lines),
            "How" => node.how = texts(ctx, "How", &section.lines),
            "Inputs" => node.inputs = items(ctx, "Inputs", &section.lines),
            "Outputs" => node.outputs = items(ctx, "Outputs", &section.lines),
            "Settings" => node.settings = items(ctx, "Settings", &section.lines),
            "See" => node.see = texts(ctx, "See", &section.lines),
            other => ctx.err(section.line, format!("a node entry has no section \"{other}\" (allowed: {NODE_SECTIONS})")),
        }
    }
    node
}

fn topic_entry(ctx: &mut Ctx, id: String, title: String, entry: RawEntry) -> Topic {
    let mut topic = Topic {
        id,
        title,
        lead: blocks(ctx, &entry.lead),
        sections: Vec::new(),
        see: Vec::new(),
        file: ctx.file.to_string(),
        line: entry.line,
    };
    let mut saw_see = false;
    for section in &entry.sections {
        if section.heading == "See" {
            if saw_see {
                ctx.err(section.line, "the section \"See\" appears twice in this entry");
            }
            saw_see = true;
            topic.see = texts(ctx, "See", &section.lines);
        } else {
            topic.sections.push(TopicSection { heading: section.heading.clone(), blocks: blocks(ctx, &section.lines) });
        }
    }
    topic
}

fn common_list(ctx: &mut Ctx, what: &str, entry: &RawEntry) -> Vec<Item> {
    if let Some(section) = entry.sections.first() {
        ctx.err(section.line, format!("`# {what}` has no `##` sections, only `- name: text` lines"));
    }
    items(ctx, what, &entry.lead)
}

fn parse_file(file: &str, text: &str) -> (Parsed, Vec<ParseError>) {
    let mut ctx = Ctx { file, errors: Vec::new() };
    let mut parsed = Parsed::default();
    for entry in split(&mut ctx, text) {
        match &entry.head {
            Head::Node(name) => {
                let name = name.clone();
                let node = node_entry(&mut ctx, name, entry);
                parsed.nodes.push(node);
            }
            Head::Topic { id, title } => {
                let (id, title) = (id.clone(), title.clone());
                let topic = topic_entry(&mut ctx, id, title, entry);
                parsed.topics.push(topic);
            }
            Head::Ports => {
                let list = common_list(&mut ctx, "Ports", &entry);
                parsed.common.ports.extend(list);
            }
            Head::Settings => {
                let list = common_list(&mut ctx, "Settings", &entry);
                parsed.common.settings.extend(list);
            }
        }
    }
    (parsed, ctx.errors)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Input,
    Output,
}

/// `in 3` is an instance of the pattern `in N`.
pub fn numbered_pattern(name: &str) -> Option<String> {
    let (head, tail) = name.rsplit_once(' ')?;
    (!head.is_empty() && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())).then(|| format!("{head} N"))
}

/// `Clock 2: beat` is the port `Clock: beat` of a second analyzer of a kind.
pub fn unnumbered_prefix(name: &str) -> Option<String> {
    let (head, tail) = name.split_once(": ")?;
    let (kind, number) = head.rsplit_once(' ')?;
    (!kind.is_empty() && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then(|| format!("{kind}: {tail}"))
}

fn find<'a>(list: &'a [Item], name: &str) -> Option<&'a str> {
    list.iter().find(|i| i.name == name).map(|i| i.text.as_str())
}

/// The node's own entry for `name`, its own pattern, the common entry, the
/// common pattern: the most specific text wins.
fn lookup<'a>(own: &'a [Item], common: &'a [Item], name: &str) -> Option<&'a str> {
    let pattern = numbered_pattern(name).or_else(|| unnumbered_prefix(name));
    let by_pattern = |list: &'a [Item]| pattern.as_deref().and_then(|p| find(list, p));
    find(own, name).or_else(|| by_pattern(own)).or_else(|| find(common, name)).or_else(|| by_pattern(common))
}

/// Everything in `help/`, parsed once.
#[derive(Debug, Default)]
pub struct Library {
    nodes: Vec<NodeHelp>,
    topics: Vec<Topic>,
    common: Common,
    node_index: HashMap<String, usize>,
    topic_index: HashMap<String, usize>,
}

impl Library {
    /// Parses `files` (name, text). Whatever parses is in the library even
    /// when other parts do not; the errors say what is missing.
    pub fn build(files: &[(&str, &str)]) -> (Library, Vec<ParseError>) {
        let mut lib = Library::default();
        let mut errors = Vec::new();
        for (file, text) in files {
            let (parsed, mut errs) = parse_file(file, text);
            errors.append(&mut errs);
            for node in parsed.nodes {
                match lib.node_index.get(&node.type_name) {
                    Some(&first) => errors.push(ParseError {
                        file: node.file.clone(),
                        line: node.line,
                        message: format!(
                            "a second entry for the node \"{}\" (the first is at {}:{})",
                            node.type_name, lib.nodes[first].file, lib.nodes[first].line
                        ),
                    }),
                    None => {
                        lib.node_index.insert(node.type_name.clone(), lib.nodes.len());
                        lib.nodes.push(node);
                    }
                }
            }
            for topic in parsed.topics {
                match lib.topic_index.get(&topic.id) {
                    Some(&first) => errors.push(ParseError {
                        file: topic.file.clone(),
                        line: topic.line,
                        message: format!(
                            "a second topic with the id \"{}\" (the first is at {}:{})",
                            topic.id, lib.topics[first].file, lib.topics[first].line
                        ),
                    }),
                    None => {
                        lib.topic_index.insert(topic.id.clone(), lib.topics.len());
                        lib.topics.push(topic);
                    }
                }
            }
            for (what, from, into) in [
                ("Ports", parsed.common.ports, &mut lib.common.ports),
                ("Settings", parsed.common.settings, &mut lib.common.settings),
            ] {
                for item in from {
                    if into.iter().any(|i| i.name == item.name) {
                        errors.push(ParseError {
                            file: file.to_string(),
                            line: 1,
                            message: format!("\"{}\" is listed twice under the common {what}", item.name),
                        });
                    } else {
                        into.push(item);
                    }
                }
            }
        }
        (lib, errors)
    }

    #[cfg(test)]
    pub fn nodes(&self) -> &[NodeHelp] {
        &self.nodes
    }

    pub fn topics(&self) -> &[Topic] {
        &self.topics
    }

    pub fn node(&self, type_name: &str) -> Option<&NodeHelp> {
        self.node_index.get(type_name).map(|&i| &self.nodes[i])
    }

    pub fn topic(&self, id: &str) -> Option<&Topic> {
        self.topic_index.get(id).map(|&i| &self.topics[i])
    }

    /// The text of a port of `type_name`: its own entry, then the shared ones.
    pub fn port_text(&self, type_name: &str, side: Side, name: &str) -> Option<&str> {
        let own: &[Item] = match (self.node(type_name), side) {
            (Some(n), Side::Input) => &n.inputs,
            (Some(n), Side::Output) => &n.outputs,
            (None, _) => &[],
        };
        lookup(own, &self.common.ports, name)
    }

    pub fn setting_text(&self, type_name: &str, name: &str) -> Option<&str> {
        let own: &[Item] = self.node(type_name).map(|n| n.settings.as_slice()).unwrap_or(&[]);
        lookup(own, &self.common.settings, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(text: &str) -> (Library, Vec<ParseError>) {
        Library::build(&[("t.txt", text)])
    }

    fn ok(text: &str) -> Library {
        let (lib, errors) = build(text);
        assert!(errors.is_empty(), "{}", errors.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n"));
        lib
    }

    fn messages(text: &str) -> Vec<String> {
        build(text).1.iter().map(|e| e.to_string()).collect()
    }

    const NODE: &str = "\
# Node: LFO
Free-running oscillator.
It repeats.

## Why
First paragraph
over two lines.

Second paragraph.

## How
- Wire it to a *fader*.
- Second hint that is
  wrapped in the file.

## Inputs
- trigger: Restarts it.
- in 1: The first one.

## Outputs
- out: The wave, -1 to 1.

## Settings
- Rate: How fast, in `Hz`.

## See
- phase
- Bus Merge
";

    #[test]
    fn a_node_entry_is_read_section_by_section() {
        let lib = ok(NODE);
        let n = lib.node("LFO").unwrap();
        assert_eq!(n.lead, vec![Block::Paragraph("Free-running oscillator. It repeats.".into())]);
        assert_eq!(
            n.why,
            vec![Block::Paragraph("First paragraph over two lines.".into()), Block::Paragraph("Second paragraph.".into())]
        );
        assert_eq!(n.how, vec!["Wire it to a *fader*.", "Second hint that is wrapped in the file."]);
        assert_eq!(n.inputs.len(), 2);
        assert_eq!(n.inputs[0], Item { name: "trigger".into(), text: "Restarts it.".into() });
        assert_eq!(n.outputs[0].name, "out");
        assert_eq!(n.settings[0].text, "How fast, in `Hz`.");
        assert_eq!(n.see, vec!["phase", "Bus Merge"]);
        assert_eq!((n.file.as_str(), n.line), ("t.txt", 1));
    }

    #[test]
    fn a_topic_keeps_its_sections_in_order_with_bullets() {
        let lib = ok("\
# Topic: bus | Buses
A wire with many lanes.

## What it is for
Text.
- one
- two

More text.

## Second
Words.

## See
- subgraph
");
        let t = lib.topic("bus").unwrap();
        assert_eq!(t.title, "Buses");
        assert_eq!(t.sections.len(), 2);
        assert_eq!(t.sections[0].heading, "What it is for");
        assert_eq!(
            t.sections[0].blocks,
            vec![
                Block::Paragraph("Text.".into()),
                Block::Bullets(vec!["one".into(), "two".into()]),
                Block::Paragraph("More text.".into())
            ]
        );
        assert_eq!(t.see, vec!["subgraph"]);
    }

    #[test]
    fn many_entries_in_one_file() {
        let lib = ok("# Node: A\nLead.\n\n# Topic: b | B\nLead.\n\n# Node: C\nLead.\n");
        assert_eq!(lib.nodes().len(), 2);
        assert_eq!(lib.topics().len(), 1);
        assert!(lib.node("C").is_some());
    }

    #[test]
    fn common_lists_are_read_and_merged_across_files() {
        let (lib, errors) = Library::build(&[
            ("a.txt", "# Ports\n- in: The input.\n- in N: One of several.\n\n# Settings\n- Rate: Speed.\n"),
            ("b.txt", "# Ports\n- out: The output.\n"),
        ]);
        assert!(errors.is_empty());
        assert_eq!(lib.port_text("Nobody", Side::Input, "in"), Some("The input."));
        assert_eq!(lib.port_text("Nobody", Side::Output, "out"), Some("The output."));
        assert_eq!(lib.setting_text("Nobody", "Rate"), Some("Speed."));
    }

    #[test]
    fn lookup_goes_from_the_nodes_own_entry_to_the_shared_one() {
        let (lib, errors) = Library::build(&[
            (
                "c.txt",
                "# Ports\n- in: Common in.\n- in N: Common numbered.\n- out: Common out.\n\n# Settings\n- Rate: Common rate.\n",
            ),
            (
                "n.txt",
                "# Node: X\nLead.\n\n## Inputs\n- in: Own in.\n- in 2: Own second.\n- gate N: Own gate.\n\n## Settings\n- Rate: Own rate.\n",
            ),
        ]);
        assert!(errors.is_empty());
        assert_eq!(lib.port_text("X", Side::Input, "in"), Some("Own in."));
        assert_eq!(lib.port_text("X", Side::Input, "in 2"), Some("Own second."));
        assert_eq!(lib.port_text("X", Side::Input, "in 3"), Some("Common numbered."), "no own pattern, so the common one");
        assert_eq!(lib.port_text("X", Side::Input, "gate 7"), Some("Own gate."), "own pattern");
        assert_eq!(lib.port_text("X", Side::Output, "out"), Some("Common out."), "the node lists no outputs");
        assert_eq!(lib.port_text("X", Side::Output, "in"), Some("Common in."), "shared texts are not tied to a side");
        assert_eq!(lib.port_text("X", Side::Input, "nothing"), None);
        assert_eq!(lib.setting_text("X", "Rate"), Some("Own rate."));
        assert_eq!(lib.setting_text("Y", "Rate"), Some("Common rate."));
    }

    #[test]
    fn numbered_names_map_to_their_pattern() {
        assert_eq!(unnumbered_prefix("Clock 2: beat").as_deref(), Some("Clock: beat"));
        assert_eq!(unnumbered_prefix("Clock: beat"), None);
        assert_eq!(unnumbered_prefix("in 3"), None);
        assert_eq!(name_and_text("`Clock: beat`: A pulse."), Some(("Clock: beat", "A pulse.")));
        assert_eq!(name_and_text("out: The wave: -1 to 1."), Some(("out", "The wave: -1 to 1.")));
        assert_eq!(name_and_text("`unclosed: text"), None);
        assert_eq!(numbered_pattern("in 3").as_deref(), Some("in N"));
        assert_eq!(numbered_pattern("Pos 12").as_deref(), Some("Pos N"));
        assert_eq!(numbered_pattern("in"), None);
        assert_eq!(numbered_pattern("in N"), None);
        assert_eq!(numbered_pattern("16th phase"), None);
        assert_eq!(numbered_pattern("a b"), None);
    }

    #[test]
    fn errors_name_the_file_and_the_line() {
        let e = messages("# Node: A\nLead.\n\n## Inputs\n- broken\n");
        assert_eq!(e.len(), 1);
        assert!(e[0].starts_with("t.txt:5: "), "{}", e[0]);
        assert!(e[0].contains("`- name: text`"));
    }

    #[test]
    fn mistakes_are_all_collected() {
        let e = messages(
            "stray\n# Node:\n# Topic: Bad Id | T\n# Whatever\n#Node: x\n# Node: A\n## Bogus\n## Why\n## Why\n### deep\n",
        );
        let joined = e.join("\n");
        assert!(joined.contains("t.txt:1: text before the first"), "{joined}");
        assert!(joined.contains("t.txt:2: `# Node:` needs"), "{joined}");
        assert!(joined.contains("t.txt:3: topic id \"Bad Id\""), "{joined}");
        assert!(joined.contains("t.txt:4: unknown heading"), "{joined}");
        assert!(joined.contains("t.txt:5: a heading needs a space"), "{joined}");
        assert!(joined.contains("t.txt:7: a node entry has no section \"Bogus\""), "{joined}");
        assert!(joined.contains("t.txt:9: the section \"Why\" appears twice"), "{joined}");
        assert!(joined.contains("t.txt:10: only `#` and `##`"), "{joined}");
    }

    #[test]
    fn list_sections_refuse_prose_and_duplicates() {
        let e = messages("# Node: A\n\n## How\nPlain text.\n\n## Settings\n- a: x\n- a: y\n- : z\n");
        assert_eq!(e.len(), 3, "{e:?}");
        assert!(e[0].contains("t.txt:4") && e[0].contains("bullets only"));
        assert!(e[1].contains("t.txt:8") && e[1].contains("listed twice"));
        assert!(e[2].contains("t.txt:9"));
    }

    #[test]
    fn unbalanced_markup_is_an_error_but_escapes_are_fine() {
        let e = messages("# Node: A\nTwo * three.\n");
        assert_eq!(e.len(), 1);
        assert!(e[0].contains("t.txt:2") && e[0].contains("no partner"));
        assert!(messages("# Node: A\nTwo \\* three, `a * b`, *x*.\n").is_empty());
    }

    #[test]
    fn duplicate_entries_are_refused_with_the_place_of_the_first() {
        let (lib, errors) = Library::build(&[
            ("a.txt", "# Node: A\nOne.\n# Topic: t | T\nOne.\n"),
            ("b.txt", "\n# Node: A\nTwo.\n# Topic: t | T2\nTwo.\n"),
        ]);
        assert_eq!(errors.len(), 2);
        assert!(errors[0].to_string().starts_with("b.txt:2: ") && errors[0].message.contains("a.txt:1"));
        assert!(errors[1].message.contains("a.txt:3"));
        assert_eq!(lib.node("A").unwrap().lead, vec![Block::Paragraph("One.".into())], "the first one stays");
    }

    #[test]
    fn common_lists_take_no_sections() {
        let e = messages("# Ports\n- a: b\n## Oops\n");
        assert_eq!(e.len(), 1);
        assert!(e[0].contains("t.txt:3"));
    }

    #[test]
    fn crlf_and_trailing_spaces_do_not_matter() {
        let lib = ok("# Node: A  \r\nLead.  \r\n\r\n## How\r\n- hint \r\n");
        assert_eq!(lib.node("A").unwrap().how, vec!["hint"]);
    }

    #[test]
    fn kebab_ids() {
        assert!(is_kebab("port-types"));
        assert!(is_kebab("a1"));
        assert!(!is_kebab("Port"));
        assert!(!is_kebab("a--b"));
        assert!(!is_kebab("-a"));
        assert!(!is_kebab(""));
    }
}
