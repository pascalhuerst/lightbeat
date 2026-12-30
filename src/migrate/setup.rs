//! The format history of the setup file (`setup.json`, exported setups).
//!
//! 1: the first format with a version; files written before the field existed
//!    are the same and count as 1.
//! 2: a colour channel describes its LEDs the way an LED strip does, as a
//!    layout (`Leds`) with a white mode; strips gained the white mode too.
//! 3: a controller input has the mode "Button"; the push buttons of the
//!    Launchpad S, the BCF2000 and the Push 1 layouts are read that way.

use serde_json::{json, Value};

use super::{no_nested, Schema, Step};

pub const SCHEMA: Schema = Schema {
    name: "setup",
    baseline: 1,
    steps: &[Step { to: 2, apply: color_layouts }, Step { to: 3, apply: buttons_are_buttons }],
    nested: no_nested,
};

// --- 2 ----------------------------------------------------------------------

/// Fixture templates and objects both carry channels, so the whole document is
/// walked for the shapes instead of following the path to each list.
///
/// A colour channel in "Rgb" or "Rgbw" mode becomes a layout that blends the
/// white out of the colour, which is what those modes did. A strip added white
/// on top of an unchanged RGB, so its layout gets the "Add" mode and old
/// strips send the same bytes as before.
fn color_layouts(doc: &mut Value) {
    match doc {
        Value::Object(map) => {
            if let Some(Value::Object(color)) = map.get_mut("Color")
                && let Some(mode) = color.get_mut("mode")
            {
                let layout = match &*mode {
                    Value::String(s) if s == "Rgb" => Some(vec![json!("Red"), json!("Green"), json!("Blue")]),
                    Value::Object(o) => o.get("Rgbw").and_then(|r| r.get("white_temperature")).map(|t| {
                        vec![json!("Red"), json!("Green"), json!("Blue"), json!({"White": {"temperature_k": t}})]
                    }),
                    _ => None,
                };
                if let Some(channels) = layout {
                    *mode = json!({"Leds": {"channels": channels, "white": "Blend"}});
                }
            }
            if let Some(Value::Object(strip)) = map.get_mut("LedStrip")
                && let Some(Value::Object(format)) = strip.get_mut("format")
            {
                format.entry("white").or_insert_with(|| json!("Add"));
            }
            map.values_mut().for_each(color_layouts);
        }
        Value::Array(items) => items.iter_mut().for_each(color_layouts),
        _ => {}
    }
}

// --- 3 ----------------------------------------------------------------------

/// A push button that arrives as a CC or as a note with velocity was read as
/// a number. The built-in layouts know which of their controls are buttons:
/// everything on a Launchpad S (it senses no velocity), the pushes and
/// buttons of the BCF2000's preset 1, every plain CC of the Push 1. Inputs
/// of a plain MIDI controller are left to the user, as are modes set by hand.
fn buttons_are_buttons(doc: &mut Value) {
    let Some(controllers) = doc.get_mut("input_controllers").and_then(Value::as_array_mut) else { return };
    for controller in controllers {
        let kind = match controller.get("kind").and_then(Value::as_object).and_then(|k| k.keys().next()) {
            Some(kind) => kind.clone(),
            None => continue,
        };
        let Some(inputs) = controller.get_mut("inputs").and_then(Value::as_array_mut) else { continue };
        for input in inputs {
            if input.get("mode").is_some_and(|m| m != "Value") {
                continue;
            }
            let cc = input["source"]["Midi"]["Cc"]["controller"].as_u64();
            let button = match kind.as_str() {
                "LaunchpadS" => true,
                "Bcf2000" => cc.is_some_and(|cc| matches!(cc, 33..=40 | 65..=80 | 89..=92)),
                "Push1" => cc.is_some(),
                _ => false,
            };
            if button && let Some(input) = input.as_object_mut() {
                input.insert("mode".into(), json!("Button"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_of_the_built_in_layouts_become_buttons() {
        let input = |source: Value, mode: &str| json!({"id": 1, "name": "x", "source": source, "mode": mode, "disable_feedback": false});
        let cc = |n: u8| json!({"Midi": {"Cc": {"channel": 1, "controller": n}}});
        let pad = json!({"Midi": {"NoteVelocity": {"channel": 1, "note": 0}}});
        let ports = json!({"hw_input_port": "", "hw_output_port": ""});
        let mut doc = json!({"version": 2, "input_controllers": [
            {"id": 1, "name": "L", "kind": {"LaunchpadS": ports.clone()}, "inputs": [
                input(pad.clone(), "Value"), input(cc(104), "Value"), input(pad.clone(), "TriggerOnPress")]},
            {"id": 2, "name": "B", "kind": {"Bcf2000": ports.clone()}, "inputs": [
                input(cc(81), "Value"), input(cc(1), "Value"), input(cc(33), "Value"), input(cc(80), "Value"), input(cc(92), "Value")]},
            {"id": 3, "name": "P", "kind": {"Push1": ports.clone()}, "inputs": [
                input(pad.clone(), "Value"), input(json!({"Midi": {"CcRelative": {"channel": 1, "controller": 14}}}), "Value"), input(cc(85), "Value")]},
            {"id": 4, "name": "M", "kind": {"Midi": {"hw_port_name": ""}}, "inputs": [input(cc(7), "Value")]},
            {"id": 5, "name": "X", "kind": "X1", "inputs": [input(json!({"X1": {"Button": "Deck1On"}}), "Value")]},
        ]});
        SCHEMA.upgrade(&mut doc).unwrap();
        let modes = |c: usize| -> Vec<String> {
            doc["input_controllers"][c]["inputs"].as_array().unwrap().iter().map(|i| i["mode"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(modes(0), ["Button", "Button", "TriggerOnPress"]);
        assert_eq!(modes(1), ["Value", "Value", "Button", "Button", "Button"]);
        assert_eq!(modes(2), ["Value", "Value", "Button"]);
        assert_eq!(modes(3), ["Value"]);
        assert_eq!(modes(4), ["Value"]);
    }

    /// One fixture and one object, as version 1 wrote them.
    fn version_1() -> Value {
        let channels = json!([
            {"name": "Dim", "kind": "Dimmer", "offset": 0, "values": [0.0]},
            {"name": "A", "kind": {"Color": {"mode": "Rgb"}}, "offset": 1, "values": [0.0, 0.0, 0.0]},
            {"name": "B", "kind": {"Color": {"mode": {"Rgbw": {"white_temperature": 3000}}}}, "offset": 4, "values": [0.0, 0.0, 0.0]},
            {"name": "C", "kind": {"Color": {"mode": "Cmy"}}, "offset": 8, "values": [0.0, 0.0, 0.0]},
            {"name": "D", "kind": {"Color": {"mode": "Hs"}}, "offset": 11, "values": [0.0, 0.0, 0.0]},
            {"name": "S", "kind": {"LedStrip": {"count": 2, "format": {"channels": ["Green", "Red", "Blue",
                {"White": {"temperature_k": 3000}}, {"White": {"temperature_k": 6500}}]}}}, "offset": 13, "values": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]},
        ]);
        json!({"fixtures": [{"id": 1, "name": "F", "channels": channels.clone()}],
               "objects": [{"id": 7, "name": "O", "fixture_id": 1, "channels": channels}]})
    }

    #[test]
    fn colour_and_strip_layouts_get_their_white_mode() {
        let mut doc = version_1();
        assert_eq!(SCHEMA.upgrade(&mut doc).unwrap(), 1);
        assert_eq!(doc["version"], 3);
        for list in [&doc["fixtures"][0]["channels"], &doc["objects"][0]["channels"]] {
            assert_eq!(list[1]["kind"], json!({"Color": {"mode": {"Leds": {"channels": ["Red", "Green", "Blue"], "white": "Blend"}}}}));
            assert_eq!(list[2]["kind"], json!({"Color": {"mode": {"Leds": {
                "channels": ["Red", "Green", "Blue", {"White": {"temperature_k": 3000}}], "white": "Blend"}}}}));
            assert_eq!(list[3]["kind"], json!({"Color": {"mode": "Cmy"}}));
            assert_eq!(list[4]["kind"], json!({"Color": {"mode": "Hs"}}));
            assert_eq!(list[5]["kind"], json!({"LedStrip": {"count": 2, "format": {"channels": ["Green", "Red", "Blue",
                {"White": {"temperature_k": 3000}}, {"White": {"temperature_k": 6500}}], "white": "Add"}}}));
            assert_eq!(list[0]["kind"], "Dimmer");
        }
    }

    #[test]
    fn upgraded_channels_parse_as_the_current_types() {
        use crate::objects::channel::{Channel, ChannelKind, ColorMode, WhiteMode};
        let mut doc = version_1();
        SCHEMA.upgrade(&mut doc).unwrap();
        let channels: Vec<Channel> = serde_json::from_value(doc["objects"][0]["channels"].clone()).unwrap();
        assert!(matches!(&channels[1].kind, ChannelKind::Color { mode: ColorMode::Leds(f) } if f.white == WhiteMode::Blend && f.label() == "RGB"));
        assert!(matches!(&channels[2].kind, ChannelKind::Color { mode: ColorMode::Leds(f) } if f.label() == "RGBW"));
        assert!(matches!(&channels[5].kind, ChannelKind::LedStrip { format, .. } if format.white == WhiteMode::Add && format.label() == "GRBWW"));
    }

    #[test]
    fn a_current_setup_is_left_alone() {
        let json = serde_json::to_string(&crate::setup::SetupFile::default()).unwrap();
        let (_, from): (crate::setup::SetupFile, _) = SCHEMA.parse(&json).unwrap();
        assert_eq!(from, None);
    }
}
