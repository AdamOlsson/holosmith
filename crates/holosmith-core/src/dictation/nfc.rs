//! Canonical normalization (NFC) without a new dependency.
//!
//! The tables in [`super::unicode_tables`] are generated from Unicode data and checked in. Decomposition
//! is table lookup plus the algorithmic Hangul syllables, canonical ordering is a stable insertion sort of
//! non-starters within each starter-delimited run, and composition is Hangul arithmetic plus a sorted pair
//! table whose composition exclusions are already baked out.

use super::unicode_tables::{COMBINING_CLASS, COMPOSITIONS, DECOMPOSITIONS};

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// Normalize `input` to Unicode Normalization Form C.
pub(super) fn normalize(input: &str) -> String {
    let mut decomposed = Vec::with_capacity(input.len());
    for character in input.chars() {
        if !decompose_hangul(character, &mut decomposed) {
            decompose_character(character, &mut decomposed);
        }
    }
    canonical_order(&mut decomposed);
    compose(&decomposed)
}

fn decompose_hangul(character: char, out: &mut Vec<char>) -> bool {
    let scalar = character as u32;
    if !(S_BASE..S_BASE + S_COUNT).contains(&scalar) {
        return false;
    }
    let index = scalar - S_BASE;
    let leading = L_BASE + index / N_COUNT;
    let vowel = V_BASE + (index % N_COUNT) / T_COUNT;
    let trailing = T_BASE + index % T_COUNT;
    out.push(char::from_u32(leading).expect("a Hangul leading jamo is a scalar value"));
    out.push(char::from_u32(vowel).expect("a Hangul vowel jamo is a scalar value"));
    if trailing != T_BASE {
        out.push(char::from_u32(trailing).expect("a Hangul trailing jamo is a scalar value"));
    }
    true
}

fn decompose_character(character: char, out: &mut Vec<char>) {
    match DECOMPOSITIONS.binary_search_by_key(&character, |&(scalar, _)| scalar) {
        Ok(index) => out.extend(DECOMPOSITIONS[index].1.chars()),
        Err(_) => out.push(character),
    }
}

fn combining_class(character: char) -> u8 {
    COMBINING_CLASS
        .binary_search_by_key(&character, |&(scalar, _)| scalar)
        .map(|index| COMBINING_CLASS[index].1)
        .unwrap_or(0)
}

/// Stable insertion sort of nonzero-class characters within each starter-delimited run.
fn canonical_order(characters: &mut [char]) {
    for index in 1..characters.len() {
        let class = combining_class(characters[index]);
        if class == 0 {
            continue;
        }
        let mut at = index;
        while at > 0 {
            let previous = combining_class(characters[at - 1]);
            if previous <= class {
                break;
            }
            characters.swap(at - 1, at);
            at -= 1;
        }
    }
}

fn compose_pair(first: char, second: char) -> Option<char> {
    let first_scalar = first as u32;
    let second_scalar = second as u32;
    if (L_BASE..L_BASE + L_COUNT).contains(&first_scalar)
        && (V_BASE..V_BASE + V_COUNT).contains(&second_scalar)
    {
        let leading = first_scalar - L_BASE;
        let vowel = second_scalar - V_BASE;
        return char::from_u32(S_BASE + (leading * V_COUNT + vowel) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&first_scalar)
        && (first_scalar - S_BASE).is_multiple_of(T_COUNT)
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&second_scalar)
    {
        return char::from_u32(first_scalar + (second_scalar - T_BASE));
    }
    COMPOSITIONS
        .binary_search_by_key(&(first, second), |&(a, b, _)| (a, b))
        .ok()
        .map(|index| COMPOSITIONS[index].2)
}

fn compose(characters: &[char]) -> String {
    let mut result: Vec<char> = Vec::with_capacity(characters.len());
    let mut last_starter: Option<usize> = None;
    let mut last_class = 0u8;
    for &character in characters {
        let class = combining_class(character);
        if let Some(index) = last_starter
            && (last_class < class || last_class == 0)
            && let Some(composed) = compose_pair(result[index], character)
        {
            result[index] = composed;
            continue;
        }
        if class == 0 {
            last_starter = Some(result.len());
            last_class = 0;
        } else {
            last_class = class;
        }
        result.push(character);
    }
    result.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_already_composed_text_are_unchanged() {
        assert_eq!(normalize(""), "");
        assert_eq!(normalize("plain ASCII"), "plain ASCII");
        assert_eq!(normalize("café"), "café");
        assert_eq!(normalize("가"), "가");
    }

    #[test]
    fn decomposed_sequences_compose_to_nfc() {
        assert_eq!(normalize("cafe\u{0301}"), "café");
        assert_eq!(normalize("A\u{030A}"), "Å");
        assert_eq!(normalize("\u{1100}\u{1161}"), "가");
        assert_eq!(normalize("\u{1112}\u{1161}\u{11AB}"), "한");
        assert_eq!(normalize("\u{1112}\u{1161}"), "\u{D558}");
    }

    #[test]
    fn hangul_arithmetic_covers_the_whole_syllable_block() {
        for scalar in S_BASE..S_BASE + S_COUNT {
            let syllable = char::from_u32(scalar).expect("a Hangul syllable is a scalar");
            let decomposed = normalize(&syllable.to_string());
            // NFD then NFC of a syllable returns the syllable, and its jamo decompose to two or three.
            let mut jamo = Vec::new();
            assert!(decompose_hangul(syllable, &mut jamo));
            assert!(matches!(jamo.len(), 2 | 3));
            let joined: String = jamo.iter().collect();
            assert_eq!(normalize(&joined), syllable.to_string());
            assert_eq!(decomposed, syllable.to_string());
        }
    }

    #[test]
    fn combining_marks_reorder_canonically_before_composing() {
        assert_eq!(normalize("e\u{0323}\u{0301}"), "ẹ\u{0301}");
        assert_eq!(normalize("a\u{0315}\u{0300}"), "à\u{0315}");
        assert_eq!(normalize("\u{1E0B}\u{0323}"), "\u{1E0D}\u{0307}");
        assert_eq!(normalize("o\u{0302}\u{0323}"), "ộ");
    }

    #[test]
    fn singleton_decompositions_and_composition_exclusions_follow_unicode() {
        // ANGSTROM SIGN canonically decomposes to Å.
        assert_eq!(normalize("\u{212B}"), "Å");
        // DEVANAGARI LETTER QA is a composition exclusion: decomposition stands.
        assert_eq!(normalize("\u{0958}"), "\u{0915}\u{093C}");
        assert_eq!(normalize("\u{0915}\u{093C}"), "\u{0915}\u{093C}");
        // Compatibility-only ligature is not touched by canonical normalization.
        assert_eq!(normalize("\u{FB01}"), "\u{FB01}");
        // Non-precomposable combining mark survives.
        assert_eq!(normalize("x\u{0301}"), "x\u{0301}");
    }

    #[test]
    fn normalization_is_idempotent_over_every_table_entry() {
        for &(character, decomposition) in DECOMPOSITIONS {
            let once = normalize(&character.to_string());
            assert_eq!(normalize(&once), once);
            let from_decomposed = normalize(decomposition);
            assert_eq!(from_decomposed, once, "U+{:04X}", character as u32);
        }
        for &(first, second, _) in COMPOSITIONS {
            let pair = format!("{first}{second}");
            let once = normalize(&pair);
            assert_eq!(
                normalize(&once),
                once,
                "U+{:04X} U+{:04X}",
                first as u32,
                second as u32
            );
        }
    }

    #[test]
    fn the_tables_are_sorted_for_binary_search() {
        assert!(DECOMPOSITIONS.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(
            COMBINING_CLASS
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0 && pair[0].1 > 0)
        );
        assert!(
            COMPOSITIONS
                .windows(2)
                .all(|pair| { (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1) })
        );
    }
}
