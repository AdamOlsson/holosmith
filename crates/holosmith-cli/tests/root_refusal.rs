//! A root invocation is refused with one sentence, before any verb, subcommand or flag is read (ADR-0090).
//!
//! The decision takes a uid ([`holosmith_cli::identity::root_refusal`]), so both answers are drivable here without a
//! root account: uid 0 gets the sentence, an ordinary uid gets `None`. The verbs are **enumerated from clap's own
//! command** rather than listed here, so this measures that the sentence is the right one for every name clap knows
//! and widens by itself when a verb is added. That the check sits before `Cli::parse`, so that no verb but the
//! helper's can be exempt, is a structural fact this suite cannot measure: it is argued in `main.rs`.

use std::process::Command;

use clap::CommandFactory as _;

use holosmith_cli::cli::Cli;
use holosmith_cli::identity;

/// The sentence a root invocation gets, with the typed words where they belong.
///
/// A second copy of the text on purpose: the operator reads this line, so a change to it has to be a change here.
fn sentence(typed: &str) -> String {
    format!("this runs as you, drop the sudo: holosmith {typed}")
}

/// A readable uid that is not root: no account needs to exist for the decision to be asked about it.
const ORDINARY_UID: u32 = 1000;

#[test]
fn every_verb_is_refused_with_the_same_sentence() {
    // The verb list is clap's rather than this file's: the sentence is the right one for every name clap knows, and a
    // verb added later is measured without an edit here. The one name that is not refused is the helper's, and it is
    // excluded by the constant the decision reads rather than by a word spelled here. That no *other* verb has an
    // exemption is argued in `main.rs`, where the check sits before `Cli::parse` and so before any verb is visible —
    // not here, where the decision only ever prints the words back.
    let verbs: Vec<String> = Cli::command()
        .get_subcommands()
        .map(|verb| verb.get_name().to_string())
        .collect();
    assert!(
        !verbs.is_empty(),
        "clap named no verbs, so nothing was measured"
    );
    assert!(
        verbs.iter().any(|verb| verb == identity::HELPER_VERB),
        "clap has no `{}` verb, so the exemption's name is stale",
        identity::HELPER_VERB
    );
    for verb in &verbs {
        assert_eq!(
            identity::root_refusal(ORDINARY_UID, verb),
            None,
            "the verb `{verb}` is refused for an ordinary uid"
        );
        if verb == identity::HELPER_VERB {
            continue;
        }
        assert_eq!(
            identity::root_refusal(identity::ROOT_UID, verb),
            Some(sentence(verb)),
            "the verb `{verb}` is not refused with the one sentence"
        );
    }
}

#[test]
fn the_helpers_verb_is_the_one_uid_zero_may_reach() {
    // The helper runs inside a session's container, where `--user` is the data root's owner and may legitimately be 0.
    // Its own sentence is absent rather than different: a root session's helper has to start.
    for typed in [
        "pty",
        "pty --protocol 1 -- pi --approve --continue --model claude-sonnet-4.5",
    ] {
        assert_eq!(
            identity::root_refusal(identity::ROOT_UID, typed),
            None,
            "`{typed}` is a session's helper and was refused"
        );
    }
}

#[test]
fn the_exemption_is_the_first_word_and_nothing_else() {
    // Narrow on purpose: a global flag puts the verb out of the first word's place, and a verb that merely names the
    // helper later is still a refused one. This is the shape the launch line has — `holosmith pty --protocol 1 -- pi`
    // — and not a rule about which words are trusted.
    for typed in [
        "--config /etc/holosmith.toml pty --protocol 1 -- pi",
        "version pty",
        "ptyish",
    ] {
        assert_eq!(
            identity::root_refusal(identity::ROOT_UID, typed),
            Some(sentence(typed)),
            "`{typed}` was exempted by a word that is not the first one"
        );
    }
}

#[test]
fn the_decision_reads_no_verb_and_no_flag() {
    // The decision is a uid and the words that were typed, nothing else: a word that is not a verb, and a flag no
    // command has, are refused exactly like a real verb — which is what "no verb has an exemption, and no flag
    // bypasses the check" means where the enumeration above cannot see.
    for typed in [
        "not-a-verb --force",
        "not-a-verb --unknown-flag /x",
        "version --json",
    ] {
        assert_eq!(
            identity::root_refusal(identity::ROOT_UID, typed),
            Some(sentence(typed)),
            "`{typed}` is not refused with the one sentence"
        );
    }
}

#[test]
fn a_bare_invocation_names_no_command() {
    // An operator who typed nothing has nothing to be told to retype: the sentence ends at the program name
    // rather than at a trailing space.
    assert_eq!(
        identity::root_refusal(identity::ROOT_UID, ""),
        Some("this runs as you, drop the sudo: holosmith".to_string())
    );
}

#[test]
fn the_binary_runs_a_verb_as_an_ordinary_account() {
    // The refusal is a refusal of uid 0 and of nothing else: this suite runs as the operator, and `version` is the
    // verb that reads no file and writes none, so it is the one that proves dispatch is still reached.
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .arg("version")
        .output()
        .expect("the test binary path from CARGO_BIN_EXE_holosmith runs");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "",
        "`holosmith version` refused an ordinary account"
    );
    assert!(
        output.status.success(),
        "`holosmith version` exited {:?}",
        output.status.code()
    );
}
