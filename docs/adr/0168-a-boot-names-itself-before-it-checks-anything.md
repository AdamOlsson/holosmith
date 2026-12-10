# A boot names itself before it checks anything, so a refusal says where it is

A promotion was refused by a `FAIL serve/banner` whose capture was **empty** — the sentence the gate prints for that
ending is

```text
FAIL serve/banner: serve printed nothing at all within 30s …
```

and an empty file cannot be told apart: a machine busy enough to be slow, a pre-flight that was never going to answer,
and a boot that was going to refuse are one empty capture. The run was `scripts/verify-in-container.sh` on a host whose
daemon had already forked tens of thousands of processes for the run's own image builds and container cases.

ADR-0165 D3 had already given that ending its own sentence rather than letting it read as "serve printed no
control_listen line: ", which was the right correction and not a fix: the sentence could say *that* the boot had not
reached a line, because it could not say which step it was in — `serve` printed its four header lines (`log`,
`holosmith`, `config`, `data_root`) only **after** the pre-flight (`docker`, `git`, the disk), the backend's start and
the self-test a Docker boot runs, so every one of those steps was invisible while it ran and after it refused.

## D1 — The four lines that depend on nothing are printed before the pre-flight

`serve` writes `log <filter>`, `holosmith <version> target <target> role <role> backend <backend>`,
`config <describe>` and `data_root <path>` to stderr as soon as it knows them — after the config is read, the CLI
overrides applied and the data root created with the deploy's mode, and **before** the pre-flight — and the three that
need the bound listener and the migrated database (`control_listen`, `control_origin`, `database … schema …`) stay
after `bind` where those exist.

- **The order and the count do not change.** Seven lines in the same order, which is what `tests/serve_cli.rs` pins byte
  for byte; the split is invisible to a reader of a healthy boot and is the whole point of a refused one.
- **An empty capture stops being possible** for anything the pre-flight can do, so `wait_for_banner`'s "printed nothing
  at all" arm is now a fact about one thing: a boot that did not get past reading its config and creating its data root.
- **A refusal names its step.** The four lines say which build, which config and which data root the refusal is about,
  and — with the other half of this decision, D2 — the sentence the gate prints says which step followed the last line
  the boot wrote.

`VersionInfo::current()` moves up with the lines, because the header prints it. `Runtime::started` does **not**: uptime
is `/api/health`'s zero, and a pre-flight that can take half a minute would move it before the work it is measuring.
The header prints `backend` from the config for the same reason a reader does not care which struct holds it — the word
is the same one `runtime.backend` spells.

## D2 — The gate's sentences say the step, not only the lines

`scripts/verify.sh`'s `wait_for_banner` keeps its four arms, each still a fact about what it measured:

- **nothing at all, and the boot is gone or still there** — it did not get past reading its config, applying its
  overrides and creating its data root, and that is what the sentence now says, instead of the pre-flight it can no
  longer be.
- **lines and no banner** — the sentence names the **last line it printed** and the step after that line,
  `banner_next_step`'s map of one line to one clause: after `data_root` come the pre-flight, the backend's start and the
  self-test; after `control_listen` comes `control_origin`, and no arm is needed for `control_origin` itself because the
  wait returns as soon as it and `control_listen` are both there. A line that is none of the seven — a refusal, or a
  `tracing` line — is written **inside** the startup sequence rather than past it, so its clause names no step and says
  that line is the only word on where the boot stopped. "Printed lines" with no step in it was the whole of the first
  arm, which is this ADR's own subject one level down.

`scripts/check-static.sh` carries its own copy of the number and its own two sentences, and gets the same correction: a
container that printed nothing at all never reached the artifact's first line, and one that printed lines and no
`control_listen` reached the artifact and stopped inside it. It names the last line too.

`case_docker_preflight` measures the same fact at the artifact layer: a Docker boot whose `docker_host` names a socket
nothing answers on must print the four header lines **first** and then its refusal, which is the one pre-flight failure
this gate can arrange without a daemon. The unit-level arm is
`tests/serve_cli.rs`'s `a_refused_preflight_prints_the_four_header_lines_and_then_the_refusal`.

## D3 — What was rejected

- **A heartbeat line per pre-flight step.** A second kind of line, written for one reader (a failing wait) and read by
  every reader of every healthy boot, to describe steps that are one call each. The four lines that already existed say
  which boot the reader is looking at, and that is what makes a capture useful.
- **A duration derived from a baseline this run measured.** A number that adapts to the machine is still a number
  nobody can defend: the same file, empty, argued about for thirty seconds. What was missing was not budget, it was a
  line.

## D4 — What is measured, and where

- **`cargo test --test serve_cli`**: the seven startup lines in order and unchanged, and the new refusal test — a
  `--backend docker` boot against an absent socket, which refuses in the pre-flight on any machine with no daemon,
  asserting that the first four lines are the header, that the refusal follows them, that no `control_listen` appears
  and that no database was opened.
- **By hand, in this change's own turn**: `wait_for_banner` extracted from `scripts/verify.sh` and driven against each of
  its endings — a banner; `control_listen` without `control_origin`, alive; the four lines followed by a refusal, alive;
  nothing at all, alive; nothing at all, exited 7; the four lines, exited 3 — and against `target/debug/holosmith`
  itself in a Docker boot whose pre-flight refuses (four lines, then the sentence, exit 1, no `app.db`) and in a healthy
  stub boot (seven lines, the wait returns 0).
- **Not measured by this change**: a full `scripts/verify.sh`, so `case_docker_preflight`'s new assertion and every
  in-situ `wait_for_banner` reading are the parent run's to prove. `docs/gate.md` needs no change: it records what a
  boot costs, and the split moves four lines before a check rather than adding any.
