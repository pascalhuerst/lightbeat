//! What a payload says, as a number. Devices speak many dialects: `23.5`,
//! `ON`, `{"state":"OPEN"}`, `{"attributes":{"brightness":180}}`. One reading
//! rule serves all of them, so a topic is configured with at most a key path.

use serde_json::Value;

/// Words that mean on, and words that mean off, compared in lower case.
const HIGH_WORDS: &[&str] = &[
    "on", "true", "yes", "online", "open", "opened", "pressed", "press", "active", "enabled", "detected", "home",
    "connected", "high", "locked",
];
const LOW_WORDS: &[&str] = &[
    "off", "false", "no", "offline", "closed", "released", "release", "inactive", "disabled", "clear", "not_home",
    "away", "disconnected", "low", "unlocked",
];

/// A payload understood.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// The number as sent, or 1 and 0 for a word.
    pub number: f32,
    /// Said in words (ON, closed, ...), which makes the topic binary.
    pub word: bool,
}

fn word(text: &str) -> Option<bool> {
    let t = text.trim().to_ascii_lowercase();
    if HIGH_WORDS.contains(&t.as_str()) {
        Some(true)
    } else if LOW_WORDS.contains(&t.as_str()) {
        Some(false)
    } else {
        None
    }
}

/// A plain payload: a number or one of the words.
fn read_plain(text: &str) -> Option<Reading> {
    let t = text.trim();
    if let Ok(n) = t.parse::<f32>()
        && n.is_finite()
    {
        return Some(Reading { number: n, word: false });
    }
    word(t).map(|on| Reading { number: f32::from(u8::from(on)), word: true })
}

fn read_json(value: &Value) -> Option<Reading> {
    match value {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()).map(|f| Reading { number: f as f32, word: false }),
        Value::Bool(b) => Some(Reading { number: f32::from(u8::from(*b)), word: true }),
        Value::String(s) => read_plain(s),
        _ => None,
    }
}

/// The value at a dotted key path ("state", "attributes.brightness"; a number
/// in the path indexes a list).
fn at_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').filter(|p| !p.is_empty()).try_fold(root, |v, key| match v {
        Value::Object(map) => map.get(key),
        Value::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    })
}

/// What `text` says. With a `path` the payload is JSON and the value at the
/// path is read; without one the payload itself is a number or a word (a bare
/// JSON string or boolean counts too).
pub fn read_payload(text: &str, path: &str) -> Option<Reading> {
    if path.trim().is_empty() {
        return read_plain(text).or_else(|| serde_json::from_str::<Value>(text).ok().and_then(|v| read_json(&v)));
    }
    let json: Value = serde_json::from_str(text).ok()?;
    read_json(at_path(&json, path.trim())?)
}

/// A key path worth trying for a JSON object payload, for a topic added
/// without the user typing one: "state" or "value" when there, else the first
/// key that holds a number, a word or a boolean. `None` for anything that is
/// not an object.
pub fn suggest_path(text: &str) -> Option<String> {
    let Value::Object(map) = serde_json::from_str::<Value>(text).ok()? else { return None };
    let readable = |key: &String| map.get(key).and_then(read_json).is_some();
    ["state", "value"]
        .iter()
        .map(|k| k.to_string())
        .find(|k| map.contains_key(k) && readable(k))
        .or_else(|| map.keys().find(|k| readable(k)).cloned())
}

/// 0..1 for `number` between `min` and `max`. A `max` below `min` turns it
/// around; no range at all reads as 0.
pub fn to_unit(number: f32, min: f32, max: f32) -> f32 {
    let span = max - min;
    if span == 0.0 { 0.0 } else { ((number - min) / span).clamp(0.0, 1.0) }
}

/// The range a plain number most likely lives in, for a topic that was
/// learned from a single value: 0..1, 0..100 (percent), 0..255 (a byte) or
/// the next power of ten above it.
pub fn guess_range(number: f32) -> (f32, f32) {
    let n = number.abs();
    if n <= 1.0 {
        (0.0, 1.0)
    } else if n <= 100.0 {
        (0.0, 100.0)
    } else if n <= 255.0 {
        (0.0, 255.0)
    } else {
        (0.0, 10f32.powf(n.log10().ceil().max(1.0)))
    }
}

/// Whether a topic filter (with `+` for one level and `#` for the rest)
/// matches a topic name.
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    let mut filter_levels = filter.split('/');
    let mut topic_levels = topic.split('/');
    loop {
        match (filter_levels.next(), topic_levels.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => {}
            (Some(f), Some(t)) if f == t => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// A name for a topic added from the wire: its last two levels. A trailing
/// "state" says nothing (ESPHome ends every topic with it), so it goes first.
pub fn name_from_topic(topic: &str) -> String {
    let mut levels: Vec<&str> = topic.split('/').filter(|l| !l.is_empty()).collect();
    if levels.len() > 1 && matches!(levels.last(), Some(&"state" | &"status" | &"value")) {
        levels.pop();
    }
    let from = levels.len().saturating_sub(2);
    levels[from..].join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<(f32, bool)> {
        read_payload(text, "").map(|r| (r.number, r.word))
    }

    #[test]
    fn plain_numbers_are_read_with_their_spaces_and_signs() {
        assert_eq!(read("23.5"), Some((23.5, false)));
        assert_eq!(read(" -4 \n"), Some((-4.0, false)));
        assert_eq!(read("1e2"), Some((100.0, false)));
        assert_eq!(read(""), None);
        assert_eq!(read("hello"), None);
        assert_eq!(read("NaN"), None, "not a level");
        assert_eq!(read("inf"), None);
    }

    #[test]
    fn words_are_on_or_off_whatever_their_case() {
        for on in ["ON", "on", "True", "online", "OPEN", "pressed", "Detected", "yes"] {
            assert_eq!(read(on), Some((1.0, true)), "{on}");
        }
        for off in ["OFF", "false", "Offline", "closed", "RELEASED", "clear", "no"] {
            assert_eq!(read(off), Some((0.0, true)), "{off}");
        }
        assert_eq!(read("maybe"), None);
    }

    #[test]
    fn json_is_read_through_a_key_path() {
        let state = r#"{"state":"ON","attributes":{"brightness":180,"tags":[3,"open"]},"on":true}"#;
        let at = |p: &str| read_payload(state, p).map(|r| (r.number, r.word));
        assert_eq!(at("state"), Some((1.0, true)));
        assert_eq!(at("attributes.brightness"), Some((180.0, false)));
        assert_eq!(at("attributes.tags.0"), Some((3.0, false)));
        assert_eq!(at("attributes.tags.1"), Some((1.0, true)));
        assert_eq!(at("on"), Some((1.0, true)));
        assert_eq!(at("attributes"), None, "an object is not a value");
        assert_eq!(at("missing"), None);
        assert_eq!(read_payload("not json", "state"), None);
    }

    #[test]
    fn json_without_a_path_is_only_read_when_it_is_a_bare_value() {
        assert_eq!(read("\"ON\""), Some((1.0, true)));
        assert_eq!(read("true"), Some((1.0, true)));
        assert_eq!(read(r#"{"state":"ON"}"#), None);
    }

    #[test]
    fn a_path_is_suggested_for_an_object_payload() {
        assert_eq!(suggest_path(r#"{"battery":90,"state":"ON"}"#).as_deref(), Some("state"));
        assert_eq!(suggest_path(r#"{"name":"x","temperature":21.5}"#).as_deref(), Some("temperature"));
        assert_eq!(suggest_path(r#"{"state":{"a":1}}"#), None);
        assert_eq!(suggest_path("21"), None);
    }

    #[test]
    fn a_number_is_placed_between_min_and_max() {
        assert_eq!(to_unit(127.5, 0.0, 255.0), 0.5);
        assert_eq!(to_unit(300.0, 0.0, 255.0), 1.0);
        assert_eq!(to_unit(-5.0, 0.0, 100.0), 0.0);
        assert_eq!(to_unit(10.0, 20.0, 0.0), 0.5, "a reversed range turns it around");
        assert_eq!(to_unit(5.0, 3.0, 3.0), 0.0);
    }

    #[test]
    fn the_range_guess_follows_the_usual_scales() {
        assert_eq!(guess_range(0.4), (0.0, 1.0));
        assert_eq!(guess_range(63.0), (0.0, 100.0));
        assert_eq!(guess_range(180.0), (0.0, 255.0));
        assert_eq!(guess_range(700.0), (0.0, 1000.0));
        assert_eq!(guess_range(5000.0), (0.0, 10000.0));
    }

    #[test]
    fn filters_match_with_plus_and_hash() {
        assert!(topic_matches("#", "a/b/c"));
        assert!(topic_matches("a/#", "a/b/c"));
        assert!(topic_matches("a/#", "a"));
        assert!(topic_matches("a/+/c", "a/b/c"));
        assert!(!topic_matches("a/+/c", "a/b/d"));
        assert!(!topic_matches("a/+", "a/b/c"));
        assert!(topic_matches("a/b", "a/b"));
        assert!(!topic_matches("a/b", "a/b/c"));
        assert!(!topic_matches("a/b/c", "a/b"));
    }

    #[test]
    fn a_learned_topic_is_named_by_its_last_levels() {
        assert_eq!(name_from_topic("esp32-hall/switch/hall_light/state"), "switch hall_light");
        assert_eq!(name_from_topic("kitchen/switch"), "kitchen switch");
        assert_eq!(name_from_topic("sensor"), "sensor");
        assert_eq!(name_from_topic("a/b/temperature"), "b temperature");
    }
}
