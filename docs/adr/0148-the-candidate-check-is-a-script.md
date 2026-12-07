# The candidate check is a script, and a rollback is judged against a floor

`holosmith smoke` was the last step of the machine's lifecycle still implemented as a verb. ADR-0134 moved install,
repair, upgrade and rollback to `scripts/deploy.sh` and left the binary as the server; the smoke run survived because
ADR-0081 D1 had refused a script, and that refusal's reason was the spec's "item 10's steps are implemented by
`holosmith upgrade <binary>`" — a sentence that retired with the verb it named. What the smoke run is called by is
`scripts/deploy.sh`'s `smoke` phase and `scripts/verify.sh`'s `case_smoke`, and both are shell. So the last verb goes
the way of the four before it: **the candidate check is `scripts/smoke.sh`**, and it sits between the drain, the restart
and the health poll on the same footing as them.

**The check does not change.** No provider call, the key proxy started and joined and never exercised, every name
prefixed `smoke_`, three exit codes with the same meanings, and a run that leaves nothing behind.

## D1 — the script, its interface and its three endings

`scripts/smoke.sh --binary PATH --root DIR [--config PATH]`.

Both required paths, and that is a small narrowing the verb did not have: `--binary` defaulted to the running
executable, and a script is not the candidate, so there is nothing to default to. `--root` defaulted to
`<data_root>/smoke`, which is a read of the machine's config for a value the deploy already knows — it passes
`<data>/smoke` — and one config fact is enough (`docker_host`, D4).

The run prints a `smoke: <step>:` line as each step's evidence lands, and its outcome last. The steps are `main`'s
order — the binary, `git`, the root and its project, the config, the daemon, the image, the candidate, the session it is
driven through — and then the cleanup and the verdict. The config is written **before** the daemon is asked anything, so
a refusal leaves an operator a file to read. The verdict is the last line and one of three:

```text
smoke: ok
smoke: failed: <sentence>
smoke: cannot run: <sentence>
```

`deploy.sh`'s smoke phase reads the second and third by their prefixes — the verb's `holosmith smoke: <sentence>` was
the same idea with the binary's name in front — and maps the codes one to one, unchanged: **0** `ok`, **1** `failed`,
and **2** `skipped` with the child's own sentence and the run going on. The three phase lists keep their membership and
order, so `scripts/verify.sh`'s four assertions on them are untouched.

## D2 — the recipe rides in the script

`crates/holosmith/images/smoke.Dockerfile` was embedded with `include_str!`, and a script needs its own copy of the
recipe. There is no verb that prints an embedded recipe, and adding one would put a verb back for the sake of a file.
So the recipe is `scripts/smoke.sh`'s `smoke_recipe`: a function that writes the Dockerfile to stdout, used by the run
to fill its build context and by the gate to read the recipe back.

**It rides inside the script because `--ssh` sends five files.** A machine with no checkout is sent this script, its two
templates, the smoke script and the artifact, and all five digests are compared there. A recipe beside the script would
be a sixth file, and the smoke script is what the target's smoke phase *runs* — so it has to travel, and once it does,
a separate recipe is one more thing to carry for no reader.

The recipe's `FROM` is the base recipe's own digest-pinned line, and the comparison that held the two together moved
with the recipe: it is a `case_smoke` assertion now, reading `smoke_recipe`'s last `FROM` out of the script and
`crates/holosmith/images/base.Dockerfile`'s out of the crate (ADR-0126 D5). Two pinned files drift, and an image built
from a base nobody pinned is the defect nothing else would notice.

The image is still `holosmith-smoke:<version>`, labelled `org.holosmith.smoke-recipe-sha256` with the SHA-256 of the
recipe's bytes and the candidate's, so the same candidate and the same recipe are not built twice. The version is the
candidate's own, read from its `version` line: the verb's tag was compiled into the binary that *was* the candidate.

## D3 — the judgement stays a pure function, in shell

`judge <log> <status> <reason>` is the three facts the check asserts, in one function with no side effects: the log's
first line is the launch line and names the helper's protocol and pi after the `--`; what follows it holds the fake's
own drawing; and the row ended `stopped` with `pi_exit`. It prints the sentence naming what is missing, or the byte
count on a pass, and its status says which.

The verb's `#[test]` arms were what made "a failed promotion" measurable without a daemon. In shell they become
`case_smoke`'s arms over synthetic `session.log`s — the pass, no launch line, no terminal bytes, and a row that ended
for another reason — run through `bash -c '. scripts/smoke.sh; judge …'`. The script is sourceable for exactly that
reason: `main` is behind `if [ "${BASH_SOURCE[0]}" = "$0" ]`, so the recipe and the judgement have readers a source can
reach and the run happens only when the file is executed.

Three strings now cross the language boundary — `fake_pi::TERMINAL_LINE`, `exit::PI_EXIT` and `exit::LOG_FILE` — and
two spellings of one string silently drift. `tests/fake_pi.rs` reads `scripts/smoke.sh` and fails if the script does not
carry the binary's own value of each.

## D4 — what the script needs from the machine

The run needs `tar` (the build context is an archive on stdin, which is how the daemon is handed the candidate's own
bytes), `timeout` (every read and the image build are bounded), `od` and `head` (the ELF header is read from the bytes)
and `git` (the session's one-commit project). All of them but `tar` were already a deploy's or a gate's prerequisites;
`AGENTS.md` names them together.

**One config fact reaches the run: `docker_host`.** The verb read the whole config through `Config::load` and used one
key; the script reads that one key out of the file, and when it is absent the `docker` CLI's own default applies —
which is what the binary did too, since `Docker::new(None)` passes no `-H`. Nothing else from the machine's file reaches
a smoke run: the smoke config is the run's own, and it is written before the daemon is asked anything, so a refusal
leaves an operator a file to read.

**The ELF reading is `scripts/deploy.sh`'s `elf_machine`, spelled again in the same shape.** The deploy reads `e_machine`
from the bytes with `od`, deliberately not with `readelf`, because the machine that deploys may have no program it can run
except the file it is sending; the smoke run reads the same field the same way and adds the two facts a release artifact
must have: `e_type` is `ET_EXEC` (a static-PIE is refused) and no `PT_INTERP` program header. That is the rule
`builder::artifact_problem` states, and it is stated in Rust still: **`artifact_problem` stays**, with `tests/build.rs`
as its only caller, because it is the one place the rule and its three sentences are written down and the shell's
readings are what those tests are read against. `builder::daemon_problem` and `builder::tail` had exactly one caller —
the verb — and they retire with it.

## D5 — a rollback is judged by the tree that asks for it, against a floor

`--rollback` points the run at the older release's own binary, and `smoke` is in rollback's phase list. With the verb,
an old release judged itself: its own compiled-in assertions, its own recipe. With a script, **the current tree judges an
older candidate**, and an assertion newer than that release turns a good release red. That is the trade this decision
accepts, and it is worth stating exactly where it bites.

The floor has two halves, because the script hands the older candidate a config as well as reading its log:

- **The smoke config's key set.** `base_image` (ADR-0117) is the newest key it carries, and a release older than that
  rename refuses the file at its first line — measured by hand against a build from a week before it, which answers
  `<config>:10:1: base_image: unknown key` and exits before its banner.
- **The three launch facts.** The session's log begins with a line that starts `launched ` and names `pty --protocol`
  and `-- pi --approve`; the fake's line is in the log after it; and the row is `stopped` with `pi_exit`. Those have
  held since the container's main process became the terminal's helper (ADR-0137) and the terminal's bytes became the
  record (ADR-0144).

Both halves are already behind the release trees this lifecycle writes: `releases/<tag>/` is written by
`scripts/deploy.sh`'s release phase (ADR-0134), which is newer than either change, so a release behind the live one in
this tree's order has met both — it was deployed by a script that is newer than the keys it wrote.

A release older than that would fail this phase, and the run stops before the drain with the script's sentence, the
candidate's own log under it and nothing touched: the operator's `--to TAG` names a release that meets the floor. The
old verb did not have this hole because an old release judged itself with its own compiled-in assertions and its own
config text — which is exactly the property this change gives up in exchange for one implementation of the check, in
the tree that is deploying.

**The alternative was to drop `smoke` from rollback's phase list** and let a rollback promote an unmeasured candidate,
saying that the older release judged itself when it was first promoted. That is refused: a rollback is the moment the
machine has least evidence about what it is switching to, and the phase list's membership is the contract
`scripts/verify.sh` reads back. Keeping the phase and stating the floor is the smaller claim, and it is falsifiable —
the gate runs the script against the artifact this tree builds.

## D6 — what retires, and one verb that stays

`crates/holosmith/src/smoke.rs` and `crates/holosmith/src/commands/smoke.rs` are deleted, with the `Smoke` variant in
`cli.rs`, its arm in `main.rs`, `images::SMOKE_DOCKERFILE`, `images::smoke_image`, and
`crates/holosmith/images/smoke.Dockerfile`. `holosmith --help` has no `smoke`, and no variant is left to reach one.

**`holosmith container fake-pi` stays.** It is not a lifecycle verb: the smoke image's `/usr/local/bin/pi` is a wrapper
that execs it, so the launch, the helper's mount and the version check a smoke run exercises are the shipped ones. A
script cannot be a container's `pi`.

## What supersedes what

This supersedes ADR-0081, and supersedes in part ADR-0126 D5 (the smoke recipe's location and the test that holds its
`FROM`), ADR-0114 D3 and its D1 `procps` reason (the same two readings, and the spawner that reason named), ADR-0134
D6 and ADR-0078 (the `--ssh` copy is five files and eight children, not four). ADR-0137's account of what the run
asserts still holds — `judge` is `assert_terminal` in shell — and ADR-0134's "the binary is a server" is now true of the
whole verb list: `doctor`, `status`, `logs`, `drain`, `image`, `project`, `key`, `config`, `uninstall`, `proxy` and
`pty` are questions a machine asks about itself, and the candidate check is not one of them.
