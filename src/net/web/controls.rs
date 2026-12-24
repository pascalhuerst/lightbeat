//! What a node offers the web Desk, and how a control reads and writes it.
//! This file is the ONE place that knows a node type's presentation: the page
//! only knows the generic kinds of `protocol::Kind`. A new control node needs
//! nothing here as long as it names its `hand_controls` (they become faders
//! and buttons); add an arm to `node_controls` only to improve on that list
//! (a pad, a swatch, a layout).
//!
//! Everything is pure over `NodeSharedState`, so it is tested without a graph.
//! Writing goes through the same doors as the mouse and the mappings: a hand
//! control is queued in `pending_hand` and a setting in `pending_params`.

use crate::engine::nodes::ui::button::ButtonDisplay;
use crate::engine::nodes::ui::button_group::ButtonGroupDisplay;
use crate::engine::nodes::ui::fader_group::FaderGroupDisplay;
use crate::engine::mappings::model::HandKind;
use crate::engine::promoted::Spec;
use crate::engine::types::{NodeSharedState, ParamDef, ParamValue, PortType};
use crate::net::web::protocol::{Control, Kind, Reading};

/// What of a node an item on the Desk is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// The node itself, as its front-panel cell shows it.
    Node,
    /// Its snapshot list as a row of buttons.
    Snapshots,
    /// One of its settings, by name.
    Setting(&'a str),
}

/// What the derivation needs to know about a node.
pub struct Facts<'a> {
    pub type_name: &'a str,
    pub part: Part<'a>,
    /// What the inspector calls the setting (for `Part::Setting`).
    pub setting_label: &'a str,
    pub shared: &'a NodeSharedState,
    /// The first port that carries a value worth showing: the first output,
    /// else the first input (true). Display nodes have only inputs.
    pub shown: Option<(PortType, bool)>,
}

/// What a readout shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Number { input: bool },
    Color { input: bool },
    Nothing,
}

/// Where a control reads from and writes to, inside its node.
#[derive(Clone, Debug)]
pub enum Bind {
    /// A hand control that is a level (a fader, a slider of the color picker).
    Level(String),
    /// A hand control that is pressed; `cell` is its place in the display of
    /// a button group, for the lit state and the trigger counter.
    Press { name: String, cell: Option<usize> },
    /// Two levels as one pad.
    Pad { x: String, y: String },
    /// A setting, by name, with the shape its values have.
    Setting { name: String, spec: Spec },
    /// Recall of the node's snapshots.
    Recall,
    Show(Show),
}

pub struct Derived {
    pub controls: Vec<(Control, Bind)>,
    /// Controls per row of a group; 0 when the node is not a grid.
    pub columns: u32,
}

pub fn derive(f: &Facts) -> Derived {
    match f.part {
        Part::Node => node_controls(f),
        Part::Snapshots => snapshot_row(f.shared),
        Part::Setting(name) => setting_control(f, name),
    }
}

fn readout(f: &Facts) -> Derived {
    let (show, note) = match f.shown {
        Some((PortType::Color, input)) => (Show::Color { input }, ""),
        Some((PortType::Untyped | PortType::Logic | PortType::Phase | PortType::Any, input)) => (Show::Number { input }, ""),
        _ => (Show::Nothing, "Shown on the Desk only"),
    };
    let mut control = Control::new(Kind::Readout, "");
    control.note = note.to_string();
    Derived { controls: vec![(control, Bind::Show(show))], columns: 0 }
}

fn node_controls(f: &Facts) -> Derived {
    let hand = &f.shared.hand_controls;
    let has = |name: &str| hand.iter().any(|h| h.name == name);
    if hand.is_empty() {
        return readout(f);
    }
    if f.type_name == "XY Pad" && has("x") && has("y") {
        let control = Control::new(Kind::Pad, "");
        return Derived { controls: vec![(control, Bind::Pad { x: "x".into(), y: "y".into() })], columns: 0 };
    }
    if f.type_name == "Color Picker" && has("hue") && has("saturation") && has("value") {
        let mut controls: Vec<(Control, Bind)> = ["hue", "saturation", "value"]
            .into_iter()
            .map(|name| {
                let mut c = Control::new(Kind::Slider, name);
                (c.min, c.max, c.step) = (Some(0.0), Some(1.0), Some(0.001));
                (c, Bind::Level(name.to_string()))
            })
            .collect();
        controls.push((Control::new(Kind::Swatch, ""), Bind::Show(Show::Color { input: false })));
        return Derived { controls, columns: 0 };
    }
    grid_of_hand_controls(f)
}

/// The generic case: a fader per level and a button per press, laid out as
/// the node lays out its cells.
fn grid_of_hand_controls(f: &Facts) -> Derived {
    let shared = f.shared;
    let single = shared.hand_controls.len() == 1;
    let group_cols = group_columns(shared);
    let horizontal = f.type_name == "Fader" && choice_of(shared, "Orientation") == Some(1);
    let latching = choice_of(shared, "Button mode") == Some(1) || group_latching(shared);
    let mut controls = Vec::new();
    for (i, h) in shared.hand_controls.iter().enumerate() {
        let label = if single {
            String::new()
        } else {
            h.name.trim_start_matches("fader ").trim_start_matches("button ").to_string()
        };
        match h.kind {
            HandKind::Level => {
                let mut c = Control::new(Kind::Fader, label);
                c.vertical = !horizontal;
                c.bipolar = flag_of(shared, "Bipolar") || group_bipolar(shared, i);
                controls.push((c, Bind::Level(h.name.clone())));
            }
            HandKind::Press => {
                let mut c = Control::new(Kind::Button, label);
                c.latching = latching;
                let cell = h.cell.then_some(i);
                controls.push((c, Bind::Press { name: h.name.clone(), cell }));
            }
        }
    }
    Derived { controls, columns: group_cols }
}

fn group_columns(shared: &NodeSharedState) -> u32 {
    let from = |cols: usize| u32::try_from(cols).unwrap_or(0);
    if let Some(d) = shared.display.as_ref().and_then(|d| d.downcast_ref::<FaderGroupDisplay>()) {
        return from(d.cols);
    }
    shared.display.as_ref().and_then(|d| d.downcast_ref::<ButtonGroupDisplay>()).map_or(0, |d| from(d.cols))
}

fn group_latching(shared: &NodeSharedState) -> bool {
    use crate::engine::nodes::ui::button::ButtonMode;
    shared.display.as_ref().and_then(|d| d.downcast_ref::<ButtonGroupDisplay>()).is_some_and(|d| d.mode == ButtonMode::Toggle)
}

fn group_bipolar(shared: &NodeSharedState, cell: usize) -> bool {
    shared
        .display
        .as_ref()
        .and_then(|d| d.downcast_ref::<FaderGroupDisplay>())
        .and_then(|d| d.bipolar.get(cell).copied())
        .unwrap_or(false)
}

fn param<'a>(shared: &'a NodeSharedState, name: &str) -> Option<&'a ParamDef> {
    shared.current_params.iter().find(|p| p.name() == name)
}

fn choice_of(shared: &NodeSharedState, name: &str) -> Option<usize> {
    match param(shared, name)? {
        ParamDef::Choice { value, .. } => Some(*value),
        _ => None,
    }
}

fn flag_of(shared: &NodeSharedState, name: &str) -> bool {
    matches!(param(shared, name), Some(ParamDef::Bool { value: true, .. }))
}

fn snapshot_row(shared: &NodeSharedState) -> Derived {
    let mut control = Control::new(Kind::Snapshots, "");
    control.options = shared
        .snapshots
        .snapshots
        .iter()
        .enumerate()
        .map(|(i, s)| if s.name.is_empty() { format!("{}", i + 1) } else { s.name.clone() })
        .collect();
    if control.options.is_empty() {
        control.note = "No snapshots yet".to_string();
    }
    Derived { controls: vec![(control, Bind::Recall)], columns: 0 }
}

fn setting_control(f: &Facts, name: &str) -> Derived {
    let shared = f.shared;
    let Some(def) = param(shared, name) else {
        let mut c = Control::new(Kind::Readout, f.setting_label);
        c.note = "Setting not available".to_string();
        return Derived { controls: vec![(c, Bind::Show(Show::Nothing))], columns: 0 };
    };
    let default = shared.default_params.iter().find(|d| d.name() == name).map(|d| d.as_value().as_f32());
    let mut c = Control::new(Kind::Readout, f.setting_label);
    c.default = default;
    match def {
        ParamDef::Float { min, max, step, unit, .. } => {
            c.kind = Kind::Slider;
            (c.min, c.max, c.step) = (Some(*min), Some(*max), (*step > 0.0).then_some(*step));
            c.unit = (*unit).to_string();
            c.bipolar = *min < 0.0 && *max > 0.0;
        }
        ParamDef::Int { min, max, .. } => {
            c.kind = Kind::Slider;
            (c.min, c.max, c.step) = (Some(*min as f32), Some(*max as f32), Some(1.0));
            c.bipolar = *min < 0 && *max > 0;
        }
        ParamDef::Bool { .. } => c.kind = Kind::Toggle,
        ParamDef::Choice { options, .. } => {
            c.kind = Kind::Select;
            c.options = options.iter().map(|o| o.to_string()).collect();
        }
    }
    Derived { controls: vec![(c, Bind::Setting { name: name.to_string(), spec: Spec::of(def, &[]) })], columns: 0 }
}

fn hand_value(shared: &NodeSharedState, name: &str) -> f32 {
    shared
        .hand_controls
        .iter()
        .position(|h| h.name == name)
        .and_then(|i| shared.hand_values.get(i).copied())
        .unwrap_or(0.0)
}

/// 0.5 reads "0.5", 3 reads "3", 0.33333 reads "0.333".
pub fn number_text(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1e6 {
        return format!("{}", v as i64);
    }
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn hex(r: f32, g: f32, b: f32) -> String {
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// The state of control `id`, as the page draws it.
pub fn read(shared: &NodeSharedState, bind: &Bind, id: u32) -> Reading {
    let mut r = Reading { id, ..Reading::default() };
    match bind {
        Bind::Level(name) => r.v = hand_value(shared, name),
        Bind::Pad { x, y } => (r.v, r.w) = (hand_value(shared, x), hand_value(shared, y)),
        Bind::Press { cell, .. } => {
            if let Some(d) = shared.display.as_ref().and_then(|d| d.downcast_ref::<ButtonDisplay>()) {
                (r.on, r.fires) = (d.state, d.fires);
            } else if let Some(d) = shared.display.as_ref().and_then(|d| d.downcast_ref::<ButtonGroupDisplay>()) {
                let i = cell.unwrap_or(0);
                r.on = d.states.get(i).copied().unwrap_or(false);
                r.fires = d.fires.get(i).copied().unwrap_or(0);
            }
        }
        Bind::Setting { name, .. } => {
            if let Some(def) = param(shared, name) {
                r.v = def.as_value().as_f32();
            }
        }
        Bind::Recall => {
            let at = shared.snapshot_active.and_then(|id| shared.snapshots.snapshots.iter().position(|s| s.id == id));
            r.v = at.map_or(-1.0, |i| i as f32);
        }
        Bind::Show(Show::Number { input }) => {
            let values = if *input { &shared.inputs } else { &shared.outputs };
            r.v = values.first().copied().unwrap_or(0.0);
            r.text = number_text(r.v);
        }
        Bind::Show(Show::Color { input }) => {
            let values = if *input { &shared.inputs } else { &shared.outputs };
            if let [red, green, blue, ..] = values[..] {
                r.text = hex(red, green, blue);
            }
        }
        Bind::Show(Show::Nothing) => {}
    }
    r
}

/// Queue a hand control. A level replaces one still waiting under its name
/// (only the last position matters and a stalled engine must not pile up a
/// drag); a press is always kept, in order, so that its release follows it.
fn push_hand(shared: &mut NodeSharedState, name: &str, value: f32, replace: bool) {
    if replace {
        shared.pending_hand.retain(|(n, _)| n != name);
    }
    shared.pending_hand.push((name.to_string(), value));
}

/// Set a control to `v` (and `w` for the second axis): what the mouse would do.
pub fn set(shared: &mut NodeSharedState, bind: &Bind, v: f32, w: f32) {
    match bind {
        Bind::Level(name) => push_hand(shared, name, v.clamp(0.0, 1.0), true),
        Bind::Pad { x, y } => {
            push_hand(shared, x, v.clamp(0.0, 1.0), true);
            push_hand(shared, y, w.clamp(0.0, 1.0), true);
        }
        Bind::Setting { name, spec } => {
            let Some(index) = shared.current_params.iter().position(|p| p.name() == name) else { return };
            let value = match spec {
                Spec::Choice { options } => ParamValue::Choice((v.round().max(0.0) as usize).min(options.saturating_sub(1))),
                other => other.convert(v),
            };
            shared.pending_params.retain(|(i, _)| *i != index);
            shared.pending_params.push((index, value));
        }
        Bind::Recall => {
            let index = v.round();
            if index >= 0.0 && (index as usize) < shared.snapshots.snapshots.len() {
                shared.pending_recall = Some(index as usize);
            }
        }
        Bind::Press { .. } | Bind::Show(_) => {}
    }
}

/// A button down or up. False when the control is not a button.
pub fn press(shared: &mut NodeSharedState, bind: &Bind, down: bool) -> bool {
    let Bind::Press { name, .. } = bind else { return false };
    push_hand(shared, name, f32::from(down), false);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::mappings::HandControl;
    use crate::engine::nodes::ui::button::ButtonMode;
    use crate::engine::snapshots::Snapshot;

    fn shared_with(hand: Vec<HandControl>) -> NodeSharedState {
        let mut s = NodeSharedState::new(0, 1);
        s.hand_values = vec![0.0; hand.len()];
        s.hand_controls = hand;
        s
    }

    fn facts<'a>(type_name: &'a str, shared: &'a NodeSharedState) -> Facts<'a> {
        Facts { type_name, part: Part::Node, setting_label: "", shared, shown: None }
    }

    fn kinds(d: &Derived) -> Vec<Kind> {
        d.controls.iter().map(|(c, _)| c.kind).collect()
    }

    fn group_display() -> FaderGroupDisplay {
        FaderGroupDisplay {
            name: String::new(),
            rows: 1,
            cols: 3,
            outputs: vec![0.0; 3],
            inputs: vec![0.0; 3],
            override_active: vec![false; 3],
            override_values: vec![0.0; 3],
            inputs_enabled: vec![false; 3],
            outputs_enabled: vec![true; 3],
            mouse_override: Vec::new(),
            bipolar: vec![false, true, false],
            any_input_enabled: false,
            any_output_enabled: true,
        }
    }

    #[test]
    fn a_fader_is_one_vertical_fader_unless_its_orientation_says_otherwise() {
        let mut s = shared_with(vec![HandControl::level("value")]);
        let d = derive(&facts("Fader", &s));
        assert_eq!(kinds(&d), vec![Kind::Fader]);
        assert!(d.controls[0].0.vertical);
        assert_eq!(d.controls[0].0.label, "", "the item's title says it");
        s.current_params = vec![ParamDef::Choice { name: "Orientation".into(), value: 1, options: vec!["Vertical".into(), "Horizontal".into()] }];
        assert!(!derive(&facts("Fader", &s)).controls[0].0.vertical);
    }

    #[test]
    fn a_button_latches_in_toggle_mode() {
        let mut s = shared_with(vec![HandControl::press("press")]);
        s.current_params = vec![ParamDef::Choice { name: "Button mode".into(), value: 1, options: vec!["Trigger".into(), "Toggle".into()] }];
        let d = derive(&facts("Button", &s));
        assert_eq!(kinds(&d), vec![Kind::Button]);
        assert!(d.controls[0].0.latching);
    }

    #[test]
    fn a_fader_group_is_a_grid_of_faders_with_the_nodes_columns() {
        let mut s = shared_with((1..=3).map(|n| HandControl::level(format!("fader {n}")).in_cell()).collect());
        s.display = Some(Box::new(group_display()));
        let d = derive(&facts("Fader Group", &s));
        assert_eq!(kinds(&d), vec![Kind::Fader; 3]);
        assert_eq!(d.columns, 3);
        let labels: Vec<&str> = d.controls.iter().map(|(c, _)| c.label.as_str()).collect();
        assert_eq!(labels, ["1", "2", "3"]);
        assert_eq!(d.controls.iter().map(|(c, _)| c.bipolar).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn a_button_group_is_a_grid_of_buttons_that_read_their_own_cell() {
        let mut s = shared_with((1..=2).map(|n| HandControl::press(format!("button {n}")).in_cell()).collect());
        s.display = Some(Box::new(ButtonGroupDisplay {
            name: String::new(),
            rows: 1,
            cols: 2,
            mode: ButtonMode::Toggle,
            states: vec![false, true],
            input_values: vec![0.0; 2],
            override_active: vec![false; 2],
            inputs_enabled: false,
            override_enabled: false,
            reset_mode: crate::engine::nodes::ui::common::MouseOverrideMode::ClearOnReset,
            fires: vec![4, 9],
        }));
        let d = derive(&facts("Button Group", &s));
        assert_eq!(kinds(&d), vec![Kind::Button; 2]);
        assert_eq!(d.columns, 2);
        assert!(d.controls[0].0.latching);
        let second = read(&s, &d.controls[1].1, 1);
        assert_eq!((second.on, second.fires), (true, 9));
    }

    #[test]
    fn an_xy_pad_is_one_pad_reading_both_axes() {
        let mut s = shared_with(vec![HandControl::level("x"), HandControl::level("y")]);
        s.hand_values = vec![0.25, 0.75];
        let d = derive(&facts("XY Pad", &s));
        assert_eq!(kinds(&d), vec![Kind::Pad]);
        let r = read(&s, &d.controls[0].1, 0);
        assert_eq!((r.v, r.w), (0.25, 0.75));
        set(&mut s, &d.controls[0].1, 0.5, 2.0);
        assert_eq!(s.pending_hand, vec![("x".to_string(), 0.5), ("y".to_string(), 1.0)]);
    }

    #[test]
    fn a_color_picker_is_three_sliders_and_a_swatch() {
        let mut s = shared_with(["hue", "saturation", "value"].into_iter().map(HandControl::level).collect());
        s.outputs = vec![1.0, 0.0, 0.5];
        let d = derive(&facts("Color Picker", &s));
        assert_eq!(kinds(&d), vec![Kind::Slider, Kind::Slider, Kind::Slider, Kind::Swatch]);
        assert_eq!(read(&s, &d.controls[3].1, 3).text, "#ff0080");
    }

    #[test]
    fn an_unknown_control_still_gets_its_faders_and_buttons() {
        let s = shared_with(vec![HandControl::level("amount"), HandControl::press("go")]);
        let d = derive(&facts("Future Control", &s));
        assert_eq!(kinds(&d), vec![Kind::Fader, Kind::Button]);
        assert_eq!(d.controls[0].0.label, "amount");
    }

    fn with_settings() -> NodeSharedState {
        let mut s = NodeSharedState::new(0, 1);
        s.current_params = vec![
            ParamDef::Float { name: "Rate".into(), value: 2.0, min: 0.0, max: 10.0, step: 0.1, unit: "Hz" },
            ParamDef::Bool { name: "Invert".into(), value: true },
            ParamDef::Choice { name: "Shape".into(), value: 1, options: vec!["Sine".into(), "Saw".into(), "Square".into()] },
            ParamDef::Int { name: "Steps".into(), value: 4, min: 1, max: 16 },
        ];
        s.default_params = s.current_params.clone();
        s
    }

    fn setting<'a>(s: &'a NodeSharedState, name: &'a str) -> Facts<'a> {
        Facts { type_name: "LFO", part: Part::Setting(name), setting_label: name, shared: s, shown: None }
    }

    #[test]
    fn a_pinned_setting_becomes_the_control_of_its_shape() {
        let s = with_settings();
        let rate = derive(&setting(&s, "Rate")).controls.remove(0).0;
        assert_eq!((rate.kind, rate.min, rate.max, rate.unit.as_str(), rate.default), (Kind::Slider, Some(0.0), Some(10.0), "Hz", Some(2.0)));
        assert_eq!(derive(&setting(&s, "Invert")).controls[0].0.kind, Kind::Toggle);
        let shape = derive(&setting(&s, "Shape")).controls.remove(0).0;
        assert_eq!((shape.kind, shape.options.len()), (Kind::Select, 3));
        let steps = derive(&setting(&s, "Steps")).controls.remove(0).0;
        assert_eq!((steps.kind, steps.step), (Kind::Slider, Some(1.0)));
        let gone = derive(&setting(&s, "Nope")).controls.remove(0).0;
        assert_eq!((gone.kind, gone.note.as_str()), (Kind::Readout, "Setting not available"));
    }

    #[test]
    fn writing_a_setting_goes_through_pending_params_by_name() {
        let mut s = with_settings();
        let bind = |name: &str| derive(&setting(&s, name)).controls.remove(0).1;
        let (rate, invert, shape, steps) = (bind("Rate"), bind("Invert"), bind("Shape"), bind("Steps"));
        set(&mut s, &rate, 99.0, 0.0);
        set(&mut s, &rate, 4.5, 0.0);
        set(&mut s, &invert, 0.0, 0.0);
        set(&mut s, &shape, 2.0, 0.0);
        set(&mut s, &steps, 7.4, 0.0);
        let sent: Vec<(usize, f32)> = s.pending_params.iter().map(|(i, v)| (*i, v.as_f32())).collect();
        assert_eq!(sent, vec![(0, 4.5), (1, 0.0), (2, 2.0), (3, 7.0)], "a newer value replaces the one waiting");
        assert_eq!(read(&s, &rate, 0).v, 2.0);
    }

    #[test]
    fn a_snapshot_row_names_the_snapshots_and_marks_the_active_one() {
        let mut s = NodeSharedState::new(0, 0);
        for (id, name) in [(5, "Warm"), (6, "")] {
            s.snapshots.snapshots.push(Snapshot { id, name: name.into(), values: Vec::new() });
        }
        s.snapshot_active = Some(6);
        let facts = Facts { type_name: "LFO", part: Part::Snapshots, setting_label: "", shared: &s, shown: None };
        let d = derive(&facts);
        assert_eq!(d.controls[0].0.options, vec!["Warm".to_string(), "2".to_string()]);
        assert_eq!(read(&s, &d.controls[0].1, 0).v, 1.0);
        let bind = d.controls[0].1.clone();
        set(&mut s, &bind, 0.0, 0.0);
        assert_eq!(s.pending_recall, Some(0));
        set(&mut s, &bind, 9.0, 0.0);
        assert_eq!(s.pending_recall, Some(0), "an index past the list does nothing");
    }

    #[test]
    fn a_display_node_is_a_readout_of_its_number_or_colour_and_otherwise_a_note() {
        let mut s = NodeSharedState::new(1, 0);
        s.inputs = vec![0.5];
        let shown = Facts { shown: Some((PortType::Untyped, true)), ..facts("Value Display", &s) };
        let d = derive(&shown);
        assert_eq!(kinds(&d), vec![Kind::Readout]);
        assert_eq!(read(&s, &d.controls[0].1, 0).text, "0.5");

        let mut c = NodeSharedState::new(0, 3);
        c.outputs = vec![0.0, 1.0, 0.0];
        let colour = Facts { shown: Some((PortType::Color, false)), ..facts("Color Source", &c) };
        assert_eq!(read(&c, &derive(&colour).controls[0].1, 0).text, "#00ff00");

        let picture = derive(&Facts { shown: Some((PortType::Gradient, false)), ..facts("Effect Stack", &c) });
        assert_eq!(picture.controls[0].0.note, "Shown on the Desk only");
        assert_eq!(derive(&facts("Scope", &c)).controls[0].0.note, "Shown on the Desk only");
    }

    #[test]
    fn a_press_is_queued_down_then_up_and_a_level_keeps_only_the_last_value() {
        let mut s = shared_with(vec![HandControl::press("press"), HandControl::level("value")]);
        let (button, fader) = (Bind::Press { name: "press".into(), cell: None }, Bind::Level("value".into()));
        assert!(press(&mut s, &button, true));
        assert!(press(&mut s, &button, false));
        assert!(press(&mut s, &button, true));
        set(&mut s, &fader, 0.2, 0.0);
        set(&mut s, &fader, 0.9, 0.0);
        assert!(!press(&mut s, &fader, true));
        assert_eq!(
            s.pending_hand,
            vec![("press".into(), 1.0), ("press".into(), 0.0), ("press".into(), 1.0), ("value".into(), 0.9)]
        );
    }

    #[test]
    fn number_text_is_short() {
        assert_eq!(number_text(3.0), "3");
        assert_eq!(number_text(0.5), "0.5");
        assert_eq!(number_text(1.0 / 3.0), "0.333");
        assert_eq!(number_text(-2.5), "-2.5");
    }
}
