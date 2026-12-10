#!/usr/bin/env bash
# The commands `scripts/verify.sh` and `scripts/gate-quick.sh` must run with the same bytes, and the one
# predicate they must agree on: whether a built web app is present.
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
# in here is a second spelling of the gate, so keep it to the commands, the predicate, and the reasons.
# shellcheck disable=SC2034
GATE_FMT=(cargo fmt --check)
# shellcheck disable=SC2034
GATE_CLIPPY=(cargo clippy --all-targets -- -D warnings)
# The `web` phase, spelled once for the same reason: a command written in each caller is the drift this file stops.
# shellcheck disable=SC2034
GATE_WEB=(scripts/build-web.sh)
