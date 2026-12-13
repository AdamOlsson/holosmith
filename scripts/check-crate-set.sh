#!/usr/bin/env bash
# Is this tree the lock set this project image vendored? Two markers, one answer:
# `/opt/cargo-vendor/.holosmith-cargo-lock` over `Cargo.lock`, and `/opt/npm-cache/.holosmith-web-lock` over
# `web/package-lock.json` — each written by the recipe's own `RUN`, in the instruction that vendored the thing, so it is
# derived and cannot disagree with what sits beside it (`docker/Dockerfile`, this project's recipe).
#
# **The crate set is the older half and the louder failure.** The image replaces crates-io with `/opt/cargo-vendor` and
# sets `[net] offline = true`, so a build that needs a crate the directory does not hold fails as "no matching package
# named `rand` found", over "location searched: directory source `/opt/cargo-vendor` (which is replacing registry
# `crates-io`)" — which reads as a dependency problem rather than as the stale image it is — and `cargo update` then
# exits 0 having changed nothing. The npm half is the same shape one ecosystem over: a `web/package-lock.json` edit alone
# does not move the image's tag (that is a content address over the recipe's text), so a session's `npm ci` reports a
# package the tree declares and the offline cache does not hold.
#
#   scripts/check-crate-set.sh    exit 0: both locks are the image's, or there is no marker at all
#                                 exit 3: a marker is another lock's digest — the image is stale, and the sentence names
#                                         which of the two sets it is
#
# **The name is the crate set's, and the second marker is not a rename.** Two gates, an ADR and a project's own copy
# point at this file by name, and one rule holds both halves: a marker a recipe writes beside what it vendored, compared
# with the tree's own file, so a stale image is one sentence rather than a hunt.
#
# **This is this repository's own check, and not a product mechanism.** This repository is a project like any other
# (ADR-0126) and its image is the one `docker/Dockerfile` builds, so this file plus that recipe's two `sha256sum`
# clauses is how *this project* finds a stale image: both gates run it before their first phase. Nothing in the
# `holosmith` binary knows either marker's path, invokes this file, or compares a project's lock set — a project that
# vendors content writes its own two halves by copying these, and this is the reference implementation (ADR-0127). That
# is why the sentences below name no project but this one, and why "the image" in them means this repository's. The one
# caller that is neither a gate nor a person is a promotion's press: it asks this tree's own `scripts/deploy.sh
# --check`, which runs this file inside that image and refuses the press on its 3 (ADR-0187).
#
# Absent means "not a session": a host carries no marker because it fetches its packages, so that is a pass and not an
# error. `HOLOSMITH_CRATE_SET` and `HOLOSMITH_WEB_LOCK` override the markers' paths, which is what makes a mismatch
# measurable without root and without an image; only the paths move, never the sentences. Nothing goes to stdout: a
# preflight that chatters is noise in every run's first lines, and every failure prints its sentence on stderr.
#
# The markers' paths are literals with one reader of their content — this script — and one test that asserts the recipe
# writes them, `crates/holosmith/tests/images.rs`; their one writer is the recipe. A spelled literal is cheaper to follow
# than a shared definition a Dockerfile's `RUN` would have to carry too, so the paths are spelled here rather than
# sourced from `scripts/gates.sh`.

set -euo pipefail

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

stale=0

# One marker, one tree file, and the symptom a session sees when they disagree: the tail of both sentences is the same
# words, so "rebuild this project image on this host" has one spelling whichever set is stale.
check() {
  local marker="$1" lock="$2" symptom="$3" vendored current
  if [ ! -f "$marker" ]; then
    return 0
  fi
  vendored="$(tr -d '\n' <"$marker")"
  current="$(sha256sum "$lock" | cut -d' ' -f1)"
  if [ "$vendored" = "$current" ]; then
    return 0
  fi
  printf "check-crate-set: %s names a different %s (%s) than this tree's (%s), so %s: rebuild this project image on this host (holosmith image build holosmith --force), because this is a stale image and not a code fix.\n" \
    "$marker" "$lock" "$vendored" "$current" "$symptom" >&2
  stale=1
}

check "${HOLOSMITH_CRATE_SET:-/opt/cargo-vendor/.holosmith-cargo-lock}" Cargo.lock \
  "a crate this tree needs is missing from the image and cargo reports it as not found in the registry index"
check "${HOLOSMITH_WEB_LOCK:-/opt/npm-cache/.holosmith-web-lock}" web/package-lock.json \
  "a package this tree needs is missing from the image and npm reports it as not found in the offline cache"

[ "$stale" = 0 ] || exit 3
