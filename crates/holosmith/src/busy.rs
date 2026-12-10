//! Asking a spawn again while the kernel answers `ETXTBSY`.
//!
//! `exec` refuses with `ETXTBSY` while the program is open for writing in **any** process, and a program's own writer
//! is not the usual case: every `fork` copies every thread's descriptors, so a thread writing a file while another
//! thread starts a child hands that child a descriptor the write outlives, and the exec that follows is refused for an
//! errno no line of the caller caused. [`asking_again`] is the one spelling of the answer, and it has two callers:
//! [`crate::update`]'s stand-ins, which a test binary of some hundreds of tests writes and then runs, and
//! [`crate::config::editor`]'s `$EDITOR`, which an operator may be rewriting in another program at the moment
//! `config edit` spawns it — that arm is real behaviour on a real machine, not a test's accommodation.
//!
//! **So this is not a retried measurement.** The program never ran: there is nothing that was measured once and would
//! be measured twice, which is what ADR-0165 D1 refuses. And the window is small for a stated reason — `std::fs` opens
//! its files `O_CLOEXEC`, so the descriptor a competing `fork` duplicated is closed by that child's `exec`, which
//! leaves one `fork`→`exec` of another thread's child and not the child's lifetime. CPython's `subprocess` retries the
//! same errno for the same reason, and the bound is the count below rather than an open-ended wait (ADR-0165 D2,
//! ADR-0170).
//!
//! **A lock among a binary's tests would not do instead**, which is worth saying because six integration binaries do
//! have one (`tests/quota.rs`, `tests/disk.rs`, `tests/preflight.rs`, `tests/doctor.rs`, `tests/uninstall.rs`,
//! `tests/serve_cli.rs`): there, nothing else in the binary forks, so one mutex covers every writer of an executable.
//! The library binary and `tests/config_cli.rs` are the opposite — the writers are the rest of the binary's tests, and
//! the descriptor a foreign `fork` inherited is the whole mechanism — so a seventh lock would cover only its own
//! holders.

/// How many times one spawn is asked again after `ETXTBSY`, and how long each ask waits first: about half a second in
/// all, which is orders of magnitude above the window that errno describes.
const ATTEMPTS: u32 = 20;
const PAUSE: std::time::Duration = std::time::Duration::from_millis(25);

/// One spawn, run to its end — and asked again while the kernel answers `ETXTBSY`.
///
/// Nothing else is retried: the errno is named rather than every spawn failure being asked about twice, and the bound
/// is counted rather than open-ended, so a process that holds the descriptor longer than the half second still gets
/// the sentence its caller writes for a program that could not be run. The caller's closure builds or reuses its own
/// `Command`, because the two callers differ in what they want back — a [`std::process::Output`] for a question, a
/// [`std::process::ExitStatus`] for an editor that inherits the terminal.
pub fn asking_again<T>(mut spawn: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut attempt = 0;
    loop {
        match spawn() {
            // `ETXTBSY` is 26 on every unix this builds for, and `libc` is the crate's own spelling of it.
            Err(error) if error.raw_os_error() == Some(libc::ETXTBSY) && attempt < ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(PAUSE);
            }
            answer => return answer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two refusals and then an answer: the ask that is not the errno's is the one the caller is handed, and the
    /// count is what says the two refusals were asked again rather than swallowed.
    #[test]
    fn a_spawn_the_kernel_answered_busy_is_asked_again_until_it_is_not() {
        let mut asked = 0;
        let answer = asking_again(|| {
            asked += 1;
            if asked < 3 {
                Err(std::io::Error::from_raw_os_error(libc::ETXTBSY))
            } else {
                Ok(asked)
            }
        });
        assert_eq!(answer.expect("the third ask is answered"), 3);
        assert_eq!(asked, 3);
    }

    /// The errno is named rather than every spawn failure being waited out: a program that is simply missing is
    /// answered on the first ask, so the `cannot run` sentence a caller writes is not half a second late.
    #[test]
    fn only_the_busy_errno_is_asked_again() {
        let mut asked = 0;
        let answer: std::io::Result<()> = asking_again(|| {
            asked += 1;
            Err(std::io::Error::from_raw_os_error(libc::ENOENT))
        });
        assert_eq!(
            answer
                .expect_err("a program that is not there is answered, not waited out")
                .raw_os_error(),
            Some(libc::ENOENT)
        );
        assert_eq!(asked, 1);
    }
}
