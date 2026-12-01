//! Names for the settings of audio-input analyzers, so a formula can say
//! `@master_in.beat_clock.min_bpm`. Nothing is stored about a reference but
//! its text: it is looked up by name every time, so renaming or deleting an
//! input only makes it unresolved until the name is back.

use crate::audio::analyzers::{AnalyzerKind, create_analyzer};
use crate::audio::backend::DEFAULT_SAMPLE_RATE;
use crate::audio::manager::{AudioInputRuntime, SharedAudioInputs};

/// Lower case, every run of characters other than a-z and 0-9 becomes one
/// `_`, and none at either end: typeable without quoting.
pub fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending_gap = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if pending_gap && !out.is_empty() {
                out.push('_');
            }
            pending_gap = false;
            out.push(c);
        } else {
            pending_gap = true;
        }
    }
    out
}

/// What an analyzer is called in a reference. Stated here and not taken from
/// the labels, which are sentences ("Beat clock (tempo, beat, bar)").
fn analyzer_name(kind: AnalyzerKind) -> &'static str {
    match kind {
        AnalyzerKind::BeatClock => "beat clock",
        AnalyzerKind::PeakLevel => "peak level",
        AnalyzerKind::Envelope => "envelope",
        AnalyzerKind::Spectrum => "spectrum",
        AnalyzerKind::Drums => "drums",
        AnalyzerKind::Brightness => "brightness",
        AnalyzerKind::Buildup => "build up",
        AnalyzerKind::Presence => "signal present",
        AnalyzerKind::Loudness => "loudness",
        AnalyzerKind::Key => "key",
    }
}

/// The analyzer slugs of one input, in order. A repeat of the same slug gets
/// `_2`, `_3`, ...; the first stays bare so that adding a second one later
/// does not rename the first.
pub fn analyzer_slugs(kinds: &[AnalyzerKind]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::with_capacity(kinds.len());
    kinds
        .iter()
        .map(|kind| {
            let base = slug(analyzer_name(*kind));
            let nth = seen.iter().filter(|s| **s == base).count() + 1;
            seen.push(base.clone());
            if nth == 1 { base } else { format!("{base}_{nth}") }
        })
        .collect()
}

/// One referable setting.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub struct Referable {
    pub input: String,
    pub analyzer: String,
    pub param: String,
    pub value: f32,
}

#[cfg(test)]
impl Referable {
    pub fn path(&self) -> String {
        format!("{}.{}.{}", self.input, self.analyzer, self.param)
    }
}

/// Everything that can be referred to now (the specification of the names:
/// the node and the completion look up and list only what they need): the settings of the analyzers that
/// are running (an input whose stream is down has no live analyzers).
#[cfg(test)]
pub fn referable(inputs: &[AudioInputRuntime]) -> Vec<Referable> {
    let mut out = Vec::new();
    for input in inputs {
        let input_slug = slug(&input.name);
        if input_slug.is_empty() {
            continue;
        }
        let analyzers = analyzer_slugs(&input.analyzer_kinds);
        for (analyzer, handle) in analyzers.iter().zip(&input.analyzer_handles) {
            for def in handle.current_params() {
                let param = slug(def.name());
                if param.is_empty() {
                    continue;
                }
                out.push(Referable {
                    input: input_slug.clone(),
                    analyzer: analyzer.clone(),
                    param,
                    value: def.as_value().as_f32(),
                });
            }
        }
    }
    out
}

/// The value of `input.analyzer.param`, or `None` when no such setting runs
/// now. The lock on the inputs is released before the analyzer is read.
pub fn lookup(shared: &SharedAudioInputs, path: &str) -> Option<f32> {
    let mut parts = path.split('.');
    let (input, analyzer, param) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let handle = {
        let inputs = shared.lock();
        let found = inputs.iter().find(|i| slug(&i.name) == input)?;
        let at = analyzer_slugs(&found.analyzer_kinds).iter().position(|s| s == analyzer)?;
        found.analyzer_handles.get(at)?.clone()
    };
    handle.current_params().into_iter().find(|d| slug(d.name()) == param).map(|d| d.as_value().as_f32())
}

/// Names of the settings of analyzer `index` of `input`, running or not: an
/// analyzer that has no stream yet is asked what it would have.
fn param_slugs(input: &AudioInputRuntime, index: usize) -> Vec<String> {
    let defs = match input.analyzer_handles.get(index) {
        Some(handle) => handle.current_params(),
        None => create_analyzer(input.analyzer_kinds[index], DEFAULT_SAMPLE_RATE).0.current_params(),
    };
    defs.iter().map(|d| slug(d.name())).filter(|s| !s.is_empty()).collect()
}

/// What can follow `typed`, the text after the `@`: the inputs, after one dot
/// that input's analyzers, after two the settings. Each answer is the whole
/// text to put after the `@` (`master_in.beat_clock.`), not only its last
/// part; names that do not start with what is typed are left out.
pub fn complete(inputs: &[AudioInputRuntime], typed: &str) -> Vec<String> {
    let parts: Vec<&str> = typed.split('.').collect();
    let Some((last, before)) = parts.split_last() else { return Vec::new() };
    let head = before.iter().fold(String::new(), |acc, p| format!("{acc}{p}."));
    let starts = |name: &String| name.starts_with(last);
    match before {
        [] => inputs
            .iter()
            .map(|i| slug(&i.name))
            .filter(|s| !s.is_empty() && starts(s))
            .map(|s| format!("{s}."))
            .collect(),
        [input] => {
            let Some(found) = inputs.iter().find(|i| slug(&i.name) == *input) else { return Vec::new() };
            analyzer_slugs(&found.analyzer_kinds)
                .into_iter()
                .filter(starts)
                .map(|s| format!("{head}{s}."))
                .collect()
        }
        [input, analyzer] => {
            let Some(found) = inputs.iter().find(|i| slug(&i.name) == *input) else { return Vec::new() };
            let Some(at) = analyzer_slugs(&found.analyzer_kinds).iter().position(|s| s == analyzer) else {
                return Vec::new();
            };
            param_slugs(found, at).into_iter().filter(starts).map(|s| format!("{head}{s}")).collect()
        }
        _ => Vec::new(),
    }
}

/// Where the reference being typed at char position `cursor` sits: the char
/// range of the text after its `@`, up to the cursor. `None` when the cursor
/// is not right behind `@name.name...`.
pub fn token_before(text: &str, cursor: usize) -> Option<std::ops::Range<usize>> {
    let chars: Vec<char> = text.chars().collect();
    let end = cursor.min(chars.len());
    let mut start = end;
    while start > 0 && (chars[start - 1].is_ascii_alphanumeric() || matches!(chars[start - 1], '_' | '.')) {
        start -= 1;
    }
    (start > 0 && chars[start - 1] == '@').then_some(start..end)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::audio::analyzers::AnalyzerConfig;
    use crate::audio::manager::AudioInputConfig;
    use crate::engine::types::ParamValue;

    pub(crate) fn input(name: &str, kinds: &[AnalyzerKind], running: bool) -> AudioInputRuntime {
        let mut runtime = AudioInputRuntime::from_config(&AudioInputConfig {
            id: 1,
            name: name.to_string(),
            enabled: true,
            backend: Default::default(),
            device_name: String::new(),
            sample_rate: None,
            buffer_size_frames: None,
            analyzers: kinds.iter().map(|k| AnalyzerConfig::new(*k)).collect(),
        });
        if running {
            runtime.analyzer_handles = kinds.iter().map(|k| create_analyzer(*k, 48_000).0).collect();
        }
        runtime
    }

    #[test]
    fn slugs_collapse_everything_but_letters_and_digits() {
        assert_eq!(slug("Master In"), "master_in");
        assert_eq!(slug("  Main -- Mix (L+R) "), "main_mix_l_r");
        assert_eq!(slug("floor_db"), "floor_db");
        assert_eq!(slug("Floor dB"), "floor_db");
        assert_eq!(slug("a1 b2"), "a1_b2");
        assert_eq!(slug("???"), "");
        assert_eq!(slug(""), "");
    }

    #[test]
    fn repeated_analyzers_are_numbered_and_the_first_stays_bare() {
        use AnalyzerKind::*;
        assert_eq!(
            analyzer_slugs(&[BeatClock, Spectrum, BeatClock, BeatClock]),
            ["beat_clock", "spectrum", "beat_clock_2", "beat_clock_3"]
        );
        assert_eq!(analyzer_slugs(&[Buildup, Presence]), ["build_up", "signal_present"]);
    }

    #[test]
    fn everything_referable_lists_the_running_settings() {
        let inputs = [input("Master In", &[AnalyzerKind::BeatClock, AnalyzerKind::Spectrum], true)];
        let all = referable(&inputs);
        let paths: Vec<String> = all.iter().map(Referable::path).collect();
        assert!(paths.contains(&"master_in.beat_clock.min_bpm".to_string()));
        assert!(paths.contains(&"master_in.spectrum.floor_db".to_string()));
        let min_bpm = all.iter().find(|r| r.param == "min_bpm").unwrap();
        assert!(min_bpm.value > 0.0);
        assert!(referable(&[input("Idle", &[AnalyzerKind::Spectrum], false)]).is_empty(), "no stream, nothing runs");
    }

    #[test]
    fn lookup_reads_the_current_setting_and_none_when_unknown() {
        let shared: SharedAudioInputs =
            std::sync::Arc::new(parking_lot::Mutex::new(vec![input("Master In", &[AnalyzerKind::BeatClock], true)]));
        assert!(lookup(&shared, "master_in.beat_clock.max_bpm").is_some());
        shared.lock()[0].analyzer_handles[0].set_param(0, ParamValue::Float(100.0));
        assert_eq!(lookup(&shared, "master_in.beat_clock.min_bpm"), Some(100.0));
        for bad in ["master_in.beat_clock.nope", "other.beat_clock.min_bpm", "master_in.beat_clock_2.min_bpm", "master_in.beat_clock", "a.b.c.d"] {
            assert_eq!(lookup(&shared, bad), None, "{bad}");
        }
    }

    #[test]
    fn completion_walks_inputs_analyzers_and_settings() {
        let inputs = [
            input("Master In", &[AnalyzerKind::BeatClock, AnalyzerKind::Brightness], false),
            input("Mic", &[AnalyzerKind::Spectrum], true),
        ];
        assert_eq!(complete(&inputs, ""), ["master_in.", "mic."]);
        assert_eq!(complete(&inputs, "ma"), ["master_in."]);
        assert_eq!(complete(&inputs, "master_in."), ["master_in.beat_clock.", "master_in.brightness."]);
        assert_eq!(complete(&inputs, "master_in.br"), ["master_in.brightness."]);
        let params = complete(&inputs, "master_in.beat_clock.m");
        assert_eq!(params, ["master_in.beat_clock.min_bpm", "master_in.beat_clock.max_bpm"], "also without a stream");
        assert!(complete(&inputs, "nobody.").is_empty());
        assert!(complete(&inputs, "mic.spectrum.floor_db.x").is_empty());
    }

    #[test]
    fn the_token_is_found_only_right_behind_an_at_sign() {
        assert_eq!(token_before("2 * @mas", 8), Some(5..8));
        assert_eq!(token_before("@a.b.", 5), Some(1..5));
        assert_eq!(token_before("@", 1), Some(1..1));
        assert_eq!(token_before("@abc + 1", 4), Some(1..4), "the cursor decides, not the end");
        assert_eq!(token_before("x + y", 5), None);
        assert_eq!(token_before("@abc + ", 7), None);
        assert_eq!(token_before("@é", 2), None);
    }
}
