//! The format history of the setup file (`setup.json`, exported setups).
//!
//! 1: the first format with a version; files written before the field existed
//!    are the same and count as 1.
//! 2: a colour channel describes its LEDs the way an LED strip does, as a
//!    layout (`Leds`) with a white mode; strips gained the white mode too.

use serde_json::{json, Value};

use super::{no_nested, Schema, Step};

pub const SCHEMA: Schema = Schema {
    name: "setup",
    baseline: 1,
    steps: &[Step { to: 2, apply: color_layouts }],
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(doc["version"], 2);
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
