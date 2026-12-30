//! The format history of a project level: the project file, every subgraph's
//! inner graph and the graph of a macro.
//!
//! Wires are saved by port index, params by index, promoted inputs and
//! snapshot values by setting name and nodes by type name, so a change to any
//! of those in an existing node type needs a step here.
//!
//! 1: hardware nodes gained a leading "connected" output.
//! 2: Change Detect has its value first.
//! 3: Envelope and Transition have their signal first and the trigger after.
//! 4: the ports some nodes built themselves for "a wire overrides this
//!    setting" became promoted params.
//! 5: node types and settings carry their current names; Sin and Cos are LFOs.
//! 6: the Launchpad S, the groups and the banks gained a bus output.
//! 7: the XY Pad has one Position output instead of x and y.
//! 8: nothing (see `unchanged`).
//! 9: the Color Mixer is the Color Picker.
//! 10: writing to the fixtures moved from the Effect Stack to the Output node.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::{Schema, Step};

pub const SCHEMA: Schema = Schema {
    name: "project",
    baseline: 0,
    steps: &[
        Step { to: 1, apply: shift_outputs_past_the_status_port },
        Step { to: 2, apply: change_detect_value_first },
        Step { to: 3, apply: signal_before_trigger },
        Step { to: 4, apply: override_ports_to_promoted },
        Step { to: 5, apply: current_names },
        Step { to: 6, apply: bus_outputs_first },
        Step { to: 7, apply: xy_pad_position_output },
        Step { to: 8, apply: unchanged },
        Step { to: 9, apply: color_picker_name },
        Step { to: 10, apply: outputs_from_root_stacks },
    ],
    nested: inner_graphs,
};

fn inner_graphs(level: &mut Value) -> Vec<&mut Value> {
    nodes_mut(level).filter_map(|n| n.get_mut("inner_graph")).filter(|g| g.is_object()).collect()
}

fn nodes_mut(level: &mut Value) -> impl Iterator<Item = &mut Value> {
    level.get_mut("nodes").and_then(Value::as_array_mut).into_iter().flatten()
}

fn nodes_ref(level: &Value) -> impl Iterator<Item = &Value> {
    level.get("nodes").and_then(Value::as_array).into_iter().flatten()
}

fn connections_mut(level: &mut Value) -> impl Iterator<Item = &mut Value> {
    level.get_mut("connections").and_then(Value::as_array_mut).into_iter().flatten()
}

/// Node id to the type name it has since version 5. Renames were not tied to
/// a version before that, so the steps up to 4 can meet either name.
fn node_types(level: &Value) -> HashMap<u64, &'static str> {
    let nodes = level.get("nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    nodes
        .iter()
        .filter_map(|n| Some((n.get("id")?.as_u64()?, name_at_5(n.get("type_name")?.as_str()?)?)))
        .collect()
}

/// Rewrite one end of every wire (`to_port` or `from_port` of the node at
/// `to_node` or `from_node`) for the node types `remap` knows.
fn remap_ports(level: &mut Value, node_key: &str, port_key: &str, remap: impl Fn(u64, &str, u64) -> u64) {
    let types = node_types(level);
    for c in connections_mut(level) {
        let (Some(node), Some(port)) = (c.get(node_key).and_then(Value::as_u64), c.get(port_key).and_then(Value::as_u64))
        else {
            continue;
        };
        if let Some(type_name) = types.get(&node) {
            c[port_key] = Value::from(remap(node, type_name, port));
        }
    }
}

// --- 1 ----------------------------------------------------------------------

fn shift_outputs_past_the_status_port(level: &mut Value) {
    const HARDWARE: [&str; 5] = ["Input Controller", "Audio Input", "Launchpad S", "Push 1", "X1"];
    remap_ports(level, "from_node", "from_port", |_, t, port| if HARDWARE.contains(&t) { port + 1 } else { port });
}

// --- 2 ----------------------------------------------------------------------

/// Was (trigger, in).
fn change_detect_value_first(level: &mut Value) {
    remap_ports(level, "to_node", "to_port", |_, t, port| if t == "Change Detect" && port < 2 { 1 - port } else { port });
}

// --- 3 ----------------------------------------------------------------------

fn signal_before_trigger(level: &mut Value) {
    // Transition in "Phase out" mode (param 0 = 4) has no `in` and kept its order.
    let phase_out: Vec<u64> = nodes_mut(level)
        .filter(|n| {
            let params = n.get("params").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            params.iter().any(|p| p.get("index").and_then(Value::as_u64) == Some(0) && number(p.get("value")) == Some(4.0))
        })
        .filter_map(|n| n.get("id")?.as_u64())
        .collect();
    remap_ports(level, "to_node", "to_port", |node, t, port| match (t, port) {
        // Was (gate, in).
        ("Envelope", 0 | 1) => 1 - port,
        // Was (trigger, phase, in).
        ("Transition", 0 | 1) if !phase_out.contains(&node) => port + 1,
        ("Transition", 2) if !phase_out.contains(&node) => 0,
        _ => port,
    });
}

/// A saved param value is a bare number or boolean.
fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        other => other.as_f64(),
    }
}

// --- 4 ----------------------------------------------------------------------

/// These nodes had input ports of their own for some settings. The promoted
/// ports of the listed settings sit where those ports were, in the same order,
/// so the node gets that list and its wires stay on the same indices. What the
/// node had promoted already comes after them, as its ports did.
fn override_ports_to_promoted(level: &mut Value) {
    const OVERRIDES: [(&str, &[(&str, &str)]); 7] = [
        ("Range to Unit", &[("In Min", "Float"), ("In Max", "Float")]),
        ("Scale Offset", &[("Scale", "Float"), ("Offset", "Float")]),
        ("Bipolar", &[("Range", "Float"), ("Center", "Float")]),
        ("Counter", &[("Max", "Int")]),
        ("Phase Scaler", &[("Exponent", "Int"), ("Offset", "Float")]),
        ("Palette to Gradient", &[("Pos 1", "Float"), ("Pos 2", "Float"), ("Pos 3", "Float"), ("Pos 4", "Float")]),
        ("Trigger Hold", &[("Duration", "Float")]),
    ];
    for node in nodes_mut(level) {
        let type_name = node.get("type_name").and_then(Value::as_str).and_then(name_at_5);
        let Some((_, settings)) = OVERRIDES.iter().find(|(t, _)| Some(*t) == type_name) else { continue };
        let mut promoted: Vec<Value> = settings.iter().map(|(name, kind)| json!({"name": name, "kind": kind})).collect();
        let had = node.get("promoted").and_then(Value::as_array).cloned().unwrap_or_default();
        promoted.extend(had.into_iter().filter(|p| {
            let name = p.get("name").and_then(Value::as_str);
            !settings.iter().any(|(s, _)| Some(*s) == name)
        }));
        node["promoted"] = Value::Array(promoted);
    }
}

// --- 5 ----------------------------------------------------------------------

const RENAMED_NODES: [(&str, &str); 8] = [
    ("ADSR", "Envelope"),
    ("Position Merge", "Pan Tilt to Position"),
    ("Position Split", "Position to Pan Tilt"),
    ("Latch", "Tick Delay"),
    ("Flip-Flop", "SR Flip-Flop"),
    ("Clock", "Link Clock"),
    ("Scaler", "Range to Unit"),
    ("Bar Loop", "Bar"),
];

/// (node, old name, new name). Promoted inputs and snapshot values refer to a
/// setting by name.
const RENAMED_SETTINGS: [(&str, &str, &str); 7] = [
    ("Lookup Table", "Input", "Select by"),
    ("Fill", "Intensity", "amount"),
    ("Bar", "Intensity", "amount"),
    ("Wave Loop", "Intensity", "amount"),
    ("Ripple Burst", "Intensity", "amount"),
    ("Spark Burst", "Intensity", "amount"),
    ("Ripple Burst", "Decay", "Lifetime"),
];

/// The name a node type has at version 5, as one of the names the steps
/// compare against; `None` for a type no step is about.
fn name_at_5(saved: &str) -> Option<&'static str> {
    const KNOWN: [&str; 15] = [
        "Input Controller", "Audio Input", "Launchpad S", "Push 1", "X1", "Change Detect", "Envelope", "Transition",
        "Range to Unit", "Scale Offset", "Bipolar", "Counter", "Phase Scaler", "Palette to Gradient", "Trigger Hold",
    ];
    let renamed = RENAMED_NODES.iter().find(|(old, _)| *old == saved).map(|(_, new)| *new);
    renamed.or_else(|| KNOWN.iter().find(|k| **k == saved).copied())
}

fn current_names(level: &mut Value) {
    for node in nodes_mut(level) {
        let Some(saved) = node.get("type_name").and_then(Value::as_str).map(str::to_string) else { continue };

        // Sin and Cos became the LFO driven by its phase input: waveform
        // (param 1) Sine = 0 or Cosine = 6, "Phase input" (param 3) on. Their
        // amplitude input is the LFO's Amplitude, promoted onto the same port.
        if saved == "Sin" || saved == "Cos" {
            node["type_name"] = json!("LFO");
            node["params"] = json!([
                {"index": 1, "value": if saved == "Cos" { 6 } else { 0 }},
                {"index": 3, "value": true},
            ]);
            node["promoted"] = json!([{"name": "Amplitude", "kind": "Float"}]);
            continue;
        }

        let type_name = RENAMED_NODES.iter().find(|(old, _)| *old == saved).map_or(saved.as_str(), |(_, new)| new);
        if type_name != saved {
            node["type_name"] = json!(type_name);
        }

        let setting = |name: &mut Value| {
            let renamed = RENAMED_SETTINGS.iter().find(|(n, old, _)| *n == type_name && name.as_str() == Some(old));
            if let Some((_, _, new)) = renamed {
                *name = json!(new);
            }
        };
        if let Some(promoted) = node.get_mut("promoted").and_then(Value::as_array_mut) {
            promoted.iter_mut().filter_map(|p| p.get_mut("name")).for_each(setting);
        }
        // A snapshot's values are [name, value] pairs.
        let snapshots = node.pointer_mut("/snapshots/snapshots").and_then(Value::as_array_mut);
        for snapshot in snapshots.into_iter().flatten() {
            let values = snapshot.get_mut("values").and_then(Value::as_array_mut);
            values.into_iter().flatten().filter_map(|pair| pair.get_mut(0)).for_each(setting);
        }
    }
}

// --- 6 ----------------------------------------------------------------------

/// The nodes that gained a bus output, and the output index it sits at: every
/// output from there on moved one place. By the node's name since version 5.
const BUS_OUTPUT_AT: [(&str, u64); 5] = [
    // After "connected".
    ("Launchpad S", 1),
    ("Button Group", 0),
    ("Fader Group", 0),
    ("Trigger Bank", 0),
    ("Toggle Bank", 0),
];

fn bus_outputs_first(level: &mut Value) {
    let types: HashMap<u64, String> = level
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|n| Some((n.get("id")?.as_u64()?, n.get("type_name")?.as_str()?.to_string())))
        .collect();
    for c in connections_mut(level) {
        let (Some(node), Some(port)) = (c.get("from_node").and_then(Value::as_u64), c.get("from_port").and_then(Value::as_u64))
        else {
            continue;
        };
        let at = types.get(&node).and_then(|t| BUS_OUTPUT_AT.iter().find(|(name, _)| name == t));
        if let Some((_, at)) = at
            && port >= *at
        {
            c["from_port"] = Value::from(port + 1);
        }
    }
}

// --- 7 ----------------------------------------------------------------------

/// Where the splitter goes, in canvas units right of the pad's corner, when the
/// pad has no saved size.
const PAD_WIDTH: f64 = 160.0;
const SPLITTER_GAP: f64 = 40.0;

/// The pad had outputs x (0) and y (1); now it has one Position (0). Wires
/// that left it go through a "Position to Pan Tilt" node placed to its right,
/// whose outputs are the two values again. In a linked subgraph the new node
/// gets a definition key from the level's own keys, so every instance, which
/// has the same keys, gives it the same one.
fn xy_pad_position_output(level: &mut Value) {
    let pads: Vec<(u64, [f64; 2], bool)> = nodes_mut(level)
        .filter(|n| n.get("type_name").and_then(Value::as_str) == Some("XY Pad"))
        .filter_map(|n| {
            let pos = n.get("pos")?.as_array()?;
            let x = pos.first()?.as_f64()?;
            let y = pos.get(1)?.as_f64()?;
            let width = n.pointer("/size/0").and_then(Value::as_f64).unwrap_or(PAD_WIDTH);
            Some((n.get("id")?.as_u64()?, [x + width + SPLITTER_GAP, y], n.get("def_node").is_some()))
        })
        .collect();
    for (pad, pos, linked) in pads {
        let used = connections_mut(level)
            .any(|c| c.get("from_node").and_then(Value::as_u64) == Some(pad));
        if !used {
            continue;
        }
        let keys = || nodes_ref(level).filter_map(|n| n.get("id")?.as_u64().map(|id| (id, n.get("def_node").and_then(Value::as_u64))));
        let id = keys().map(|(id, _)| id).max().unwrap_or(0) + 1;
        let key = keys().map(|(id, def)| def.unwrap_or(id)).max().unwrap_or(0) + 1;
        let mut splitter = json!({"type_name": "Position to Pan Tilt", "id": id, "pos": pos, "params": []});
        if linked {
            splitter["def_node"] = json!(key);
        }
        for c in connections_mut(level) {
            if c.get("from_node").and_then(Value::as_u64) == Some(pad) {
                c["from_node"] = json!(id);
            }
        }
        if let Some(nodes) = level.get_mut("nodes").and_then(Value::as_array_mut) {
            nodes.push(splitter);
        }
        if let Some(wires) = level.get_mut("connections").and_then(Value::as_array_mut) {
            wires.push(json!({"from_node": pad, "from_port": 0, "to_node": id, "to_port": 0}));
        }
    }
}

// --- 8 ----------------------------------------------------------------------

/// A build that was tried but never released wrote files of version 8 (a
/// Color Mixer setting that was dropped again; its key is ignored on load).
/// The number stays taken so that those files still open.
fn unchanged(_level: &mut Value) {}

// --- 9 ----------------------------------------------------------------------

/// The Color Mixer lost its sliders for a color plane and is called after
/// what it does now.
fn color_picker_name(level: &mut Value) {
    for n in nodes_mut(level).filter(|n| n.get("type_name").and_then(Value::as_str) == Some("Color Mixer")) {
        n["type_name"] = json!("Color Picker");
    }
}

// --- 10 ---------------------------------------------------------------------

/// An Effect Stack that was sent nowhere wrote to groups of its own. It now
/// only composes: each such stack gets an Output node beside it that takes
/// its groups, its blend over other stacks and its White level, and is sent
/// to it. The stacks were written in the order they were made, so the outputs
/// get rising priorities in the order of the stacks' ids.
///
/// Node ids and that order count over the whole project, so the outermost
/// level plans for all of them and leaves each inner graph its share under
/// `OUTPUT_PLAN`, which that level's own run of this step takes out again.
fn outputs_from_root_stacks(level: &mut Value) {
    let plan = level.as_object_mut().and_then(|o| o.remove(OUTPUT_PLAN));
    let plan = plan.unwrap_or_else(|| plan_outputs(level));
    add_outputs(level, &plan);
    strip_stack_white(level);
}

const OUTPUT_PLAN: &str = "output_plan";

/// The inputs a stack has of its own (amount, scene, fade); promoted ones
/// follow them.
const STACK_INPUTS: u64 = 3;

fn is_stack(node: &Value) -> bool {
    node.get("type_name").and_then(Value::as_str) == Some("Effect Stack")
}

fn text<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get("data")?.get(key)?.as_str()
}

fn is_root_stack(node: &Value) -> bool {
    is_stack(node) && node.get("data").is_some_and(Value::is_object) && text(node, "parent").is_none_or(str::is_empty)
}

fn all_levels<'a>(level: &'a Value, out: &mut Vec<&'a Value>) {
    out.push(level);
    for inner in nodes_ref(level).filter_map(|n| n.get("inner_graph")) {
        all_levels(inner, out);
    }
}

/// Hand every inner graph below `level` its plan: a block of free ids of its
/// own, with the ranks and names that are the same for all.
fn hand_down(level: &mut Value, next: &mut u64, shared: &Value) {
    for inner in nodes_mut(level).filter_map(|n| n.get_mut("inner_graph")).filter(|g| g.is_object()) {
        let mut plan = shared.clone();
        plan["next_id"] = json!(*next);
        *next += nodes_ref(inner).count() as u64;
        inner[OUTPUT_PLAN] = plan;
        hand_down(inner, next, shared);
    }
}

/// The plan of the outermost level, after handing the inner ones theirs.
fn plan_outputs(root: &mut Value) -> Value {
    let mut levels = Vec::new();
    all_levels(root, &mut levels);
    let nodes: Vec<&Value> = levels.iter().flat_map(|l| nodes_ref(l)).collect();
    let id = |n: &Value| n.get("id").and_then(Value::as_u64).unwrap_or(0);
    // Past every id there is, with room for what earlier steps may still add
    // to an inner graph on top of its own highest one.
    let mut next = nodes.iter().map(|n| id(n)).max().unwrap_or(0) + nodes.len() as u64 + 1;
    let mut roots: Vec<u64> = nodes.iter().filter(|n| is_root_stack(n)).map(|n| id(n)).collect();
    roots.sort_unstable();
    let ranks: serde_json::Map<String, Value> =
        roots.iter().enumerate().map(|(rank, id)| (id.to_string(), json!(rank))).collect();
    let stack_names: Vec<&str> = nodes.iter().filter(|n| is_stack(n)).filter_map(|n| text(n, "name")).collect();
    let shared = json!({"ranks": ranks, "taken": stack_names});

    let mut plan = shared.clone();
    plan["next_id"] = json!(next);
    next += nodes_ref(root).count() as u64;
    hand_down(root, &mut next, &shared);
    plan
}

fn add_outputs(level: &mut Value, plan: &Value) {
    let mut next_id = plan["next_id"].as_u64().unwrap_or(0);
    let mut taken: HashSet<String> =
        plan["taken"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    // The key a node has in every instance of a linked subgraph.
    let key = |n: &Value| n.get("def_node").or_else(|| n.get("id")).and_then(Value::as_u64).unwrap_or(0);
    let mut next_key = nodes_ref(level).map(key).max().unwrap_or(0) + 1;

    let mut roots: Vec<Value> = nodes_ref(level).filter(|n| is_root_stack(n)).cloned().collect();
    roots.sort_by_key(key);
    let mut added = Vec::new();
    let mut sent: HashMap<u64, String> = HashMap::new();
    for stack in &roots {
        let Some(stack_id) = stack.get("id").and_then(Value::as_u64) else { continue };
        let data = &stack["data"];
        let stack_name = text(stack, "name").filter(|n| !n.is_empty()).map_or_else(|| format!("Stack {stack_id}"), str::to_string);
        let base = format!("{stack_name} Out");
        let mut name = base.clone();
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        taken.insert(name.clone());
        sent.insert(stack_id, name.clone());

        let list = |k: &str| data.get(k).filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!([]));
        let target = if data.get("output").and_then(Value::as_str) == Some("Network") || data.get("output").and_then(Value::as_str) == Some("network") {
            "network"
        } else {
            "groups"
        };
        let mode = match data.get("blend").and_then(Value::as_str) {
            Some("Max") => "htp",
            Some("Add") => "add",
            _ => "override",
        };
        let white = stack
            .get("params")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|p| p.get("index").and_then(Value::as_u64) == Some(0));
        let x = stack.pointer("/pos/0").and_then(Value::as_f64).unwrap_or(0.0);
        let y = stack.pointer("/pos/1").and_then(Value::as_f64).unwrap_or(0.0);
        let width = stack.pointer("/size/0").and_then(Value::as_f64).unwrap_or(200.0);
        let mut output = json!({
            "type_name": "Output",
            "id": next_id,
            "pos": [x + width + SPLITTER_GAP, y],
            "params": white.map_or_else(|| json!([]), |p| json!([p])),
            "data": {
                "name": name,
                "target": target,
                "group_ids": list("group_ids"),
                "group_names": list("group_names"),
                "targets": list("targets"),
                "fixture_ids": [],
                "priority": plan["ranks"][stack_id.to_string()].as_u64().unwrap_or(0),
                "mode": mode,
                "senders": [stack_id],
            },
        });
        if stack.get("def_node").is_some() {
            output["def_node"] = json!(next_key);
            next_key += 1;
        }
        added.push(output);
        next_id += 1;
    }

    for node in nodes_mut(level).filter(|n| is_stack(n)) {
        let id = node.get("id").and_then(Value::as_u64);
        let Some(data) = node.get_mut("data").and_then(Value::as_object_mut) else { continue };
        for old in ["group_ids", "group_names", "targets", "blend", "output"] {
            data.remove(old);
        }
        if let Some(name) = id.and_then(|id| sent.get(&id)) {
            data.insert("parent".into(), json!(name));
        }
    }
    if let Some(nodes) = level.get_mut("nodes").and_then(Value::as_array_mut) {
        nodes.extend(added);
    }
}

/// Take White off every stack: the value, what snapshots, the Desk, a front
/// panel and mappings keep of it, and the input it was promoted to together
/// with its wire.
fn strip_stack_white(level: &mut Value) {
    const WHITE: &str = "White";
    let is_white = |v: Option<&Value>| v.and_then(Value::as_str) == Some(WHITE);
    let mut ports: Vec<(u64, u64)> = Vec::new();
    for node in nodes_mut(level).filter(|n| is_stack(n)) {
        node["params"] = json!([]);
        let id = node.get("id").and_then(Value::as_u64);
        if let Some(promoted) = node.get_mut("promoted").and_then(Value::as_array_mut)
            && let Some(at) = promoted.iter().position(|p| {
                is_white(p.get("name")) && p.get("kind").and_then(Value::as_str) == Some("Float")
            })
        {
            promoted.remove(at);
            if let Some(id) = id {
                ports.push((id, STACK_INPUTS + at as u64));
            }
        }
        let snapshots = node.pointer_mut("/snapshots/snapshots").and_then(Value::as_array_mut);
        for snapshot in snapshots.into_iter().flatten() {
            if let Some(values) = snapshot.get_mut("values").and_then(Value::as_array_mut) {
                values.retain(|pair| !is_white(pair.get(0)));
            }
        }
        if let Some(mappings) = node.get_mut("mappings").and_then(Value::as_array_mut) {
            mappings.retain(|m| {
                m.pointer("/target/kind").and_then(Value::as_str) != Some("setting") || !is_white(m.pointer("/target/name"))
            });
        }
        let Some(node) = node.as_object_mut() else { continue };
        if let Some(desk) = node.get_mut("desk").and_then(Value::as_object_mut) {
            if let Some(params) = desk.get_mut("params").and_then(Value::as_array_mut) {
                params.retain(|pair| !is_white(pair.get(0)));
            }
            let holds = desk.iter().any(|(k, v)| match k.as_str() {
                "params" => v.as_array().is_some_and(|a| !a.is_empty()),
                _ => !v.is_null(),
            });
            if !holds {
                node.remove("desk");
            }
        }
        if let Some(panel) = node.get_mut("panel").and_then(Value::as_object_mut) {
            if let Some(params) = panel.get_mut("params").and_then(Value::as_array_mut) {
                params.retain(|p| !is_white(Some(p)));
            }
            let whole = panel.get("whole").and_then(Value::as_bool).unwrap_or(false);
            if !whole && panel.get("params").and_then(Value::as_array).is_none_or(Vec::is_empty) {
                node.remove("panel");
            }
        }
    }
    for (node, port) in ports {
        let wires = level.get_mut("connections").and_then(Value::as_array_mut);
        let Some(wires) = wires else { return };
        wires.retain(|c| {
            c.get("to_node").and_then(Value::as_u64) != Some(node) || c.get("to_port").and_then(Value::as_u64) != Some(port)
        });
        for c in wires.iter_mut().filter(|c| c.get("to_node").and_then(Value::as_u64) == Some(node)) {
            if let Some(at) = c.get("to_port").and_then(Value::as_u64)
                && at > port
            {
                c["to_port"] = json!(at - 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upgraded(mut level: Value) -> Value {
        SCHEMA.upgrade(&mut level).unwrap();
        level
    }

    fn node(type_name: &str, id: u64) -> Value {
        json!({"type_name": type_name, "id": id, "pos": [0.0, 0.0], "params": []})
    }

    fn wire(from: (u64, u64), to: (u64, u64)) -> Value {
        json!({"from_node": from.0, "from_port": from.1, "to_node": to.0, "to_port": to.1})
    }

    /// The (from_port, to_port) of every wire.
    fn ports(level: &Value) -> Vec<(u64, u64)> {
        level["connections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["from_port"].as_u64().unwrap(), c["to_port"].as_u64().unwrap()))
            .collect()
    }

    #[test]
    fn a_current_project_is_left_exactly_as_it_is() {
        let level = json!({
            "version": SCHEMA.current(),
            "nodes": [node("X1", 1), node("ADSR", 2), node("Sin", 3)],
            "connections": [wire((1, 0), (2, 0))],
        });
        assert_eq!(upgraded(level.clone()), level);
    }

    #[test]
    fn hardware_outputs_move_past_the_connected_port_once() {
        let nodes = json!([node("X1", 1), node("Value Display", 2), node("Add", 3)]);
        let wires = json!([wire((1, 0), (2, 0)), wire((1, 4), (2, 0)), wire((3, 0), (2, 0))]);
        let old = upgraded(json!({"nodes": nodes, "connections": wires}));
        assert_eq!(ports(&old), [(1, 0), (5, 0), (0, 0)]);
        assert_eq!(old["version"], SCHEMA.current());
        let v1 = upgraded(json!({"version": 1, "nodes": nodes, "connections": wires}));
        assert_eq!(ports(&v1), [(0, 0), (4, 0), (0, 0)]);
    }

    #[test]
    fn change_detect_and_envelope_inputs_swap() {
        let level = |version: u32, type_name: &str| {
            upgraded(json!({
                "version": version,
                "nodes": [node(type_name, 1), node("Add", 2)],
                "connections": [wire((2, 0), (1, 0)), wire((2, 0), (1, 1))],
            }))
        };
        assert_eq!(ports(&level(1, "Change Detect")), [(0, 1), (0, 0)]);
        assert_eq!(ports(&level(2, "Change Detect")), [(0, 0), (0, 1)]);
        assert_eq!(ports(&level(2, "Envelope")), [(0, 1), (0, 0)]);
        // A file that old may still call the Envelope "ADSR".
        let adsr = level(2, "ADSR");
        assert_eq!(ports(&adsr), [(0, 1), (0, 0)]);
        assert_eq!(adsr["nodes"][0]["type_name"], "Envelope");
        assert_eq!(ports(&level(3, "Envelope")), [(0, 0), (0, 1)]);
    }

    #[test]
    fn transition_gets_its_signal_first_unless_it_is_phase_out() {
        let level = |mode: Value| {
            let mut transition = node("Transition", 1);
            transition["params"] = json!([{"index": 0, "value": mode}]);
            upgraded(json!({
                "version": 2,
                "nodes": [transition, node("Add", 2)],
                "connections": [wire((2, 0), (1, 0)), wire((2, 0), (1, 1)), wire((2, 0), (1, 2))],
            }))
        };
        assert_eq!(ports(&level(json!(1))), [(0, 1), (0, 2), (0, 0)]);
        assert_eq!(ports(&level(json!(4))), [(0, 0), (0, 1), (0, 2)]);
        assert_eq!(ports(&level(json!(4.0))), [(0, 0), (0, 1), (0, 2)]);
    }

    #[test]
    fn override_ports_become_the_leading_promoted_inputs() {
        let mut scale_offset = node("Scale Offset", 1);
        scale_offset["promoted"] = json!([{"name": "Offset", "kind": "Float"}, {"name": "Invert", "kind": "Bool"}]);
        let out = upgraded(json!({
            "version": 3,
            "nodes": [scale_offset, node("Scaler", 2), node("Add", 3)],
            "connections": [wire((3, 0), (1, 2))],
        }));
        assert_eq!(
            out["nodes"][0]["promoted"],
            json!([{"name": "Scale", "kind": "Float"}, {"name": "Offset", "kind": "Float"}, {"name": "Invert", "kind": "Bool"}])
        );
        assert_eq!(ports(&out), [(0, 2)], "the wire stays on the third port, now the promoted Offset");
        // A node saved under its old name is recognised too.
        assert_eq!(out["nodes"][1]["type_name"], "Range to Unit");
        assert_eq!(out["nodes"][1]["promoted"], json!([{"name": "In Min", "kind": "Float"}, {"name": "In Max", "kind": "Float"}]));
        assert!(out["nodes"][2].get("promoted").is_none());

        // From version 4 on the list is the user's, also when it is empty.
        let v4 = upgraded(json!({"version": 4, "nodes": [node("Scale Offset", 1)], "connections": []}));
        assert!(v4["nodes"][0].get("promoted").is_none());
    }

    #[test]
    fn sin_and_cos_become_lfos_on_their_phase_input() {
        let out = upgraded(json!({
            "version": 4,
            "nodes": [node("Sin", 1), node("Cos", 2)],
            "connections": [wire((1, 0), (2, 1))],
        }));
        for (i, waveform) in [(0, 0), (1, 6)] {
            let n = &out["nodes"][i];
            assert_eq!(n["type_name"], "LFO");
            assert_eq!(n["params"], json!([{"index": 1, "value": waveform}, {"index": 3, "value": true}]));
            assert_eq!(n["promoted"], json!([{"name": "Amplitude", "kind": "Float"}]));
        }
        assert_eq!(ports(&out), [(0, 1)]);
    }

    #[test]
    fn renamed_settings_follow_in_promoted_inputs_and_snapshots() {
        let mut ripple = node("Ripple Burst", 1);
        ripple["promoted"] = json!([{"name": "Decay", "kind": "Float"}, {"name": "Speed", "kind": "Float"}]);
        ripple["snapshots"] = json!({"snapshots": [{"id": 1, "name": "a", "values": [["Intensity", {"Float": 0.5}], ["Speed", {"Float": 1.0}]]}]});
        // Bar was "Bar Loop" when its setting was still "Intensity".
        let mut bar = node("Bar Loop", 2);
        bar["promoted"] = json!([{"name": "Intensity", "kind": "Float"}]);
        // The same setting name on another node is not touched.
        let mut envelope = node("Envelope", 3);
        envelope["promoted"] = json!([{"name": "Decay", "kind": "Float"}]);

        let out = upgraded(json!({"version": 4, "nodes": [ripple, bar, envelope], "connections": []}));
        assert_eq!(out["nodes"][0]["promoted"], json!([{"name": "Lifetime", "kind": "Float"}, {"name": "Speed", "kind": "Float"}]));
        assert_eq!(out["nodes"][0]["snapshots"]["snapshots"][0]["values"][0][0], "amount");
        assert_eq!(out["nodes"][0]["snapshots"]["snapshots"][0]["values"][1][0], "Speed");
        assert_eq!(out["nodes"][1]["type_name"], "Bar");
        assert_eq!(out["nodes"][1]["promoted"][0]["name"], "amount");
        assert_eq!(out["nodes"][2]["promoted"][0]["name"], "Decay");
    }

    #[test]
    fn the_bus_output_pushes_the_outputs_after_it_one_place_on() {
        let level = |version: u32| {
            upgraded(json!({
                "version": version,
                "nodes": [node("Launchpad S", 1), node("Fader Group", 2), node("Toggle Bank", 3), node("Add", 4), node("Value Display", 5)],
                // connected, a pad, a Fader Group cell, a Toggle Bank cell, and an Add's output.
                "connections": [wire((1, 0), (5, 0)), wire((1, 3), (5, 0)), wire((2, 0), (5, 0)), wire((3, 1), (5, 0)), wire((4, 0), (5, 0))],
            }))
        };
        // "connected" stays, everything else on the hardware moves; Add does not.
        assert_eq!(ports(&level(5)), [(0, 0), (4, 0), (1, 0), (2, 0), (0, 0)]);
        // A file that is current is left alone.
        assert_eq!(ports(&level(6)), [(0, 0), (3, 0), (0, 0), (1, 0), (0, 0)]);
    }

    #[test]
    fn inner_graphs_are_upgraded_too() {
        let mut subgraph = node("Subgraph", 1);
        subgraph["inner_graph"] = json!({
            "version": 1,
            "nodes": [node("Change Detect", 5), node("Latch", 6)],
            "connections": [wire((6, 0), (5, 0))],
        });
        let mut root = json!({"version": SCHEMA.current(), "nodes": [subgraph], "connections": []});
        assert_eq!(SCHEMA.upgrade(&mut root).unwrap(), 1);
        let inner = &root["nodes"][0]["inner_graph"];
        assert_eq!(inner["version"], SCHEMA.current());
        assert_eq!(ports(inner), [(0, 1)]);
        assert_eq!(inner["nodes"][1]["type_name"], "Tick Delay");
    }

    fn splitter_of(level: &Value) -> &Value {
        level["nodes"].as_array().unwrap().iter().find(|n| n["type_name"] == "Position to Pan Tilt").unwrap()
    }

    /// (from_node, from_port, to_node, to_port) of every wire.
    fn wires(level: &Value) -> Vec<(u64, u64, u64, u64)> {
        level["connections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let n = |k: &str| c[k].as_u64().unwrap();
                (n("from_node"), n("from_port"), n("to_node"), n("to_port"))
            })
            .collect()
    }

    fn pad_level(wires: Value) -> Value {
        let mut pad = node("XY Pad", 1);
        pad["pos"] = json!([100.0, 50.0]);
        json!({"version": 6, "nodes": [pad, node("Add", 2), node("Gain", 7)], "connections": wires})
    }

    #[test]
    fn xy_pad_wires_go_through_a_position_splitter() {
        let out = upgraded(pad_level(json!([wire((1, 0), (2, 0)), wire((1, 1), (7, 0))])));
        let splitter = splitter_of(&out);
        assert_eq!(splitter["id"], 8, "above every id of the level");
        assert_eq!(splitter["pos"], json!([300.0, 50.0]));
        assert_eq!(splitter["params"], json!([]));
        assert!(splitter.get("def_node").is_none());
        assert_eq!(wires(&out), [(8, 0, 2, 0), (8, 1, 7, 0), (1, 0, 8, 0)]);
    }

    #[test]
    fn xy_pad_with_only_y_wired_and_a_fanned_out_x() {
        let only_y = upgraded(pad_level(json!([wire((1, 1), (2, 1))])));
        assert_eq!(wires(&only_y), [(8, 1, 2, 1), (1, 0, 8, 0)]);

        let fan = upgraded(pad_level(json!([wire((1, 0), (2, 0)), wire((1, 0), (7, 0))])));
        assert_eq!(wires(&fan), [(8, 0, 2, 0), (8, 0, 7, 0), (1, 0, 8, 0)]);
        let splitters = fan["nodes"].as_array().unwrap().iter().filter(|n| n["type_name"] == "Position to Pan Tilt").count();
        assert_eq!(splitters, 1, "one splitter per pad");
    }

    #[test]
    fn xy_pad_without_wires_or_without_pad_is_left_alone() {
        let out = upgraded(pad_level(json!([wire((2, 0), (7, 0))])));
        assert_eq!(out["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(wires(&out), [(2, 0, 7, 0)]);
        let none = upgraded(json!({"version": 6, "nodes": [node("Add", 2)], "connections": []}));
        assert_eq!(none["nodes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn two_xy_pads_each_get_their_own_splitter_and_a_linked_one_a_definition_key() {
        let mut a = node("XY Pad", 1);
        a["def_node"] = json!(10);
        a["size"] = json!([200.0, 200.0]);
        let mut b = node("XY Pad", 2);
        b["def_node"] = json!(11);
        let out = upgraded(json!({
            "version": 6,
            "nodes": [a, b, node("Add", 3)],
            "connections": [wire((1, 0), (3, 0)), wire((2, 1), (3, 1))],
        }));
        let nodes = out["nodes"].as_array().unwrap();
        assert_eq!((nodes[3]["id"].as_u64(), nodes[3]["def_node"].as_u64()), (Some(4), Some(12)));
        assert_eq!((nodes[4]["id"].as_u64(), nodes[4]["def_node"].as_u64()), (Some(5), Some(13)));
        assert_eq!(nodes[3]["pos"], json!([240.0, 0.0]));
        assert_eq!(wires(&out), [(4, 0, 3, 0), (5, 1, 3, 1), (1, 0, 4, 0), (2, 0, 5, 0)]);
    }

    #[test]
    fn xy_pads_in_an_inner_graph_are_upgraded_on_their_own() {
        let mut subgraph = node("Subgraph", 1);
        let mut inner = pad_level(json!([wire((1, 0), (2, 0))]));
        inner["version"] = json!(6);
        subgraph["inner_graph"] = inner;
        let mut root = json!({"version": 5, "nodes": [subgraph], "connections": []});
        SCHEMA.upgrade(&mut root).unwrap();
        let inner = &root["nodes"][0]["inner_graph"];
        assert_eq!(wires(inner), [(8, 0, 2, 0), (1, 0, 8, 0)]);
        assert_eq!(root["nodes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_color_mixer_becomes_a_color_picker_with_its_color() {
        let mut saved = node("Color Mixer", 1);
        saved["data"] = json!({"name": "Wash", "mode": 1, "values": [0.2, 0.4, 0.6]});
        let out = upgraded(json!({"version": 7, "nodes": [saved.clone(), node("Add", 2)], "connections": [wire((1, 0), (2, 0))]}));
        assert_eq!(out["nodes"][0]["type_name"], "Color Picker");
        assert_eq!(out["nodes"][0]["data"], saved["data"]);
        assert_eq!(out["nodes"][1]["type_name"], "Add");
        assert_eq!(ports(&out), [(0, 0)]);
    }

    /// A root stack as version 9 saved it.
    fn old_stack(id: u64, name: &str, parent: &str, groups: &[u64]) -> Value {
        let mut n = node("Effect Stack", id);
        n["pos"] = json!([100.0, 50.0]);
        n["params"] = json!([{"index": 0, "value": 0.25}]);
        n["data"] = json!({
            "name": name, "parent": parent, "blend": "Override", "output": "fixtures",
            "group_ids": groups, "group_names": groups.iter().map(|g| format!("g{g}")).collect::<Vec<_>>(),
            "targets": groups.iter().map(|g| json!({"kind": "fixture", "object_id": g, "position": 0.5})).collect::<Vec<_>>(),
            "layers": [], "folded": false, "mode": "layers",
        });
        n
    }

    fn named<'a>(level: &'a Value, name: &str) -> &'a Value {
        nodes_ref(level).find(|n| n["data"]["name"] == name).unwrap_or_else(|| panic!("no node {name}"))
    }

    fn v9(nodes: Vec<Value>, wires: Value) -> Value {
        upgraded(json!({"version": 9, "nodes": nodes, "connections": wires}))
    }

    #[test]
    fn a_root_stack_hands_its_groups_and_white_to_an_output_beside_it() {
        let mut with = old_stack(1, "Shelf", "", &[4, 5]);
        with["data"]["blend"] = json!("Max");
        with["size"] = json!([300.0, 200.0]);
        let mut without = old_stack(2, "Spare", "", &[]);
        without["data"]["blend"] = json!("Multiply");
        without["params"] = json!([]);
        let out = v9(vec![with, without], json!([]));
        assert_eq!(out["version"], SCHEMA.current());
        assert!(out.get("output_plan").is_none());

        let shelf = named(&out, "Shelf Out");
        assert_eq!(shelf["type_name"], "Output");
        assert_eq!(shelf["pos"], json!([440.0, 50.0]));
        assert_eq!(shelf["params"], json!([{"index": 0, "value": 0.25}]));
        assert_eq!(shelf["data"]["target"], "groups");
        assert_eq!(shelf["data"]["group_ids"], json!([4, 5]));
        assert_eq!(shelf["data"]["group_names"], json!(["g4", "g5"]));
        assert_eq!(shelf["data"]["targets"].as_array().unwrap().len(), 2);
        assert_eq!(shelf["data"]["mode"], "htp");
        assert_eq!(shelf["data"]["senders"], json!([1]));
        assert!(shelf.get("def_node").is_none());

        let spare = named(&out, "Spare Out");
        assert_eq!(spare["data"]["group_ids"], json!([]));
        assert_eq!(spare["data"]["mode"], "override");
        assert_eq!(spare["params"], json!([]));
        assert_ne!(spare["id"], shelf["id"]);
        assert!(spare["id"].as_u64().unwrap() > 2);

        let stack = named(&out, "Shelf");
        assert_eq!(stack["data"]["parent"], "Shelf Out");
        assert_eq!(stack["params"], json!([]));
        for gone in ["group_ids", "group_names", "targets", "blend", "output"] {
            assert!(stack["data"].get(gone).is_none(), "{gone}");
        }
        // What the loader makes of them.
        for n in nodes_ref(&out).filter(|n| n["type_name"] == "Output") {
            let config: crate::engine::effects::output::OutputNodeConfig = serde_json::from_value(n["data"].clone()).unwrap();
            assert_eq!(config.senders.len(), 1);
        }
    }

    #[test]
    fn a_network_root_becomes_a_network_output() {
        let mut stack = old_stack(1, "Away", "", &[4]);
        stack["data"]["output"] = json!("network");
        stack["data"]["blend"] = json!("Add");
        let out = v9(vec![stack], json!([]));
        let output = named(&out, "Away Out");
        assert_eq!(output["data"]["target"], "network");
        assert_eq!(output["data"]["mode"], "add");
        assert_eq!(output["data"]["group_ids"], json!([4]));
    }

    #[test]
    fn roots_get_priorities_in_the_order_they_were_made_and_a_child_only_loses_its_groups() {
        let mut inner_root = old_stack(5, "Inside", "", &[]);
        inner_root["def_node"] = json!(5);
        let mut sub = node("Subgraph", 2);
        sub["inner_graph"] = json!({"version": 9, "nodes": [inner_root], "connections": []});
        // "Late" comes first in the file; "Shelf Out" is taken by a stack.
        let out = v9(
            vec![old_stack(9, "Late", "", &[1]), sub, old_stack(3, "Shelf", "", &[1]), old_stack(4, "Shelf Out", "Shelf", &[7])],
            json!([]),
        );
        let inner = &out["nodes"][1]["inner_graph"];
        assert!(inner.get("output_plan").is_none());
        assert_eq!(named(&out, "Shelf Out 2")["data"]["priority"], 0);
        assert_eq!(named(inner, "Inside Out")["data"]["priority"], 1);
        assert_eq!(named(&out, "Late Out")["data"]["priority"], 2);
        assert!(named(inner, "Inside Out").get("def_node").is_some_and(|d| d != 5));

        let mut ids = Vec::new();
        let mut levels = Vec::new();
        all_levels(&out, &mut levels);
        ids.extend(levels.iter().flat_map(|l| nodes_ref(l)).map(|n| n["id"].as_u64().unwrap()));
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "ids are unique over all levels");

        let child = named(&out, "Shelf Out");
        assert_eq!(child["data"]["parent"], "Shelf", "a child keeps where it is sent");
        assert!(child["data"].get("group_ids").is_none() && child["data"].get("targets").is_none());
        assert_eq!(child["params"], json!([]));
    }

    #[test]
    fn a_promoted_white_goes_with_its_wire_and_the_later_promoted_ports_move_up() {
        let mut stack = old_stack(1, "Shelf", "Top", &[]);
        stack["promoted"] = json!([
            {"name": "Mode", "kind": "Choice"}, {"name": "White", "kind": "Float"}, {"name": "snapshot", "kind": "SnapshotSelect"}
        ]);
        stack["snapshots"] = json!({"snapshots": [{"id": 1, "name": "a", "values": [["White", {"Float": 0.5}]]}]});
        stack["mappings"] = json!([
            {"id": 1, "source": {}, "target": {"kind": "setting", "name": "White"}},
            {"id": 2, "source": {}, "target": {"kind": "hand", "name": "White"}},
        ]);
        stack["desk"] = json!({"params": [["White", {"page": 1, "pos": [0, 0], "size": [1, 1]}]]});
        stack["panel"] = json!({"order": 0, "params": ["White"]});
        let out = v9(
            vec![stack, node("Add", 2)],
            json!([wire((2, 0), (1, 0)), wire((2, 0), (1, 3)), wire((2, 0), (1, 4)), wire((2, 0), (1, 5))]),
        );
        let stack = named(&out, "Shelf");
        assert_eq!(stack["promoted"], json!([{"name": "Mode", "kind": "Choice"}, {"name": "snapshot", "kind": "SnapshotSelect"}]));
        // The wire on White (port 4) is gone, the one after it moved down.
        assert_eq!(ports(&out), [(0, 0), (0, 3), (0, 4)]);
        assert_eq!(stack["snapshots"]["snapshots"][0]["values"], json!([]));
        assert_eq!(stack["mappings"].as_array().unwrap().len(), 1);
        assert!(stack.get("desk").is_none() && stack.get("panel").is_none());
        assert_eq!(nodes_ref(&out).count(), 2, "a child stack gets no output");
    }

    #[test]
    fn a_desk_item_of_the_whole_stack_stays_when_the_white_pin_goes() {
        let mut stack = old_stack(1, "Shelf", "", &[]);
        let rect = json!({"page": 1, "pos": [0, 0], "size": [1, 1]});
        stack["desk"] = json!({"node": rect, "params": [["White", rect]]});
        stack["panel"] = json!({"order": 0, "whole": true, "params": ["White"]});
        let out = v9(vec![stack], json!([]));
        let stack = named(&out, "Shelf");
        assert_eq!(stack["desk"], json!({"node": rect, "params": []}));
        assert_eq!(stack["panel"], json!({"order": 0, "whole": true, "params": []}));
    }
}
