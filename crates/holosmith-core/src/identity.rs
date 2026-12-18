//! The account this process runs as: the uid a root invocation is refused on (ADR-0088, ADR-0090).
//!
//! The machine's config and state live under the fixed `/var/lib/holosmith` root, so no default path is derived
//! from a home directory. A root invocation is still refused before anything is dispatched ([`root_refusal`]), with
//! the terminal's helper as the one verb the refusal lets through ([`HELPER_VERB`], and the ADR-0090 amendment).
//!
//! There is no `getuid` here: the crate's one syscall module is the pty helper's, and it offers none. The uid is
//! therefore a **read** — `/proc/self`'s owner is this process's own effective uid.

use std::fs;
use std::os::unix::fs::MetadataExt as _;

/// The one path whose owner is this process's own effective uid.
const SELF: &str = "/proc/self";

/// The uid a root invocation runs as: the one uid this program refuses, whatever was typed (ADR-0090).
pub const ROOT_UID: u32 = 0;

/// The one verb a uid-0 run is allowed to reach: the terminal's helper (ADR-0090's amendment).
///
/// The helper runs **inside a session's container**, where `--user` is the data root's owner
/// (`SessionContainer::run_args`) and that owner may legitimately be `0` — an operator whose
/// account is root, or a container given a uid the image has no entry for. Nothing it does is any of the things
/// the refusal exists to prevent: it opens a pty, runs one program on it and exits with that program's status. It
/// writes no file of this machine's — no config, no database, no stored key — and the container's `--rm` is what
/// ends it. Every other verb writes at least one of those as its own uid, and stays refused.
pub const HELPER_VERB: &str = "pty";

/// The effective uid of this process, or `None` when `/proc/self` cannot be read.
pub fn euid() -> Option<u32> {
    fs::metadata(SELF).ok().map(|metadata| metadata.uid())
}

/// What was typed: every argument after the program name, joined by single spaces (ADR-0090).
///
/// It is what a refusal carries, because the sentence is about the command rather than about the mistake: a
/// `sudo holosmith status` with no `holosmith status` in the answer leaves the operator to retype from memory. No
/// verb, subcommand or flag is read here — the words are passed through, so the refusal cannot depend on one. They
/// are read as `OsString`s and made lossy here, so a path that is not UTF-8 reaches this sentence rather than
/// panicking on it.
pub fn typed() -> String {
    std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The one sentence a root invocation of `program` gets, or `None` when this process may run it.
///
/// The process's own arguments are what the sentence names, so every role binary asks the same question with its own
/// name rather than spelling the gate again: `holosmith`, `holosmith-controller`, `holosmith-proxy` and
/// `holosmith-session` all reach uid 0 through this one function.
pub fn root_gate(program: &str) -> Option<String> {
    euid().and_then(|uid| root_refusal_for(program, uid, &typed()))
}

/// The one sentence a root invocation gets, or `None` when `uid` may run `holosmith` (ADR-0090).
///
/// The program name defaults to `holosmith`, which is the host CLI's name and the sentence its operator needs. A role
/// binary with another name calls [`root_refusal_for`] so its sentence tells the operator to run the program they
/// actually invoked.
pub fn root_refusal(uid: u32, command: &str) -> Option<String> {
    root_refusal_for("holosmith", uid, command)
}

/// The one sentence a root invocation of `program` gets, or `None` when `uid` may run it (ADR-0090).
///
/// **Why refuse at all.** A root run "works" and then breaks the machine: the `0600` secrets and the database end
/// up owned by root, and git calls the repository a stranger's. Every one of those is a fact about **which uid
/// wrote the file**, so the only place to stop it is before a file is opened — which is why `main` asks this
/// before it parses a command line.
///
/// **Why the sentence names the command.** What an operator who typed `sudo ./holosmith status` needs is the line
/// to type instead, so `command` — everything after the program name, verb, subcommand and flags included — is
/// carried through unchanged, and an empty one leaves the sentence ending at the program name rather than at a
/// dangling space.
///
/// `uid` is a parameter and not a read, so both answers are drivable by a test. It is [`euid`]'s — `/proc/self`'s
/// owner — because the crate's one syscall module is the pty helper's and offers no `getuid`; a uid it cannot read is
/// never a refusal, because an unread identity is not root.
///
/// **The helper verb is the one exemption, and it is read from the first word only.** [`HELPER_VERB`] says why a root
/// run of it is legitimate; reading one word is what keeps the exemption from growing: `holosmith --config x pty …`
/// puts a flag where the verb belongs and is refused like anything else, which is the narrow shape the launch line
/// needs rather than a rule about which verbs are trusted. Nothing else about the command is read — no flag, no
/// argument, no `--` — so a first word that is not the helper's changes no other word's answer.
pub fn root_refusal_for(program: &str, uid: u32, command: &str) -> Option<String> {
    if command.split_whitespace().next() == Some(HELPER_VERB) {
        return None;
    }
    (uid == ROOT_UID).then(|| {
        let program = if command.is_empty() {
            program.to_string()
        } else {
            format!("{program} {command}")
        };
        format!("this runs as you, drop the sudo: {program}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_is_refused_and_a_normal_uid_is_not() {
        assert_eq!(
            root_refusal(ROOT_UID, "status"),
            Some("this runs as you, drop the sudo: holosmith status".to_string())
        );
        assert_eq!(root_refusal(1000, "status"), None);
    }

    #[test]
    fn a_role_binary_names_itself_in_the_refusal() {
        assert_eq!(
            root_refusal_for(
                "holosmith-proxy",
                ROOT_UID,
                "egress --listen 127.0.0.1:3128"
            ),
            Some(
                "this runs as you, drop the sudo: holosmith-proxy egress --listen 127.0.0.1:3128"
                    .to_string()
            )
        );
        assert_eq!(
            root_refusal_for("holosmith-session", ROOT_UID, ""),
            Some("this runs as you, drop the sudo: holosmith-session".to_string())
        );
    }

    #[test]
    fn the_refusal_names_the_command_as_typed_and_a_bare_run_names_none() {
        assert_eq!(
            root_refusal(ROOT_UID, "doctor --full"),
            Some("this runs as you, drop the sudo: holosmith doctor --full".to_string())
        );
        // The sentence ends at the program name: a trailing space would be a command with nothing in it.
        assert_eq!(
            root_refusal(ROOT_UID, ""),
            Some("this runs as you, drop the sudo: holosmith".to_string())
        );
    }
}
