//! Two rules a tool's *name* and its bytes need, kept after the store they served retired.
//!
//! The store itself is gone: a tool call's output and the images a result carried were files under the session's
//! own directory, served by `GET …/tool-output/{tool_id}` and `GET …/tool-image/{tool_id}/{index}`, and both routes
//! went with the transcript that rendered them (ADR-0143, ADR-0147). What is left is what other code reaches for,
//! and both are here because they were already the one spelling of their rule:
//!
//! - [`valid_id`] is an **allow-list, not a shape**. pi's tool-call ids are the provider's (`call_<base32>`,
//!   measured), so "32 hex characters" would refuse every real one; a name is 1 to [`MAX_ID`] characters of
//!   `[A-Za-z0-9_-]`, which makes a path traversal impossible by construction instead of by sanitising. The egress
//!   proxy reads the username a `Proxy-Authorization` header carries as a **session id**, through this same rule.
//! - [`decode_base64`] is standard base64 with padding, decoded here rather than pulled in, so a header's user and a
//!   body's bytes are read the same way.

/// The longest id [`valid_id`] accepts. A filename bound, not a second rule: pi's own ids are 30-odd
/// characters, and a name longer than this is one no provider mints.
pub const MAX_ID: usize = 128;

/// Whether `tool_id` is a name: 1 to [`MAX_ID`] characters of `[A-Za-z0-9_-]` and nothing else.
///
/// `.`, `/`, `\` and every control character are simply not in the set, so `..` cannot be spelled and a name can
/// be joined to a path or put in a header without a second check.
pub fn valid_id(tool_id: &str) -> bool {
    !tool_id.is_empty()
        && tool_id.len() <= MAX_ID
        && tool_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Standard base64 with `=` padding, decoded; `None` for anything else.
///
/// Deliberately strict about the padding and the alphabet: a caller that wanted a lenient decode would accept two
/// spellings of one value, and every caller here is reading a value a client already composed.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut chunks = bytes.as_chunks::<4>().0.iter().peekable();
    while let Some(chunk) = chunks.next() {
        let last = chunks.peek().is_none();
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && !last) {
            return None;
        }
        let mut value = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            let sextet = if *byte == b'=' {
                if index < 4 - padding {
                    return None;
                }
                0
            } else {
                sextet(*byte)?
            };
            value = (value << 6) | sextet;
        }
        let triple = value.to_be_bytes();
        decoded.extend_from_slice(&triple[1..4 - padding]);
    }
    Some(decoded)
}

/// One base64 character's six bits, or `None` when it is not in the standard alphabet.
fn sextet(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some(u32::from(byte - b'A')),
        b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_an_allow_list_not_a_shape() {
        for accepted in ["call_abc", "a", "A-b_9", &"x".repeat(MAX_ID)] {
            assert!(valid_id(accepted), "{accepted:?} was refused");
        }
        for refused in [
            "",
            "..",
            "a/b",
            "a.b",
            "a b",
            "a\\b",
            "a\0b",
            "a\nb",
            &"x".repeat(MAX_ID + 1),
        ] {
            assert!(!valid_id(refused), "{refused:?} was accepted");
        }
    }

    #[test]
    fn base64_is_decoded_with_its_padding_and_nothing_else_is() {
        assert_eq!(decode_base64("aGk="), Some(b"hi".to_vec()));
        assert_eq!(decode_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("aGk"), None, "unpadded was accepted");
        assert_eq!(decode_base64("aG=k"), None, "padding in the middle");
        assert_eq!(decode_base64("a==="), None, "three pads");
        assert_eq!(
            decode_base64("a!k="),
            None,
            "a character outside the alphabet"
        );
        assert_eq!(decode_base64(""), Some(Vec::new()));
    }
}
