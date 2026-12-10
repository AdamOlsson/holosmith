#!/usr/bin/env bash
# The commands `scripts/verify.sh` and `scripts/gate-quick.sh` must run with the same bytes, the one predicate they
# must agree on — whether a built web app is present — and the gate of record's last line, in the three shapes there
# are, with the sentence a selected run prints above it.
#
# Why a file rather than two copies: `verify.sh` is the gate of record and a worker's quick gate may only
# say *broken* — never *proven* — so the only thing that makes its verdict mean anything is that it fails on
# exactly what the gate of record fails on. A clippy flag changed in one and not the other turns a worker's
# green into the parent's red, which is the one failure this arrangement cannot tolerate.
#
# Sourced, never executed, and it sets **no** shell option: both callers keep their own `set -euo pipefail`,
# and a sourced file that changed a caller's options would change what the gate does. The commands are arrays
# rather than functions because `verify.sh`'s `run_phase` prints the command it ran (`ok fmt: cargo fmt --check`);
# a function name would print `gate_fmt` instead and the gate's log would stop naming the command itself.

# The embedded-app assertions in `web.rs` carry a `HOLOSMITH_REQUIRE_WEB=1` arm — a placeholder build is legal
# (ADR-0007), so the tests cannot assert a real app unless a build says one exists. Setting it for the test phase
# only, when a build is present, is what makes those assertions bite rather than pass vacuously.
#
# **Present is not the same fact as built by the run that asserts.** `web/dist` is git-ignored and is the artifact of
# whatever last wrote it, so a predicate over its existence answers a question about the checkout's history and not
# about this run — which is why both callers run a `web` phase, `scripts/build-web.sh`, under this same predicate and
# ahead of the phase that asserts. That rebuild is what makes the arm hold by construction. A tree with no `web/dist`
# is the other legal shape: the arm is not set, and the placeholder is what the assertions see.
#
# It is **scoped to one invocation** rather than exported: `scripts/check-embed.sh`'s second case builds with
# `web/dist` removed and *requires* the placeholder, so an exported variable would fail the `embed` phase.
#
# And the predicate stays a presence test rather than a freshness one: a freshness test would turn a stale app from a
# red line into a silent non-measurement, and the `web` phase is what makes presence mean "this run built it".
gate_web_present() {
  [ -f web/dist/index.html ]
}

# Read by the callers that source this file, which is why shellcheck sees them as unassigned. Anything else
# in here is a second spelling of the gate, so keep it to the commands, the predicate, the line, and the reasons.
# shellcheck disable=SC2034
GATE_FMT=(cargo fmt --check)
# shellcheck disable=SC2034
GATE_CLIPPY=(cargo clippy --all-targets -- -D warnings)
# The `web` phase, spelled once for the same reason: a command written in each caller is the drift this file stops.
# shellcheck disable=SC2034
GATE_WEB=(scripts/build-web.sh)

# The gate of record's last line, and the one sentence a selected run prints above it:
# `gate_summary <assertions> <checks_not_measured> <in_session> <selection> <cases_run> <cases_total>`, with
# `gate_not_run <selection> <cases_run> <cases_total>` for that sentence.
#
# It lives here because a case of the gate measures it: `scripts/verify.sh` sources this file, so `case_gate_summary`
# calls the function rather than a copy of its text, and every shape is one spelling a phase can assert instead of a
# `printf` at the end of a 16 000-line script that nothing reads. `scripts/gate-quick.sh` sources this file too and does
# **not** call it — a worker's footer is its own and already says the tree is not proven — so what the worker gate
# inherits here is still only the commands and the predicate.
#
# **A host's line is unchanged, whatever its counts are.** `verify: <n> assertions, ok` is the sentinel
# `prompts/orchestrate.md` polls for and the line `docs/gate.md` and the ADRs record green runs by, and a host that
# skipped half its cases still measured the tree a host can measure: `scripts/deploy.sh --with-gate` reads a gate by its
# status, its `SKIP ` lines and its failing line, never by this text, so a count on a host's line would rewrite a sentence
# documents quote for no fact a host run needs.
#
# **A selected run is a smaller run, and it says so in two lines.** `--case` and `--phase` make a run that is not every
# phase and not every case (ADR-0173), and its last line must not read as the proof: one axis has been refused `ok`
# since ADR-0171 (a session cannot measure the daemon's cases) and a selection is the other axis (the cases nobody
# named were never run at all). So a host's selected run names what it did not run in a sentence of its own above the
# last line — `gate_not_run`, printed only when a selection was made — and its last line carries the count it measured:
# `verify: <n> assertions over <k> of <m> cases, ok`. That `ok` is a true claim about the cases the run ran, and it is
# safe against the sentinel because the two lines cannot be confused: `verify: <n> assertions, ok` is not
# `verify: <n> assertions over <k> of <m> cases, ok`, so a reader polling for the first still answers only the run that
# measured the tree a host can measure.
#
# **A session's selected run adds the same clause and stays without `ok`.** The cases-run count is one dimension and
# the daemon is the other; a session's line keeps its own sentence, which is what stops a container's run reading as
# the proof, and gains only `<k> of <m> cases`. A selection never turns `ok` on in a session, because a session's run
# is never the proof whatever it selected.
#
# **A session's line withholds `ok` and says why.** A session's container carries no Docker daemon (ADR-0105 D6,
# ADR-0106), so the cases whose subject is a container, an isolation topology, an image or a machine run in one print
# one `SKIP` each and `ok` never follows them: `ok` over the daemon-free half is exactly the claim ADR-0171 exists to
# stop. The **exit status is 0 in both shapes** — a `SKIP` measures nothing and is never a red gate, and a session's
# run is a smaller proof and not a failed one.
#
# **<checks_not_measured> is this gate's own cases, and the sentence says whose they are.** It is the lines `skip`
# wrote (`scripts/verify.sh`), not every `SKIP` line a reader finds above it: `cargo test`'s daemon-shaped binaries,
# `scripts/build.sh` and `phase_serve`'s own tally print lines of their own, and a run keeps no log of its output to
# count them from — so "every `SKIP` line above" is a claim the script could not make true, and a reader who counted
# the log would find it false (ADR-0171 D2). `by this gate's own cases` is the scope, and it is in the sentence rather
# than only in a comment for that reason. A phase's own skip — `--no-build`, a tree with no `web/dist` — prints through
# `skip_phase` and is not counted, so the scope is exactly the cases; a counted skip is a case's whatever stopped it
# (no daemon, no python3, a socket path too long), which is why the clause after the colon is a claim about the run and
# not a cause claimed for each line.
#
# <assertions> and <checks_not_measured> are the run's own counts, <in_session> is 1 for a session's run, which
# `scripts/verify.sh` decides from `HS_SESSION_ID` alone — the product's own signal for telling a container from a
# host (ADR-0156 D1). No flag and no second variable: one fact, one spelling.
#
# <selection> is the caller's own words — `--case case_health`, `--case a --case b`, `--phase test` — and it is the
# **only** thing that decides whether a run was selected: empty is a run of every phase and every case, and anything
# else is a run of what those words named, whatever the counts then say. A selection naming every case still reads as
# a selection rather than as the proof, because the phases it skipped are not in any case count. <cases_run> and
# <cases_total> are the cases this run dispatched and the cases this gate has, counted from the gate's own lists at the
# call site rather than written down anywhere.
gate_summary() {
  local assertions="$1" unmeasured="$2" in_session="$3" selection="${4:-}"
  local cases_run="${5:-0}" cases_total="${6:-0}"
  if [ -n "$selection" ]; then
    if [ "$in_session" -eq 0 ]; then
      printf 'verify: %d assertions over %d of %d cases, ok\n' "$assertions" "$cases_run" "$cases_total"
      return 0
    fi
    printf "verify: %d assertions over %d of %d cases, %d checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven\n" \
      "$assertions" "$cases_run" "$cases_total" "$unmeasured"
    return 0
  fi
  if [ "$in_session" -eq 0 ]; then
    printf 'verify: %d assertions, ok\n' "$assertions"
    return 0
  fi
  printf "verify: %d assertions, %d checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven\n" \
    "$assertions" "$unmeasured"
}

# The sentence a selected run prints immediately above its last line: what it did not run, and which words asked for
# that. It is the half of the footer a host's `ok` cannot carry — the line above has to stay short enough to be read as
# one counting sentence, and the reason this run is smaller than the gate belongs in a sentence rather than in a
# parenthetical — and it is printed **above** the last line so that the last line stays the field a reader and
# `case_gate_summary` read with `tail -n 1`.
#
# `printed as SKIP above` is the scope, in the same spirit as `checks named above` in the other shapes: the phases a
# selection does not reach print one `SKIP <phase>:` line each through `skip_phase`, and this sentence claims exactly
# those and the cases they would have run — nothing about the `SKIP` lines `cargo test`'s daemon-shaped binaries or
# `phase_serve`'s tally print.
gate_not_run() {
  local selection="$1" cases_run="$2" cases_total="$3"
  printf 'verify: %s selected %d of %d cases, and every phase printed as SKIP above did not run\n' \
    "$selection" "$cases_run" "$cases_total"
}
