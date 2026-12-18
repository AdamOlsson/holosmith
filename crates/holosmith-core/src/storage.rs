//! Shared host-storage measurement rules.
//!
//! The controller measures a session's worktree with its own `du`, and the broker measures the inner Docker daemon's
//! storage with a trusted helper that also runs `du -sk`. Both read the same answer, so the rule for what counts as
//! one lives here.

/// The kibibyte count `du -sk` printed: the first whitespace-separated field of the first line.
///
/// `du -sk` answers `<kib>\t<path>`, so the count is everything before the first whitespace. Empty output, a word, a
/// negative number or a figure that does not fit in 64 bits is not a count.
pub fn du_kib(output: &str) -> Option<u64> {
    let first = output.lines().next()?.split_whitespace().next()?;
    first.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_du_sk_answer_is_the_first_field_of_the_first_line() {
        assert_eq!(du_kib("15728640\t/srv/worktrees/abc\n"), Some(15_728_640));
        // GNU `du` separates with a space when the path is short enough that it does not align columns.
        assert_eq!(du_kib("12 /tmp/x\n"), Some(12));
        assert_eq!(du_kib("  4096   /tmp/x\n"), Some(4096));
        assert_eq!(du_kib("12345\t/measure\n"), Some(12345));
        assert_eq!(du_kib(""), None);
        assert_eq!(du_kib("du: cannot access\n"), None);
        assert_eq!(du_kib("-5\t/path\n"), None);
        assert_eq!(du_kib("99999999999999999999999999\t/measure\n"), None);
    }
}
