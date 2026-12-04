//! The two bits of inline markup the help texts know: `*emphasis*` and
//! `` `code` ``. Nothing else is interpreted, so a text stays readable in the
//! file and no renderer has to guess.
//!
//! A backslash makes the next `*`, backtick or backslash plain text. Code
//! spans are literal inside: a `*` there is not emphasis.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Plain,
    Emphasis,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: SpanKind,
    pub text: String,
}

/// Splits `text` into spans, and says whether every marker found its partner.
/// An unmatched marker stays in the text as it is, so a renderer can draw
/// whatever comes out; the parser turns the flag into an error.
fn scan(text: &str) -> (Vec<Span>, bool) {
    let mut spans: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let mut balanced = true;
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    let flush = |plain: &mut String, spans: &mut Vec<Span>| {
        if !plain.is_empty() {
            spans.push(Span { kind: SpanKind::Plain, text: std::mem::take(plain) });
        }
    };
    while at < chars.len() {
        let c = chars[at];
        match c {
            '\\' if chars.get(at + 1).is_some_and(|n| matches!(n, '*' | '`' | '\\')) => {
                plain.push(chars[at + 1]);
                at += 2;
            }
            '*' | '`' => {
                let close = chars[at + 1..].iter().position(|&x| x == c).map(|p| at + 1 + p);
                match close {
                    Some(end) if end > at + 1 => {
                        flush(&mut plain, &mut spans);
                        let kind = if c == '*' { SpanKind::Emphasis } else { SpanKind::Code };
                        spans.push(Span { kind, text: chars[at + 1..end].iter().collect() });
                        at = end + 1;
                    }
                    _ => {
                        balanced = false;
                        plain.push(c);
                        at += 1;
                    }
                }
            }
            _ => {
                plain.push(c);
                at += 1;
            }
        }
    }
    flush(&mut plain, &mut spans);
    (spans, balanced)
}

pub fn spans(text: &str) -> Vec<Span> {
    scan(text).0
}

/// False when a `*` or a backtick has no partner (or encloses nothing).
pub fn is_balanced(text: &str) -> bool {
    scan(text).1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(SpanKind, String)> {
        spans(text).into_iter().map(|s| (s.kind, s.text)).collect()
    }

    fn plain(text: &str) -> String {
        spans(text).into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn plain_text_is_one_span() {
        assert_eq!(kinds("just words"), vec![(SpanKind::Plain, "just words".into())]);
        assert!(kinds("").is_empty());
    }

    #[test]
    fn emphasis_and_code_split_the_text() {
        assert_eq!(
            kinds("a *b* c `d` e"),
            vec![
                (SpanKind::Plain, "a ".into()),
                (SpanKind::Emphasis, "b".into()),
                (SpanKind::Plain, " c ".into()),
                (SpanKind::Code, "d".into()),
                (SpanKind::Plain, " e".into()),
            ]
        );
    }

    #[test]
    fn code_is_literal_inside() {
        assert_eq!(kinds("`a * b`"), vec![(SpanKind::Code, "a * b".into())]);
        assert!(is_balanced("`a * b`"));
    }

    #[test]
    fn a_backslash_makes_a_marker_plain() {
        assert_eq!(kinds(r"2 \* 3"), vec![(SpanKind::Plain, "2 * 3".into())]);
        assert!(is_balanced(r"2 \* 3"));
        assert_eq!(plain(r"a\\b"), r"a\b");
    }

    #[test]
    fn an_unmatched_marker_stays_and_is_reported() {
        assert_eq!(plain("2 * 3"), "2 * 3");
        assert!(!is_balanced("2 * 3"));
        assert!(!is_balanced("a `b"));
        assert!(!is_balanced("empty ** here"));
    }

    #[test]
    fn markers_are_dropped_from_the_plain_text() {
        assert_eq!(plain("*phase* of `x`"), "phase of x");
    }
}
