//! The authoritative transcript sanitizer.
//!
//! The same rule renders a live draft and the final insert, so what the operator saw and what the
//! terminal receives cannot disagree. NFC runs first, so decomposed combining marks compose before
//! classification; whitespace collapses to single spaces and trims; control and format characters
//! are dropped; everything else passes through untouched.

use super::nfc;
use super::unicode_tables::FORMAT_RANGES;

/// Normalize and sanitize one transcript (live draft or final insert).
pub fn sanitize(input: &str) -> String {
    let normalized = nfc::normalize(input);
    let mut out = String::with_capacity(normalized.len());
    let mut pending_space = false;
    for character in normalized.chars() {
        if character.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else if character.is_control() || is_format(character) {
            // C0/C1 controls (already excluding whitespace) and Unicode format characters vanish
            // without leaving a gap.
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(character);
        }
    }
    out
}

/// Whether `character` has General_Category `Cf` (format characters, including bidi marks and
/// zero-width joiners).
fn is_format(character: char) -> bool {
    let code = character as u32;
    FORMAT_RANGES
        .binary_search_by(|&(start, end)| {
            if code < start {
                std::cmp::Ordering::Greater
            } else if code > end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_whitespace_and_format_only_inputs_become_empty() {
        for input in [
            "",
            "   ",
            " \t\n\r ",
            "\u{200B}",
            "\u{00AD}\u{200E}\u{202E}\u{FEFF}",
            "\u{2066}\u{2069}",
        ] {
            assert_eq!(sanitize(input), "", "{input:?}");
        }
    }

    #[test]
    fn whitespace_collapses_to_single_spaces_and_trims() {
        assert_eq!(sanitize("  hello   world \n"), "hello world");
        assert_eq!(sanitize("a\tb\nc\r\nd"), "a b c d");
        assert_eq!(sanitize("a\u{000B}b\u{000C}c"), "a b c");
        assert_eq!(sanitize("a\u{0085}b\u{00A0}c"), "a b c");
    }

    #[test]
    fn controls_are_dropped_but_whitespace_controls_become_spaces() {
        assert_eq!(
            sanitize("a\u{0007}b\u{0000}c\u{001B}d\u{007F}e\u{0081}f"),
            "abcdef"
        );
        assert_eq!(sanitize("a\tb"), "a b");
        assert_eq!(sanitize("a\nb"), "a b");
        assert_eq!(sanitize("a\rb"), "a b");
    }

    #[test]
    fn format_bidi_and_zero_width_characters_are_dropped() {
        for mark in [
            "\u{00AD}", "\u{200B}", "\u{200E}", "\u{202E}", "\u{2060}", "\u{FEFF}", "\u{2066}",
            "\u{2069}",
        ] {
            assert_eq!(
                sanitize(&format!("a{mark}b")),
                "ab",
                "mark U+{:04X}",
                mark.chars().next().expect("one char") as u32
            );
        }
    }

    #[test]
    fn shell_punctuation_and_non_ascii_symbols_survive_unchanged() {
        let sample = r#"echo "hi" | grep '$x' & wait; π ≤ 2 — «fini»"#;
        assert_eq!(sanitize(sample), sample);
    }

    #[test]
    fn nfc_runs_before_classification_and_drafts_compose() {
        assert_eq!(sanitize("cafe\u{0301}"), "café");
        assert_eq!(sanitize("\u{1100}\u{1161}"), "가");
        assert_eq!(sanitize("A\u{030A}"), "Å");
        assert_eq!(sanitize("e\u{0323}\u{0301}"), "ẹ\u{0301}");
        assert_eq!(sanitize("\u{FB01}"), "\u{FB01}");
        // A combining mark with no precomposed form survives as a mark.
        assert_eq!(sanitize("x\u{0301}"), "x\u{0301}");
    }

    #[test]
    fn sanitize_is_idempotent_over_the_sample_set() {
        let samples = [
            "",
            "  hello   world \n",
            "a\tb\nc\r\nd",
            "a\u{000B}b\u{000C}c",
            "a\u{0007}b\u{0000}c\u{001B}d\u{007F}e\u{0081}f",
            "a\u{00AD}\u{200B}\u{200E}\u{202E}\u{2060}\u{FEFF}\u{2066}b",
            r#"echo "hi" | grep '$x' & wait; π ≤ 2 — «fini»"#,
            "cafe\u{0301}",
            "\u{1100}\u{1161}",
            "A\u{030A}",
            "e\u{0323}\u{0301}",
            "\u{FB01}",
            "x\u{0301}",
        ];
        for sample in samples {
            let once = sanitize(sample);
            assert_eq!(sanitize(&once), once, "{sample:?}");
        }
    }
}
