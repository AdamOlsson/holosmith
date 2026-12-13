#!/usr/bin/env bash
# The machine's whole lifecycle, in one command: install a fresh machine, upgrade a running one, repair a machine that
# already holds these bytes, roll back — and do any of it on another machine over ssh (`--ssh`).
#
# Usage: scripts/deploy.sh [--root DIR] [--config PATH] [--binary PATH] [--no-build]
#                           [--role auto|server|hub|both] [--rollback [--to TAG]]
#                           [--with-gate] [--report PATH] [--commit SHA]
#                           [--no-drain] [--wait 10m] [--dry-run] [--verbose] [--quiet]
#                           [--ssh USER@HOST] [--check]
#
# The mode is decided by **bytes**, and no flag can force it: a run whose `current` resolves to nothing installs, one
# whose `current` holds exactly this binary repairs, and anything else upgrades. So a run through `current/holosmith`,
# from `dist/…` or from `~/Downloads` classifies correctly, and a second run of the same bytes is a repair rather than
# an install over itself. **Those bytes are the ones this run installs**, which a run that builds only writes in its
# build phase — so such a run reads the mode twice: the build phase's own line comes first, then the reading the run
# acts on, and a build that wrote something other than what `dist/` held (the previous build's bytes) says the run is a
# promotion and not a repair of the tree it found. `--rollback` is the one override: it is the machine asking to go
# back, so no artifact is compared and nothing is installed.
#
# A run prints one line per phase, `deploy: <phase>: <ok|changed|skipped|failed>`, after `deploy: mode: <mode>`, and
# the first `failed` ends the run. Which phases a mode has is the contract:
#
#   install    build preflight images tree release switch enable linger health full
#   upgrade    build preflight images smoke drain tree release switch restart health prune
#   repair     build preflight health — a tree that already holds exactly this binary, measured and not touched:
#              nothing is written and nothing is restarted, and the health phase is the epoch poll below
#   rollback   preflight images smoke drain release switch restart health — no tree write, no release write and no
#              prune: the release it switches to is one the tree already holds
#
# **A run given `--with-gate` leads with `gate`**, and that is the whole of what the flag adds to the list: the candidate
# tree's own verification runs before the mode's first phase, so a tree that does not prove itself costs the machine
# nothing — no smoke run, no drain, nothing written or switched. It is a phase rather than a wrapper around
# the run so its line is read like every other phase's, and it is what a promotion started from the browser has instead
# of a human's `--acknowledge-review` (ADR-0110 D2). The word stays one of the four because the four are this header's
# contract; the verdict is in the line's sentence and in the report. A repair, a rollback and a plan promote nothing, so
# the phase is `skipped` with that sentence — a repair only when the bytes are final: a repair that builds may turn out
# to be a promotion once the build has run, and skipping the gate for it would promote an unproven tree.
#
# `ok` is a phase that found nothing to do, `changed` one that did something, `skipped` one that did not run or could
# not finish its own work — the sentence on the line says which of the two, and never leaves the reader to guess — and
# `failed` one that stopped the run. A live run's last line is `deploy: live: <control origin>`; a tree whose unit is
# not the one this account's manager loads is installed and not started, and its own lines carry the commands that
# finish it.
#
# **A restarted release is polled for twenty seconds**, not for `--wait`: that is the window `holosmith upgrade` gives
# a release it has just restarted (`promote::WINDOW`), and no flag moves it there or here. `--wait` is the drain's and
# a boot's — how long a drain may wait for the turns that are running, and how long an install's or a repair's health
# phase may wait for a process to answer. A poll that runs out on an upgrade puts `current` back where it was, once,
# and says where the log is; a rollback does not guess at all.
#
# What it writes: the install tree under `--root`, the config `--config` names (or `~/.config/holosmith.toml`), the
# user unit beside that config, and its log at `<data>/deploy.log`. **The log is under the data root because that is
# the tree the run describes**, so a run pointed somewhere else leaves the operator's own install alone; and the root
# and its data root are made before the build phase, because a log has to exist before the first phase it describes.
# `--dry-run` writes nothing at all, log included, so its plan is its output and nothing else. A **repair** writes its
# own log line and nothing else: the tree it describes already holds every file it would have written. An **upgrade**
# leaves what is already there — a live release is never reseeded, and the config is written only where the renderer's
# own output differs — and a **rollback** writes its log line and one symlink, nothing else.
#
# **The config is the live release's, and a switch back hands that release the file it found** (ADR-0184). The tree phase
# writes this binary's whole key table over the machine's file, and the walk refuses a key a release does not know — so a
# release that has added or removed a key refuses the other release's spelling of it. An **upgrade** therefore asks the
# release `current` names, with its own binary, whether it can load the file as it stands, and refuses at the preflight —
# naming both releases and the key, before a smoke run, a drain or a write — when it cannot; and a run that ends with
# `current` still naming the release it found puts the bytes it found back before that release is restarted, so its
# ending says so. `docs/config.md`'s "Keys that are gone" is the order an operator is meant to follow.
#
# It never escalates: no `sudo`, no account to create, nothing outside the root, the config, the unit and the log.
# A command that needs root is printed for you to run.
#
#   --root DIR          the install tree (`HOLOSMITH_ROOT`, else `~/.local/share/holosmith`)
#   --config PATH       the config file (`~/.config/holosmith.toml`). A path named here must exist — the binary
#                       refuses an explicit config that is not there, and this script is of one mind with it — while a
#                       machine with no config file is the *default* path, which this run renders from its template
#   --binary PATH       install this artifact instead of the one a build leaves. An install's or an upgrade's, and
#                       refused with `--rollback`: the release a rollback switches to is the tree's own
#   --no-build          use the artifact already under `dist/` instead of running `scripts/build.sh`
#   --role ROLE         the half this run installs: `auto` (the config's own role, which is what `install` asks for),
#                       `server`, `hub` or `both`. The role the machine *ends* with is the union of that half with the
#                       config's own (`deploy::union`), so a fresh machine — whose default role is `both` — ends at
#                       `both`, and `--role hub` alone is how a fresh install builds no images. **A machine that is a hub
#                       is a config that says `role = "hub"` before the run**: the preflight asks its questions with the
#                       config's role, so Docker and git are still asked on a machine whose config is the defaults, and
#                       that is the only order — the file first, then the deploy
#   --wait DURATION     how long a drain may wait for the turns that are running, and how long an install's or a
#                       repair's health poll may wait for a process to answer (`10m`)
#   --no-drain          do not drain: the turns running when the release is switched are ended by the restart, and the
#                       drain line says so. The flag is the upgrade's and the rollback's; an install and a repair
#                       have no work for it
#   --rollback          switch `current` back one release in the tree's own order instead of installing anything
#   --to TAG            the release a rollback switches to; without it, the one behind the live release
#   --with-gate         prove the candidate tree before the promotion's phases: `[update] source`'s own
#                       `scripts/verify-in-container.sh`, after `df -Pk` has answered that ten gigabytes are free on that
#                       tree's filesystem. The wrapper composes the image tag from the tree, so this run names no image
#                       and removes `HOLOSMITH_VERIFY_IMAGE`/`HOLOSMITH_BASE_IMAGE` from the environment it hands over.
#                       A gate that ends `refused`, `stale crate set` or `could not verify` ends the run there, before
#                       anything touches the machine
#   --report PATH       write the run's record there: `state`, `since`, `candidate`, `gate`, `artifact`, `steps` and
#                       `detail`, first `running` and then for the ending, in the shape `GET /api/update` answers
#   --commit SHA        the commit the gate must find on `[update] source`'s `master`; a `master` that is another commit
#                       is a refusal before the gate runs. Needs `--with-gate`
#   --check             answer one question about the tree this script is in and exit: is it the crate set the image its
#                       own gate would run in was built from? It is what `scripts/verify.sh` asks before its first
#                       phase, asked where a gate has not been spawned yet, so a promotion's press can be answered
#                       instead of its opening seconds (ADR-0187). 0 is a matching set and every ending that measured
#                       nothing — no daemon, no `docker`, a tag that could not be composed — and 3 is a marker naming
#                       another lock. It is the whole invocation: no root, no config, no log, nothing written
#   --dry-run           print the plan and change nothing (the artifact has to be built already: a plan builds nothing)
#   --verbose           print every child's argv and output, on stderr, as it runs
#   --quiet             print only the phases that failed
#
#   --ssh USER@HOST    deploy on another machine: copy this script and the artifact this machine already has to
#                       USER@HOST over ssh, verify **both** copies there, and run the same script there as the ssh
#                       login's own account — no `sudo`, no second account, nothing to become (ADR-0078, ADR-0088).
#                       The target's architecture is read with `uname -m` before a byte is copied, so a build for
#                       another machine is refused for free, and each copy's digest is read back with `sha256sum` and
#                       compared with the bytes that left. What travels is `--role` (**the half the target
#                       installs** — `auto` is refused, because the config that would answer it is the target's),
#                       `--config` and `--root` (**the target's** paths, verbatim), `--binary`'s file as the artifact
#                       the copied script installs, and `--dry-run`/`--verbose`. Nothing is written here — no tree, no
#                       log, no report — because the run it describes is the target's: a machine with an installed
#                       release and no checkout upgrades by carrying the two files beside each other. Everything else
#                       a remote run cannot mean is refused with one sentence and exit 2.
#
# Exit codes: 0 the machine is live — or, on a tree whose unit is not the one this account's manager loads, installed
# or switched with the commands that finish it named on their own lines; 1 a phase failed, a repair's health phase
# included when nothing of this version answers; 2 this run could not happen here (a flag that has not landed, a missing
# artifact, a config named but absent); 4 the image build's pinned fetch did not answer, which is the same code
# `holosmith image build` answers and a host's network rather than a verdict (ADR-0111). A **smoke run that could not
# happen here** is the one fourth code that is not the run's: its phase says `skipped` with the binary's own sentence
# and the run goes on, because `skipped` is exactly "this machine did not measure it".
#
# **A gate's status becomes one of those four codes and never a fifth.** 0 and 1 are already this run's own words for
# "live" and "a phase failed"; 4 stays 4, because ADR-0111 gives that code to every layer of one fact — `scripts/
# verify.sh` writes it for a pinned fetch that did not answer, `server deploy` answers it for step 3 — and it is a host
# that did not answer rather than a verdict about the tree. Everything else the gate can answer — 3, 2, 125, 126, 127,
# 137, and the status a signal leaves — is **2**, this run could not happen here, because a gate that reached no verdict
# judged nothing: 3 is a stale crate set and a host act, 2 is the wrapper refusing to start, and the rest are `docker
# run`'s own. The gate's own status is in the report and in its line either way, which is where a reader who needs the
# difference looks.
#
# **`--check` is not a run, and its 3 is its own.** No phase answers 3, and the one flag that is a question answers two
# codes: 3 when a marker in the image the gate would run in names another lock, and 0 for every other ending — a
# matching set, and a question that could not be put, which is most of them (ADR-0044, ADR-0187).

set -euo pipefail

# Prints this script's header comment, whatever its line count.
usage() {
  sed -n '2,/^$/{/^$/d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"
}

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

# ---- the three ways this script says no ------------------------------------------------------------
#
# 1 is the machine or the tree, 2 is this invocation, and 4 — the one code a child answers — is forwarded where it is
# answered rather than invented here. The prefix is bare, as `build.sh`'s is: a refusal is not one of the phases.
#
# Every refusal and every failed phase after a **successful drain** carries one clause more (`draining_clause`): the
# machine keeps refusing new work until it is restarted, and a refusal that left that unsaid would read as "nothing
# happened" on a machine where the turns have already been stopped. It is appended by the two helpers rather than
# written at thirty call sites, so a phase added later cannot forget it.
#
# The same two helpers give back the **config file** a run that ends without the candidate live has replaced
# (`restore_config`, ADR-0184), and say so with `config_clause`: a run that stops after the tree phase and before the
# switch leaves a machine whose live release is handed a file this binary rendered, and that release may not know the
# key table this one writes.
refuse() {
  local said
  restore_config
  said="$1$(draining_clause)$(config_clause)"
  printf 'deploy.sh: %s\n' "$said" >&2
  # A refusal is an ending like any other: the report a caller polls says `refused` and carries this sentence, because a
  # file still reading `running` is the one lie this report can hold (a killed run is the other, and it has no better
  # answer).
  report_end refused "$said"
  exit 1
}

# The clause a refusal owes when the machine is draining: the two facts an operator needs, and no urgency that would
# suggest a second guess. Empty when nothing drained, which is every install, every repair and every `--no-drain`.
draining_clause() {
  if [ "${drained:-0}" = 1 ]; then
    printf ' — this machine is draining until it is restarted (`systemctl --user restart holosmith.service`)'
  fi
}

# **The config file the switch back is handed** (ADR-0184). The tree phase writes this binary's whole key table over
# the machine's file — that is what `config show` is — and a release that has added or removed a key refuses the other
# release's spelling of it, so the release a switch back restarts could be handed a file it cannot load. The bytes the
# run found are kept before that write and put back here.
#
# It runs wherever the run ends with `current` still naming the release it found: the switch back, and a refusal after
# the tree phase and before the switch. A path where `current` has already moved to the candidate keeps the file this
# run wrote, because the file and the release it is named for move together — putting the old bytes back under a live
# candidate would be a machine whose next restart refuses its own config.
restore_config() {
  local detail
  config_restore=""
  [ "$config_before" = saved ] || return 0
  current_is_previous || return 0
  if install -m 0644 -- "$staging/config.toml.before" "$config" 2>"$staging/restore.err"; then
    config_restore=restored
  else
    detail="$(first_line "$(cat -- "$staging/restore.err" 2>/dev/null)")"
    config_restore="failed: ${detail:-install answered non-zero}"
  fi
}

# Whether `current` still names the release this run found: `previous_link` is read before any phase can move it, and a
# tree whose link an operator wrote by hand is put back byte for byte, so the comparison is the link's own text. A machine
# with no `current` has no release to be handed the file, so there is nothing to put back — an install writes the file
# the release it installs will run on, and no earlier release is waiting for it.
current_is_previous() {
  [ -n "$previous_link" ] || return 1
  [ "$(readlink -- "$root/current" 2>/dev/null || true)" = "$previous_link" ]
}

# `restore_config`'s own words for a sentence, in the shape `draining_clause` has: appended by `refuse`, `failed` and the
# switch back rather than written at four call sites. Empty is the ordinary run, which replaced nothing.
config_clause() {
  case "$config_restore" in
    restored) printf ' — %s was put back to the bytes this run found, so the release `current` names is handed the file it was serving' "$config" ;;
    failed:*) printf ' — %s could not be put back (%s), so the release `current` names is handed a file this run wrote' "$config" "${config_restore#failed: }" ;;
    *) printf '' ;;
  esac
}

misuse() {
  printf 'deploy.sh: %s\n' "$1" >&2
  printf 'usage: scripts/deploy.sh [--root DIR] [--config PATH] [--binary PATH] [--no-build]\n' >&2
  printf '                         [--role auto|server|hub|both] [--rollback [--to TAG]]\n' >&2
  printf '                         [--wait DURATION] [--no-drain]\n' >&2
  printf '                         [--dry-run] [--verbose] [--quiet] [--ssh USER@HOST]\n' >&2
  # A misuse after the seed — a phase that finds the invocation it was given cannot run here — is an ending too. The
  # ones an operator makes before there is a run (an unknown flag) write nothing, because no seed exists yet.
  report_end refused "$1"
  exit 2
}

# ---- the account this run is about ----------------------------------------------------------------
#
# The home every default path derives from is the **password entry's**, never `$HOME` (`identity::home`): a shell may
# export anything, and the binary resolves `~` from `/etc/passwd` for the uid it runs as. The one place the script has
# to agree with it is the unit — `systemctl --user` resolves the *name* `holosmith.service` in that account's manager's
# search path, which is this home's `.config/systemd/user` and nothing a flag can move (ADR-0091 D4).
account_home() {
  local home=""
  if command -v getent >/dev/null 2>&1; then
    home="$(getent passwd "$(id -u)" 2>/dev/null | cut -d: -f6 || true)"
  fi
  printf '%s\n' "${home:-/}"
}

# ---- the run's own state --------------------------------------------------------------------------

argv=("$@")
root=""
config=""
bin=""
log=""
log_open=0
staging=""
quiet=0
verbose=0
dry_run=0
# Whether `--check` was given: the one flag that is a question rather than a run, answered before a root, a config or a
# log exists.
check=0
build=1
role=auto
wait=10m
# Whether `--wait` was typed. Its default is not a decision, and a `--ssh` run refuses a decision it cannot carry.
wait_given=0
rollback=0
to_tag=""
binary_flag=""
half=""
machine_role=""
startable=0
unit_changed=0
since=0
no_drain=0
# Whether a **successful** drain has left this machine refusing new work: set by the drain phase, cleared by the
# restart that ends it, and read by `draining_clause` on every refusal in between.
drained=0
# The window a **restarted** release has to answer in: `promote::WINDOW`'s twenty seconds, which `holosmith upgrade`
# gives a release it has just restarted and which no flag moves. `--wait` is a drain's and a boot's, never this one.
restart_window=20s
back_tag=""
release_tag=""
previous_link=""
previous_tag=""
live_ok=0
# The config file this run found, kept before the tree phase writes over it: `saved` when the bytes are in the staging
# directory, empty when this run has replaced nothing (no file, or a rendering the file already held). Read by
# `restore_config`, which is the switch back's own half of the same guarantee (ADR-0184).
config_before=""
# What `restore_config` came to — empty when there was nothing to put back, `restored`, or `failed: <sentence>` — which
# `config_clause` is the sentence's words for.
config_restore=""
output=""
value=""

cleanup() {
  if [ -n "$staging" ] && [ -d "$staging" ]; then
    rm -rf -- "$staging"
  fi
  # A run killed between its report's write and its rename leaves the temporary behind; the next run's write makes its
  # own, and a file nothing will ever rename is litter beside the one file a caller polls.
  if [ -n "${report:-}" ]; then
    rm -f -- "${report}.tmp"
  fi
}
trap cleanup EXIT

# ---- the two streams ------------------------------------------------------------------------------
#
# stdout is the answer and stderr is progress (ADR-0092): the phase lines are the answer, a child's own output and a
# plan's detail are progress. The log gets both, because a run nobody watched has to leave one file to read.
log_line() {
  if [ "$log_open" = 1 ]; then
    printf '%s\n' "$1" >>"$log"
  fi
}

# say <phase> <word> [sentence]: the one phase line, in the log always and on stdout unless `--quiet` asked for a
# failure-only run — and a failure is always printed. It is also the report's `steps` entry for that phase: the step's
# name and its ending are the line's two words, so the array is the run read back rather than a second account of it.
say() {
  local phase="$1" word="$2" sentence="${3-}" line
  line="deploy: $phase: $word"
  if [ -n "$sentence" ]; then
    line="$line ($sentence)"
  fi
  report_steps+=("$phase"$'\t'"$word")
  log_line "$line"
  if [ "$quiet" = 1 ] && [ "$word" != failed ]; then
    return 0
  fi
  printf '%s\n' "$line"
}

# note <line>: a run-level line that is not a phase — the mode, and the verdict at the end.
note() {
  log_line "$1"
  if [ "$quiet" = 1 ]; then
    return 0
  fi
  printf '%s\n' "$1"
}

# detail <sentence>: a plan's line, which only `--verbose` prints — what a phase would write, or what it read.
detail() {
  log_line "  = $1"
  if [ "$verbose" = 1 ]; then
    printf '  = %s\n' "$1" >&2
  fi
}

# failed <phase> <sentence>: the phase's last word, and the run's end.
failed() {
  local said
  restore_config
  said="$2$(draining_clause)$(config_clause)"
  say "$1" failed "$said"
  report_end failed "$said"
  exit 1
}

# run <argv...>: one child. Its argv and its output go to the log, its output to stderr under `--verbose`, and the
# combined output is left in `output` for the caller — one place, so no phase can read a child differently from
# another. Answers the child's status.
run() {
  local status=0 line
  log_line "  + $*"
  output="$("$@" 2>&1)" || status=$?
  if [ -n "$output" ]; then
    while IFS= read -r line; do
      log_line "  | $line"
    done <<<"$output"
    if [ "$verbose" = 1 ]; then
      printf '%s\n' "$output" >&2
    fi
  fi
  return "$status"
}

# holosmith <argv...>: the artifact this run installs, with this run's config.
#
# **The config is passed only when the file is there.** A path named explicitly must exist — `Config::load` refuses a
# missing one, which is the same rule this script applies to `--config` — while a machine with no config file yet has
# the defaults, which are exactly what the tree phase is about to write. So the phases before the tree phase read the
# machine's own answers, and every phase after it reads the file this run installed.
holosmith() {
  local status=0
  if [ -f "$config" ]; then
    run "$bin" "$@" --config "$config" || status=$?
  else
    run "$bin" "$@" || status=$?
  fi
  return "$status"
}

# The first non-empty line of a child's answer, which is the sentence a refusal carries.
first_line() {
  printf '%s\n' "$1" | awk 'NF { print; exit }'
}

# The first `fail:` line of a `doctor` report, which is the sentence the finding carries — and the first line when the
# output is not a report at all (a config file with a problem in it, a program that would not run).
first_fail() {
  local found
  found="$(printf '%s\n' "$1" | sed -n 's/^[a-z-]*: fail: //p' | head -1)"
  if [ -n "$found" ]; then
    printf '%s\n' "$found"
  else
    first_line "$1"
  fi
}

# The last non-empty line of a child's answer: a drain prints its progress and then its verdict, and the verdict is the
# sentence a refusal has to carry.
last_line() {
  printf '%s\n' "$1" | awk 'NF { line = $0 } END { print line }'
}

# One line of a child's output as a report field carries it: the blanks off both ends. `scripts/verify.sh`'s `fail`
# indents its detail five columns under the `FAIL ` line, and a field that is one sentence cannot start at column six.
trimmed() {
  printf '%s' "$1" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//'
}

# The sentence a `holosmith <verb>` child printed. The verbs **narrate before they answer** — `image build` prints
# `holosmith: image build: building holosmith-proxy:<version>` and then, if the build failed, the sentence — so the
# first line is the narration. The sentence is the last line the child prefixed with its own name; a child that prefixed
# none (a refusal from something that is not this binary) falls back to its last line, which is where a `sh` error lands.
said() {
  local found
  found="$(printf '%s\n' "$output" | sed -n "s/^holosmith: $1: //p" | tail -1)"
  if [ -n "$found" ]; then
    printf '%s\n' "$found"
  else
    last_line "$output"
  fi
}

# ---- the report ------------------------------------------------------------------------------------
#
# `--report PATH`: this run's own record, in `crate::pass::Report`'s shape field for field, because `GET /api/update`
# relays this file to the app and `web/src/service.ts` parses it. A second shape would be a second spelling of one run:
#
#   {"state":…,"since":…,"candidate":{…}|null,"gate":{…}|null,"artifact":{…}|null,
#    "steps":[{"step":…,"ending":…}],"detail":…|null}
#
# **Two writes**: `running` before the run asks anything of the machine, and the ending it came to — whenever it comes,
# refusal and failure included. Both go through `<path>.tmp` and a rename, which is `pass::Report::write`'s shape: the
# caller this file exists for **polls** it, and a write in place leaves a window in which it reads half an object. A run
# that cannot write it is a failed one, because the file is the whole of what `--report` was asked for.
#
# **Hand-written JSON, and that is the one thing it may be.** Every string in it is a sentence this script composed or a
# path this run read, and `json_string` is what keeps a checkout whose name holds a quote from making the file
# unparseable. **Two fields are a child's own lines**: `gate.failure` is the gate's red line — the failing assertion
# with the detail under it, or a test's first panic — because that line is the fact a refusal's reader would otherwise
# open a log of fourteen thousand lines to find (ADR-0166), and `gate.skipped`'s entries are the gate's `SKIP ` lines,
# verbatim and in its order, because a count says only how many (ADR-0178). Every one of those lines is flattened by
# `json_string` so it carries no newline, and those two fields are the whole of what this file quotes from the gate —
# `candidate`'s commit and tag are `git`'s answers and were always quoted, but they are `git`'s about this tree and not a
# run's output; `detail` is still this script's own sentence and never a tail.
#
# **The refusal's repair is an object beside it** (ADR-0175): `gate.repair` is
# `{"class":…,"case":…|null,"replay":…|null,"verb":…|null}`, or `null` for a verified gate and for a report whose
# gate never ran. `class` is one of four words and says who can repair the refusal: `tree fact` (the gate failed the tree
# and named a case or a phase, so a session can — `case` is that name and `replay` the command that re-runs it),
# `host fact` (a build in the gate could not fetch a source it pins, so a re-run when that host answers is the whole of
# it), `machine state` (this machine could not run the gate — a stale project image, a wrapper that would not start,
# `docker run`'s own codes — with `verb` set for the one repair that is a single command), and `unattributed` (the gate
# failed, or answered something this run cannot read, and named nothing a reader can act on). `replay` is
# `gate_replay`'s command and `verb` is `machine_state_verb`'s — one spelling each, shared with the sentence `detail`
# carries — and the class comes from the ending, the exit code and `gate.failure`, never from a second read of the log.
#
# The shape's fields, one variable each (`pass::Report` is the type; these are its field names, so a reader can diff the
# two). One field cannot be what the type had: `gate.exit_code` is always a number here and not `null`, because a shell
# reads a signalled child as `128 + N` and has nothing left to tell that apart from a child that exited with it — 137 is
# `docker run`'s own code for a container the kernel killed, so the number is the honest answer either way. `report_since` empty is "no seed was written yet", which is what keeps a refusal during argument parsing — before
# there is a run — from writing a file dated zero.
report_state=running
report_since=""
report_detail=""
report_steps=()
report_candidate=0
report_source=""
report_commit=""
report_tag=""
report_gate=0
report_gate_command=""
# What chose the image. `pass::GateReport::image` named the one a caller handed the wrapper; this run hands
# none, because the wrapper composes the tag from the tree it is in (ADR-0109, ADR-0126) — so the field says what chose
# it rather than leaving a caller to read an empty string as a machine's answer.
report_gate_image="the candidate tree's own, composed by scripts/verify-in-container.sh"
report_gate_exit=""
report_gate_ending=""
report_gate_skips=0
# The lines that count was made of, verbatim and in the order the gate printed them: a count says a case measured
# nothing and this says which case and why, without a reader opening the log (ADR-0178). Empty is the file's `[]`, which
# is what a verified gate with no `SKIP ` line writes; the count and the sentence's clause stay, because a phone reading
# `detail` reads the number there and this array is what a screen draws beside it.
report_gate_skipped=()
# The gate's own red line — `FAIL <case>/<assertion>` and the detail under it, or the first `panicked at` of the last
# test block — and a string in this report that came out of the gate. It is `null` in the file when the gate printed
# none, which is every verified gate; a refused one quotes it, so a phone reading `detail` names the case (ADR-0166).
report_gate_failure=""
# The refusal's repair (ADR-0175): empty `report_repair_class` is the file's `repair: null`, which is every verified gate
# and every report whose gate never ran. The other five are the class's nullable half and are `null` when the class named
# no such thing — a `tree fact`'s case, its tier and its two commands, a `machine state`'s one verb. **The two commands
# are the two tiers' spellings of one re-run** (ADR-0177): `replay` is the wrapper's, which is what the promotion ran and
# what a host runs, and `tree_replay` is the gate's own, which is what a session — no Docker daemon in its container —
# can run. `tier` says which of the two belongs to the case, and it is the gate's answer, read from the candidate tree's
# `--list`: `session`, `host`, or `null` when the candidate's gate is too old to answer (two columns) or the name is a
# phase its list does not carry. `null` is therefore not a third tier but the absence of an answer, which is why the app
# draws the tree's command for it — that command is the one a session can run whatever the case's tier is.
report_repair_class=""
report_repair_case=""
report_repair_tier=""
report_repair_replay=""
report_repair_tree_replay=""
report_repair_verb=""
report_artifact=0
report_artifact_path=""
report_artifact_digest=""

# One JSON string: quoted, one line, with a backslash and a quote escaped. **Every control character is flattened to a
# space**, which is what keeps a checkout whose name holds a quote from making the file unparseable — and it is not
# tidiness: every other value here is a path or a sentence this script composed, and `gate.failure` and `gate.skipped`
# are the lines in this file that came out of the gate. A carriage return or a colour escape in one would make the
# report invalid JSON, and `GET /api/update` answers `500` for a file it cannot parse — the failure path losing the very
# sentence it exists for. `[:cntrl:]` covers the newline too, so each stays the one line the report promises (ADR-0166,
# ADR-0178).
json_string() {
  printf '"%s"' "$(printf '%s' "$1" | tr '[:cntrl:]' ' ' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g')"
}

# The same, or `null`: the shape every optional field of the repair object has. A key that is absent and one that is
# `null` are the same fact in JSON, so the report writes the key every time and a client parses one shape.
json_string_or_null() {
  if [ -n "$1" ]; then
    json_string "$1"
  else
    printf 'null'
  fi
}

# The object, written atomically. Nothing to do when no report was asked for, and nothing to do before the seed — see
# `report_since` above.
report_write() {
  [ -n "$report" ] || return 0
  [ -n "$report_since" ] || return 0
  local candidate=null gate=null artifact=null detail=null steps="" entry text gate_failure=null repair=null skipped=""
  if [ "$report_candidate" = 1 ]; then
    candidate="{\"source\":$(json_string "$report_source"),\"commit\":$(json_string "$report_commit"),\"tag\":$(json_string "$report_tag")}"
  fi
  if [ -n "$report_gate_failure" ]; then
    gate_failure="$(json_string "$report_gate_failure")"
  fi
  if [ -n "$report_repair_class" ]; then
    repair="{\"class\":$(json_string "$report_repair_class"),\"case\":$(json_string_or_null "$report_repair_case"),\"tier\":$(json_string_or_null "$report_repair_tier"),\"replay\":$(json_string_or_null "$report_repair_replay"),\"tree_replay\":$(json_string_or_null "$report_repair_tree_replay"),\"verb\":$(json_string_or_null "$report_repair_verb")}"
  fi
  if [ "${#report_gate_skipped[@]}" -gt 0 ]; then
    for entry in "${report_gate_skipped[@]}"; do
      skipped="${skipped:+$skipped,}$(json_string "$entry")"
    done
  fi
  if [ "$report_gate" = 1 ]; then
    gate="{\"command\":$(json_string "$report_gate_command"),\"image\":$(json_string "$report_gate_image"),\"exit_code\":$report_gate_exit,\"ending\":$(json_string "$report_gate_ending"),\"skips\":$report_gate_skips,\"skipped\":[$skipped],\"failure\":$gate_failure,\"repair\":$repair}"
  fi
  if [ "$report_artifact" = 1 ]; then
    artifact="{\"path\":$(json_string "$report_artifact_path"),\"digest\":$(json_string "$report_artifact_digest")}"
  fi
  if [ -n "$report_detail" ]; then
    detail="$(json_string "$report_detail")"
  fi
  if [ "${#report_steps[@]}" -gt 0 ]; then
    for entry in "${report_steps[@]}"; do
      steps="${steps:+$steps,}{\"step\":$(json_string "${entry%%$'\t'*}"),\"ending\":$(json_string "${entry#*$'\t'}")}"
    done
  fi
  text="$(printf '{"state":%s,"since":%s,"candidate":%s,"gate":%s,"artifact":%s,"steps":[%s],"detail":%s}' \
    "$(json_string "$report_state")" "$report_since" "$candidate" "$gate" "$artifact" "$steps" "$detail")"
  if ! printf '%s\n' "$text" >"$report.tmp"; then
    printf 'deploy.sh: %s\n' "the run ended $report_state and its report could not be written to $report.tmp: --report is the whole of what a caller reads a run out of, so a run that cannot write it is a failed one" >&2
    exit 1
  fi
  if ! mv -f -- "$report.tmp" "$report"; then
    printf 'deploy.sh: %s\n' "the run ended $report_state and $report.tmp could not be renamed onto $report, so the file a caller polls is still the previous write: --report is the whole of what a caller reads a run out of" >&2
    exit 1
  fi
}

# The seed: written before the run asks anything of the machine, so a caller that polls the file reads a run from the
# moment one exists — and `running` is the word that says the run has not ended.
report_seed() {
  [ -n "$report" ] || return 0
  report_since="$(date +%s)"
  report_state=running
  report_write
}

# The ending: the state's word and the sentence it carries, written wherever the run ends — a refusal before a phase, a
# phase that failed, a gate that did not verify, and the machine live at the end.
report_end() {
  report_state="$1"
  report_detail="${2-}"
  report_write
}

# ---- another machine: `--ssh` ---------------------------------------------------------------------
#
# `crate::remote`'s rules, in this script's hands (ADR-0078): **this script, its two templates, the smoke script and the
# artifact it would install** are copied to the target, every copy's digest is read back **there** and compared with the
# bytes that left, and the same script runs on the target as the **ssh login's own account** — no `sudo`, no second
# account, nothing to become (ADR-0088). A machine with an installed release and no checkout upgrades by carrying them, which is why the
# thing sent is the script rather than a verb compiled into the binary: a fix to this file reaches a machine whose
# binary predates it.
#
# Eight children, and each one is a question whose answer decides whether the next runs:
#
#   1. `ssh … uname -m`            the target's architecture, asked **before** a byte is copied, so a build for another
#                                  machine costs nothing but one round trip
#   2. `ssh … 'mkdir -p … && cat > … && chmod 0755 …'`   one per file — the script, the config template, the unit
#                                  template, the smoke script and the artifact — because a child carries one file on its
#                                  stdin. One round trip each is the price of that, and there is no `scp`, which is a
#                                  second program to require of the target and cannot carry the mode
#   3. `ssh … 'sha256sum <script> <config.in> <unit.in> <smoke.sh> <artifact>'`   the five digests of what arrived,
#                                  compared with the five computed here from the bytes that left: the only measurement
#                                  that tells a truncated pipe from a good copy
#   4. `ssh [-t] … <dir>/scripts/deploy.sh --role …`   the target's own run of this script, with its stdio
#                                  **inherited** so its lines arrive as they are written, un-parsed and not reprinted
#
# **The copy is a tree, in the shape this script already reads**, which is what makes the target a checkout-shaped tree
# without a clone: `<dir>/scripts/deploy.sh`, `<dir>/scripts/deploy/{config.toml.in,holosmith.service.in}`,
# `<dir>/scripts/smoke.sh` and `<dir>/dist/<triple>/holosmith`. `repo_root` is the script's own parent and is derived
# from `BASH_SOURCE`, so every `$repo_root/…` this file reads — the two templates and the smoke script today, a `dist/`
# lookup or a `scripts/` read tomorrow — resolves on the target by the same rule as on a checkout. The templates travel because the tree phase
# renders the config and the unit **from them**, and the smoke script travels because the smoke phase **runs** it: a
# copy of the script alone would install a machine whose unit nothing could write and whose candidate nothing could
# prove.
#
# The copies land under `"$HOME"/.cache/holosmith/deploy-<12 hex of the artifact's digest>`, named by the artifact's
# digest so a re-run overwrites the same tree rather than leaving a second one behind. **Not `/tmp`**: a temporary
# directory is commonly mounted `noexec` on exactly the machines a deploy is aimed at, and a copy that cannot be
# executed fails one step later with a sentence about the wrong thing. The `$HOME` is written quoted, because ssh hands
# the target one string and the expansion is the target's to do.
#
# The artifact is named on the target's command line (`--binary`) as well, even though the copied tree's shape would let
# the script find it: an explicit path makes the copy's layout a contract the target's command line states rather than
# an inference two defaulting rules happen to agree on. `--binary` and `--no-build` both say it: nothing on the target
# builds anything.
#
# `-t` is asked for exactly when both of this run's ends are terminals: a deploy whose output is piped keeps its lines
# LF-terminated and greppable, and keeps the target's stderr on stderr, which a pty would fold into stdout.
#
# Every line this side prints about the transport carries `deploy: ssh: `, so the target's own `deploy: mode: …` and
# `deploy: <phase>: …` lines can never be read as this machine's.
ssh_connect_timeout=20
# The remote directory as the **target's shell** receives it: a literal `"$HOME"`, quoted so a home directory with a
# space in it arrives as one word. Single-quoted here so this shell does not expand it.
ssh_copy_dir='"$HOME"/.cache/holosmith'

# The captured children's flags: `BatchMode=yes` turns "an impossible prompt" into a clean refusal — these three have no
# terminal to ask on, and one of them has a file itself on stdin. The run child is deliberately not batched: it
# keeps the operator's stdin, so ssh may ask whatever it needs to there.
ssh_batch=(-o BatchMode=yes -o "ConnectTimeout=$ssh_connect_timeout")

remote_line() {
  printf 'deploy: ssh: %s\n' "$1"
}

# One word for the target's shell: ssh hands the login shell one string, so `/srv/a b` would arrive as two arguments, a
# glob as whatever it matched, and a `;` as a second command. A word made only of characters no shell acts on is
# returned unchanged — a plain path reads like a plain path — and anything else is single-quoted with every `'` written
# as `'\''`, which is the one form POSIX `sh` reads back byte for byte. `~` is deliberately not in the safe set:
# unquoted, the target's shell would expand it, and the promise here is the word the operator wrote.
ssh_quote() {
  case "$1" in
    '') printf "''" ;;
    *[!A-Za-z0-9._/+\:@%=,-]*)
      printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
      ;;
    *) printf '%s' "$1" ;;
  esac
}

# One captured `ssh` child: its answer in `output`, or the refusal that child's failure earns. `why` completes the
# sentence, because three questions are asked through here and one wording for all three would be about none of them.
ssh_ask() {
  local why="$1" status=0 rendered
  shift
  rendered="ssh $(printf '%s ' "$@")"
  output="$(ssh "$@" 2>&1)" || status=$?
  if [ "$status" -ne 0 ]; then
    refuse "\`$rendered\` answered $status ($(first_line "$output")): $why"
  fi
}

# One file onto the target, and the answer to "did it arrive": the file is the child's stdin, so a truncated pipe is a
# short file and not a sentence about a protocol. The directory is made by the same child — one round trip per file is
# the price of the file being stdin — and `what` is the word this side's refusal calls it.
ssh_copy() {
  local source="$1" dir="$2" name="$3" what="$4" status=0
  output="$(ssh "${ssh_batch[@]}" "$ssh_target" \
    "mkdir -p $dir && cat > $dir/$name && chmod 0755 $dir/$name" <"$source" 2>&1)" || status=$?
  if [ "$status" -ne 0 ]; then
    refuse "the $what copy to $ssh_target did not arrive (\`ssh\` answered $status: $(first_line "$output")): nothing there has run"
  fi
}

# One copied file's digest, compared with the one computed here: `arrived` is what the target's `sha256sum` answered,
# `place` is the target's path as this side prints it, `source` is the file that was sent, and `what` completes the two
# sentences a mismatch earns. One function so no copy is verified by a second spelling of the comparison.
verified_copy() {
  local arrived="$1" wanted="$2" place="$3" source="$4" what="$5"
  is_sha256 "$arrived" ||
    refuse "\`sha256sum\` on $ssh_target answered something that is not a SHA-256 for $place ($(first_line "$output")): $what copy cannot be verified, so nothing on the target has run"
  if [ "$arrived" != "$wanted" ]; then
    refuse "$ssh_target answered $arrived for $place, and this side computed $wanted for $source: $what copy is not the bytes that were sent, so nothing on the target has run (a re-run overwrites the tree)"
  fi
}

# The ELF header's `e_machine`, in `elf_word`, which is what a file **is** rather than what its name says: little-endian
# two bytes at offset 18, 62 for x86_64 and 183 for aarch64. Read from the bytes rather than by spawning `readelf`,
# because the deploy may run on a machine where the only program it can execute is the file it is sending.
elf_machine() {
  local path="$1" numbers
  numbers="$(head -c 20 -- "$path" 2>/dev/null | od -An -v -tu1 2>/dev/null)"
  set -- $numbers
  if [ "$#" -ne 20 ] || [ "$1 $2 $3 $4" != "127 69 76 70" ]; then
    refuse "$path is not an ELF binary, so this deploy cannot tell which machine it was built for: --ssh sends a static Linux build of holosmith (or the file --binary names)"
  fi
  # `e_ident[EI_DATA]`: 1 is little-endian, which is what both architectures this build targets use.
  if [ "$6" != 1 ]; then
    refuse "$path is an ELF binary with byte order $6, which this deploy cannot read: it is built for little-endian x86_64 and aarch64 only"
  fi
  elf_raw=$(( ${19} + 256 * ${20} ))
  case "$elf_raw" in
    62) elf_word=x86_64 ;;
    183) elf_word=aarch64 ;;
    *)
      refuse "$path is built for ELF machine $elf_raw, which this build cannot name: it copies x86_64 and aarch64 builds only, and a build for another architecture cannot run on the target"
      ;;
  esac
}

# Whether a `sha256sum` line's first field is a SHA-256: sixty-four hex digits and nothing else. A busybox or a wrapper
# that adds a prefix prints something else, and that is a sentence rather than a match.
is_sha256() {
  case "$1" in
    '' | *[!0-9a-f]*) return 1 ;;
  esac
  [ "${#1}" -eq 64 ]
}

# `--ssh`, end to end. Called once, before any local path is resolved, and it never returns: it refuses with one
# sentence (exit 1), or exits with the status of the run the target's own copy of this script made.
remote_deploy() {
  local bin_path dir shown short size digest self_path word status=0 run_flags=() remote_argv
  local script_digest config_digest unit_digest smoke_digest config_template unit_template template
  local smoke_script
  local script_path template_dir smoke_path dist_dir artifact_path
  local arrived_script arrived_config arrived_unit arrived_smoke arrived_artifact
  # 1. the target, as one rule: emptiness, a leading `-` (ssh would read it as its own option) and any whitespace (the
  # host is joined into the remote command line) are the three shapes that are not a machine name.
  case "$ssh_target" in
    '')
      refuse '`--ssh` needs a target (`user@host`): this deploy copies itself and the artifact over ssh and runs the script there'
      ;;
    -*)
      refuse "\`--ssh $ssh_target\` starts with \`-\`, which ssh would read as an option of its own: this deploy passes the target as an argument, so it must be a machine name (user@host)"
      ;;
    *[[:space:]]*)
      refuse "\`--ssh $ssh_target\` contains whitespace, and the target is one argument: ssh joins everything after it into the command to run there, so a target with a space in it is not one this command can name"
      ;;
  esac
  # 2. the artifact the target's copy of this script will install: `--binary`, else the one a build leaves. It has to be
  # here already — a remote run builds nothing, and `--no-build` is implied rather than required.
  bin_path="$(readlink -m -- "${binary_flag:-$repo_root/dist/$(uname -m)-unknown-linux-musl/holosmith}")"
  if [ ! -f "$bin_path" ]; then
    refuse "a remote deploy copies an artifact this machine already has, and $bin_path is not there: build it with scripts/build.sh, or name one with --binary"
  fi
  size="$(stat -c '%s' -- "$bin_path" 2>/dev/null || true)"
  case "$size" in
    '' | *[!0-9]*)
      refuse "the binary to send ($bin_path) could not be measured, so this side cannot say what a copy of it should weigh"
      ;;
  esac
  digest="$(sha256sum -- "$bin_path" 2>/dev/null | cut -d' ' -f1)"
  is_sha256 "$digest" ||
    refuse "the binary to send ($bin_path) could not be read, so there is no digest to compare a copy with: --ssh sends a file this machine already has, which is --binary PATH or the one a build leaves under dist/"
  elf_machine "$bin_path"
  # This script is the second file, read from the path it was invoked at: a run through a symlink sends the bytes that
  # ran, not the link's target's.
  self_path="$(readlink -m -- "${BASH_SOURCE[0]}")"
  script_digest="$(sha256sum -- "$self_path" 2>/dev/null | cut -d' ' -f1)"
  is_sha256 "$script_digest" ||
    refuse "this script ($self_path) could not be read, so there is no digest to compare its copy with: --ssh sends this script and the artifact, and a copy nobody measured is a file the target would run unverified"
  # The two templates the tree phase renders from. They are read here rather than discovered by the copy, so a tree
  # that has lost one refuses before anything is sent rather than on the target mid-phase.
  config_template="$repo_root/scripts/deploy/config.toml.in"
  unit_template="$repo_root/scripts/deploy/holosmith.service.in"
  for template in "$config_template" "$unit_template"; do
    [ -f "$template" ] ||
      refuse "$template is not there, so the unit and the config the target's tree phase renders could not be written there: --ssh sends this script with both templates under scripts/deploy/, and a copy without them installs nothing. Nothing has run"
  done
  config_digest="$(sha256sum -- "$config_template" 2>/dev/null | cut -d' ' -f1)"
  unit_digest="$(sha256sum -- "$unit_template" 2>/dev/null | cut -d' ' -f1)"
  is_sha256 "$config_digest" ||
    refuse "$config_template could not be read, so there is no digest to compare its copy with: --ssh sends this script with both templates, and the target renders its config from them"
  is_sha256 "$unit_digest" ||
    refuse "$unit_template could not be read, so there is no digest to compare its copy with: --ssh sends this script with both templates, and the target renders its unit from them"
  # The candidate check the target's smoke phase runs, and the fifth file. Read here for the templates' reason: a tree
  # that has lost it refuses before anything is sent rather than on the target.
  smoke_script="$repo_root/scripts/smoke.sh"
  [ -f "$smoke_script" ] ||
    refuse "$smoke_script is not there, so the target's smoke phase would have nothing to run: --ssh sends this script with the smoke script beside it, and a copy without it could not prove a candidate. Nothing has run"
  smoke_digest="$(sha256sum -- "$smoke_script" 2>/dev/null | cut -d' ' -f1)"
  is_sha256 "$smoke_digest" ||
    refuse "$smoke_script could not be read, so there is no digest to compare its copy with: --ssh sends this script with the smoke script, and the target proves its candidate with it"
  # 3. the target's architecture, before a byte is copied.
  ssh_ask "the target's architecture is the first thing this deploy asks, because a build for another one cannot run there" \
    "${ssh_batch[@]}" "$ssh_target" 'uname -m'
  word="$(first_line "$output" | tr -d '[:space:]' | tr '[:upper:]' '[:lower:]')"
  case "$word" in
    x86_64 | amd64) word=x86_64 ;;
    aarch64 | arm64) word=aarch64 ;;
    *)
      refuse "$ssh_target answered \`$(first_line "$output")\` to \`uname -m\`, which this build cannot name: it is built for x86_64 and aarch64 only, so there is no way to say whether the binary being sent would run there"
      ;;
  esac
  if [ "$word" != "$elf_word" ]; then
    refuse "$ssh_target is $word, and the binary to send ($bin_path) is $elf_word: this deploy refuses before copying anything, because a $elf_word build cannot run there — build holosmith for $word and run this command again, or pass --binary with a build for it"
  fi
  # 4. the five copies, and then the digests of what arrived. The tree the target reads is the shape a checkout has, so
  # every path here is one `repo_root` derives: the script at `<dir>/scripts/deploy.sh`, its two templates beside it in
  # `<dir>/scripts/deploy/`, the smoke script at `<dir>/scripts/smoke.sh`, and the artifact where a build leaves one.
  short="${digest:0:12}"
  dir="$ssh_copy_dir/deploy-$short"
  shown="~/.cache/holosmith/deploy-$short"
  script_path="$dir/scripts/deploy.sh"
  template_dir="$dir/scripts/deploy"
  smoke_path="$dir/scripts/smoke.sh"
  dist_dir="$dir/dist/$word-unknown-linux-musl"
  artifact_path="$dist_dir/holosmith"
  ssh_copy "$self_path" "$dir/scripts" deploy.sh script
  ssh_copy "$repo_root/scripts/deploy/config.toml.in" "$template_dir" config.toml.in "config template"
  ssh_copy "$repo_root/scripts/deploy/holosmith.service.in" "$template_dir" holosmith.service.in "unit template"
  ssh_copy "$smoke_script" "$dir/scripts" smoke.sh "smoke script"
  ssh_copy "$bin_path" "$dist_dir" holosmith artifact
  ssh_ask "the copies on $ssh_target could not be measured, so nothing there has run" \
    "${ssh_batch[@]}" "$ssh_target" \
    "sha256sum $script_path $template_dir/config.toml.in $template_dir/holosmith.service.in $smoke_path $artifact_path"
  # One line per file, in the order this side named them, so a mismatch names the file it is about.
  arrived_script="$(printf '%s\n' "$output" | sed -n '1s/ .*//p' | tr '[:upper:]' '[:lower:]')"
  arrived_config="$(printf '%s\n' "$output" | sed -n '2s/ .*//p' | tr '[:upper:]' '[:lower:]')"
  arrived_unit="$(printf '%s\n' "$output" | sed -n '3s/ .*//p' | tr '[:upper:]' '[:lower:]')"
  arrived_smoke="$(printf '%s\n' "$output" | sed -n '4s/ .*//p' | tr '[:upper:]' '[:lower:]')"
  arrived_artifact="$(printf '%s\n' "$output" | sed -n '5s/ .*//p' | tr '[:upper:]' '[:lower:]')"
  verified_copy "$arrived_script" "$script_digest" "$shown/scripts/deploy.sh" "$self_path" "the script's"
  verified_copy "$arrived_config" "$config_digest" "$shown/scripts/deploy/config.toml.in" "$config_template" \
    "the config template's"
  verified_copy "$arrived_unit" "$unit_digest" "$shown/scripts/deploy/holosmith.service.in" "$unit_template" \
    "the unit template's"
  verified_copy "$arrived_smoke" "$smoke_digest" "$shown/scripts/smoke.sh" "$smoke_script" "the smoke script's"
  verified_copy "$arrived_artifact" "$digest" "$shown/dist/$word-unknown-linux-musl/holosmith" "$bin_path" \
    "the artifact's"
  remote_line "$ssh_target is $elf_word; copied the script, its two templates and the smoke script ($script_digest) with $size bytes ($digest) to $shown"
  remote_line "the target's \`sha256sum\` answered all five digests, so $shown holds the bytes that were sent, each mode 0755"
  # 5. the command the target runs: **this script**, the half `--role` names, the artifact where a build leaves one, and
  # the two flags that name **its** paths, verbatim and shell-quoted. `--binary` and `--no-build` say what the copied
  # tree cannot: nothing here builds anything, and the artifact is the one this run verified.
  remote_argv=("$dir/scripts/deploy.sh" --role "$role" --binary "$dist_dir/holosmith" --no-build)
  if [ -n "$config" ]; then
    remote_argv+=(--config "$(ssh_quote "$config")")
  fi
  if [ -n "$root" ]; then
    remote_argv+=(--root "$(ssh_quote "$root")")
  fi
  if [ "$dry_run" = 1 ]; then
    remote_argv+=(--dry-run)
  fi
  if [ "$verbose" = 1 ]; then
    remote_argv+=(--verbose)
  fi
  remote_line "the target will run: $shown/scripts/deploy.sh ${remote_argv[*]:1}"
  if [ -t 0 ] && [ -t 1 ]; then
    run_flags=(-t)
  fi
  ssh "${run_flags[@]}" "$ssh_target" "${remote_argv[*]}" || status=$?
  if [ "$status" -ne 0 ]; then
    remote_line "\`$shown/scripts/deploy.sh --role $role\` on $ssh_target exited $status"
  fi
  exit "$status"
}

# ---- arguments ------------------------------------------------------------------------------------

report=""
commit=""
ssh=0
ssh_target=""
with_gate=0
while [ $# -gt 0 ]; do
  case "$1" in
    --root | --config | --binary | --role | --wait | --report | --commit | --to | --ssh)
      [ $# -ge 2 ] || misuse "$1 needs a value"
      option="$1"
      argument="$2"
      shift 2
      ;;
    --root=* | --config=* | --binary=* | --role=* | --wait=* | --report=* | --commit=* | --to=* | --ssh=*)
      option="${1%%=*}"
      argument="${1#*=}"
      shift
      ;;
    --rollback)
      rollback=1
      shift
      continue
      ;;
    --with-gate)
      with_gate=1
      shift
      continue
      ;;
    --no-build)
      build=0
      shift
      continue
      ;;
    --check)
      check=1
      shift
      continue
      ;;
    --no-drain)
      # The upgrade's and the rollback's own decision, and the drain phase is where it is read: a run that does not
      # drain ends the turns the restart finds.
      no_drain=1
      shift
      continue
      ;;
    --dry-run)
      dry_run=1
      shift
      continue
      ;;
    --verbose)
      verbose=1
      shift
      continue
      ;;
    --quiet)
      quiet=1
      shift
      continue
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      misuse "unknown argument: $1"
      ;;
  esac
  case "$option" in
    --root) root="$argument" ;;
    --config) config="$argument" ;;
    --binary) binary_flag="$argument" ;;
    --role) role="$argument" ;;
    --report) report="$argument" ;;
    --commit) commit="$argument" ;;
    --to) to_tag="$argument" ;;
    --wait) wait="$argument"; wait_given=1 ;;
    --ssh) ssh=1; ssh_target="$argument" ;;
  esac
done

case "$role" in
  auto | server | hub | both) ;;
  *) misuse "--role is auto, server, hub or both, not $role" ;;
esac

# The duration the health phase's poll is given. The shape is checked here and the value's own limits are the binary's
# (`Duration`'s: a whole number, a unit of ms/s/m, and more than zero), so a typo is this invocation's refusal rather
# than a phase that failed for a reason about the machine.
case "$wait" in
  *ms) number="${wait%ms}" ;;
  *s) number="${wait%s}" ;;
  *m) number="${wait%m}" ;;
  *) misuse "--wait is a whole number and a unit (10s, 1500ms, 2m), not $wait" ;;
esac
case "$number" in
  '' | *[!0-9]*) misuse "--wait is a whole number and a unit (10s, 1500ms, 2m), not $wait" ;;
esac

if [ "$verbose" = 1 ] && [ "$quiet" = 1 ]; then
  misuse "--verbose and --quiet are opposites: with --quiet there is no detail left to print"
fi

# The flags an invocation cannot mean. Each sentence says why, because "not allowed" leaves an operator reading the flag
# again rather than fixing their command line.
if [ -n "$report" ] && [ "$dry_run" = 1 ]; then
  misuse "--report writes the run's record and --dry-run writes nothing at all — not even its log — so a plan has nothing to put there: drop one of the two"
fi
if [ -n "$commit" ] && [ "$with_gate" = 0 ]; then
  misuse "--commit names the commit the gate must find on [update] source's master, and --with-gate was not given: without a gate there is nothing for it to be compared against"
fi
# A `--ssh` run is a transport and the target's own deploy, so every flag that would decide something here and mean
# nothing there is refused rather than dropped: a flag that pretends is worse than one that refuses.
if [ "$ssh" = 1 ]; then
  if [ "$role" = auto ]; then
    misuse "--ssh runs the deploy on another machine, and --role auto asks the config which half to install — that config is the target's, and this machine cannot read it: name the half, --role server or --role hub"
  fi
  if [ -n "$report" ]; then
    misuse "--ssh runs the deploy on another machine, and --report is this side's record: the run it would describe is the target's, so there is nothing here to write"
  fi
  if [ "$with_gate" = 1 ]; then
    misuse "--ssh sends this script and an artifact this machine already has; --with-gate proves the candidate tree here, which is not the tree the target runs"
  fi
  if [ "$rollback" = 1 ]; then
    misuse "--ssh copies the script and an artifact and runs an install or an upgrade there; --rollback switches this machine's current back one release and copies nothing"
  fi
  if [ "$no_drain" = 1 ]; then
    misuse "--ssh leaves the drain to the target's own run of this script, which decides it from the turns running there: --no-drain is this machine's"
  fi
  if [ "$wait_given" = 1 ]; then
    misuse "--ssh leaves the drain to the target's own run of this script, so --wait is not a wait this side can give it"
  fi
  if [ "$quiet" = 1 ]; then
    misuse "--ssh inherits the target's two streams, so its lines are this run's output: --quiet cannot filter a stream it did not produce"
  fi
fi
if [ -n "$to_tag" ] && [ "$rollback" = 0 ]; then
  misuse "--to names the release a rollback goes back to, and --rollback was not given"
fi
if [ "$rollback" = 1 ] && [ -n "$binary_flag" ]; then
  misuse "--binary names the artifact an install or an upgrade would install, and --rollback installs nothing: the release a rollback switches to is one the tree already holds"
fi

# ---- `--check`: the gate's first precondition, as a question -------------------------------------
#
# `--check` answers one question and exits: would this tree's own gate get past its first precondition on this machine,
# or does a marker in the image the gate would run in name another lock? `POST /api/update` asks it before it starts a
# job, so a candidate that cannot be verified here is answered on the press rather than in a run's opening seconds
# (ADR-0187). It is `scripts/verify.sh`'s pre-phase question, asked where the gate cannot answer yet — and asked of the
# **candidate tree's own** script, which is why it names no lock, no marker and no image of this script's own:
#
#   1. **the tag.** `scripts/project-image.sh tag` composes this tree's project image from this tree's recipe — no
#      daemon, no build, and the same script `scripts/verify-in-container.sh` composes its own image with, so the two
#      names cannot drift. `HOLOSMITH_VERIFY_IMAGE` and `HOLOSMITH_BASE_IMAGE` are removed first because the gate phase
#      removes them before it runs the wrapper: a tag composed over a caller's base is not the tag the gate would use.
#   2. **the image.** Absent is a pass: the wrapper builds it from this tree, so the crate set the gate would run
#      against is this tree's, whatever the daemon holds now.
#   3. **the check.** This tree's own `scripts/check-crate-set.sh`, in that image, with the tree mounted read-only at its
#      own path — the mount shape the wrapper asks its own "can the daemon see this tree" question with. Under
#      `/bin/bash`, because that script is bash and a `dash` reading it stops at `set -o pipefail` with a 2, which would
#      read as "not measured" on every machine.
#
# **3 is the only refusal, and it exits 3**; everything else is 0 and the press goes on — no daemon, no `docker` CLI, a
# tag that could not be composed, a `docker run` that itself failed, a `bin/bash` the image does not carry. A question
# that could not be put refuses nothing (ADR-0044, ADR-0187), and a refusal here would refuse presses on machines whose
# images are fine. One question, so `--check` is the whole invocation: a run's flag beside it would be dropped rather
# than read, and that is a refusal rather than a silence.

# The one command a `machine state` refusal names: a rebuild of this project's image from the candidate tree's own lock.
# `--force` because the tag exists and what is stale is its vendored set (ADR-0127), and the project's own name because the
# image a session here runs is this repository's (ADR-0126). One spelling, read three times: the exit-3 sentence quotes
# it, `--check`'s refusal quotes that same sentence, and the report's `gate.repair.verb` carries it, so the app can draw
# the command without parsing a sentence (ADR-0175).
machine_state_verb() {
  printf 'holosmith image build holosmith --force'
}

# The sentence a stale crate set owns: what it is, and the one host act that repairs it. `gate_verdict`'s exit-3 arm and
# `--check`'s refusal both quote it, so the repair an operator reads is one spelling whether it arrives before the gate
# is asked for or after it.
stale_crate_set_sentence() {
  printf "a lock the candidate tree carries — its \`Cargo.lock\` or its \`web/package-lock.json\` — is not the one the image the gate runs in vendored, which is a host act and not a broken registry: fetch that lock on a host that has one (\`cargo fetch --locked\` in the candidate tree), build the candidate tree's own image from it (\`%s\`), and run this again" "$(machine_state_verb)"
}

# The question itself: one tag, one `docker image inspect`, and at most one `docker run`. Answers 3 with the sentence on
# stderr when a marker names another lock, and 0 for every other ending — a pass and a measurement that could not be made
# are the same answer here, because neither is a reason to refuse a press.
check_crate_set() {
  local tag status=0 said
  unset HOLOSMITH_VERIFY_IMAGE HOLOSMITH_BASE_IMAGE
  tag="$(bash "$repo_root/scripts/project-image.sh" tag)" || status=$?
  if [ "$status" != 0 ] || [ -z "$tag" ]; then
    detail "this tree's project image tag could not be composed, so the crate set is not measured here"
    return 0
  fi
  if ! docker image inspect "$tag" >/dev/null 2>&1; then
    detail "$tag is not on this machine's daemon, and the gate builds it from this tree, so the crate set it would run against is this tree's"
    return 0
  fi
  status=0
  # `2>&1 >/dev/null`: the child's sentence is on its stderr, and its stdout is not one — one line per stale set, and
  # nothing at all when the sets match.
  said="$(docker run --rm --network none \
    --user "$(id -u):$(id -g)" \
    --volume "$repo_root:$repo_root:ro" \
    --workdir "$repo_root" \
    --entrypoint /bin/bash \
    "$tag" scripts/check-crate-set.sh 2>&1 >/dev/null)" || status=$?
  [ -z "$said" ] || detail "$said"
  if [ "$status" != 3 ]; then
    # 0 is a matching set and not a measurement that could not be made, so it is the one ending that earns no line: a
    # human running `--check --verbose` reads "not measured" for the endings that measured nothing and nothing at all
    # for the sets that match.
    [ "$status" = 0 ] || detail "the crate set was not measured: $tag's scripts/check-crate-set.sh answered $status"
    return 0
  fi
  printf 'deploy.sh: this tree cannot pass its own gate on this machine: %s. Nothing was asked of the machine — no gate ran, nothing was drained, switched or restarted.\n' \
    "$(stale_crate_set_sentence)" >&2
  return 3
}

if [ "$check" = 1 ]; then
  for word in "${argv[@]}"; do
    case "$word" in
      --check | --verbose) ;;
      *) misuse "--check answers one question about the tree this script is in and exits before a run exists, so $word cannot be given with it: run --check on its own" ;;
    esac
  done
  # Its status is the answer: 0 is "nothing stale, or nothing measured" and 3 is the crate set, which `set -e` carries
  # out as this script's own exit either way.
  check_crate_set
  exit "$?"
fi

# A remote run happens **here and now**, before a local path is resolved: `--config` and `--root` are the target's, so
# reading them against this machine would name a tree nobody asked about. It never returns — it refuses, or exits with
# the status of the deploy it ran over there.
if [ "$ssh" = 1 ]; then
  remote_deploy
fi

home="$(account_home)"
root="$(readlink -m -- "${root:-${HOLOSMITH_ROOT:-$home/.local/share/holosmith}}")"
config="$(readlink -m -- "${config:-$home/.config/holosmith.toml}")"
# The artifact a build leaves, derived from this machine's own architecture rather than spelled out: `scripts/build.sh`
# builds the target this machine is, and its `dist/<triple>/holosmith` is the one path a release is read from.
artifact="$repo_root/dist/$(uname -m)-unknown-linux-musl/holosmith"
if [ -n "$binary_flag" ]; then
  [ -f "$binary_flag" ] ||
    misuse "--binary names no file: $binary_flag is not there, and this run installs the artifact it is given"
  bin="$(readlink -m -- "$binary_flag")"
else
  bin="$artifact"
fi
data="$root/data"
log="$data/deploy.log"

# ---- the mode, from bytes -------------------------------------------------------------------------
#
# `readlink -f` resolves the whole chain, so a `current` that is a link to a release which is no longer there answers
# nothing — which is an install, because that machine has no binary to run. `cmp` is the repair test and the only one:
# two paths holding the same bytes are one release whichever name reached them.
#
# **The bytes are the ones this run installs, and a run that builds only writes them in its build phase** — so a run
# that builds reads the mode **twice**: once here, from whatever `dist/` holds (which is the *previous* build's bytes,
# and is what answers the first line, the log and whether a gate is skipped), and once when `phase_build` has written
# the bytes this run installs. Without the second reading a tree pulled since the last deploy compares a stale `dist/`
# with the live release, reads `repair`, and does nothing at all: the new binary lands in `dist/` and the machine goes
# on serving the release it already had. `decide_mode` is that one classification and the driver is its only second
# caller, so the rule is still one `cmp` and not two spellings of it.
#
# `--rollback` is the one mode no byte decides: the machine is being asked to go back, so nothing is compared and
# nothing is installed. It still reads the tree's own bytes — `resolve_rollback` below — because which release is live
# and which one is behind it are facts about the tree.
live="$(readlink -f -- "$root/current/holosmith" 2>/dev/null || true)"
# The link `current` names **at the moment this run found the machine**, read here and nowhere else: `restore_config` asks
# whether the machine still points at it before it puts a config file back (ADR-0184), and the switch reads this variable
# rather than a second `readlink` of the same link. An operator's own target is kept verbatim, absolute or not.
previous_link="$(readlink -- "$root/current" 2>/dev/null || true)"
# Whether `$bin` holds the bytes this run installs, or the file a build is about to overwrite: `--binary` names a file
# and `--no-build` installs the one `dist/` already holds, so both are final; a plan builds nothing; every other run
# rebuilds `dist/`, which is the one case where the answer below can be out of date.
builds=0
if [ -z "$binary_flag" ] && [ "$build" = 1 ] && [ "$dry_run" = 0 ]; then
  builds=1
fi
decide_mode() {
  if [ "$rollback" = 1 ]; then
    mode=rollback
  elif [ -z "$live" ]; then
    mode=install
  elif [ -f "$bin" ] && cmp -s -- "$live" "$bin"; then
    mode=repair
  else
    mode=upgrade
  fi
}
decide_mode

# ---- the log --------------------------------------------------------------------------------------
#
# Opened before the first phase, because the build is the longest thing this run does and the reason the log exists. The
# two directories are the tree phase's own first items at its own modes, made here for one reason only: a log has to
# live somewhere, and `<data>/deploy.log` is where a machine keeps the record of its own lifecycle.
open_log() {
  if [ "$dry_run" = 1 ]; then
    return 0
  fi
  install -d -m 0700 -- "$root" ||
    refuse "$root cannot be made: it is the root, the account's own state directory — make it as the account that runs this deploy, or name a tree you can write with --root"
  install -d -m 0755 -- "$data" || refuse "$data cannot be made"
  log_open=1
  log_line "=== $(date -Is) deploy.sh ${argv[*]-} (mode $mode)"
}

# ---- reading the release tree ----------------------------------------------------------------------
#
# Four facts about `<root>/releases`, and one decision made from them. They are up here, above the mode's phases,
# because the rollback's target is resolved *before* the drain — a refusal after a drain leaves the machine draining —
# and bash defines a function when it reads it.
#
# `release_order` is `release::history`'s one order: newest first, by the directory's modification time, ties by tag so
# two runs agree. A directory whose name is not one path segment, or that holds no `holosmith`, is not a release: it is
# left out of the order, out of a rollback's target and out of a prune, so an operator's `releases/notes/` is never
# counted and never deleted.
release_order() {
  local when tag
  [ -d "$root/releases" ] || return 0
  find "$root/releases" -mindepth 1 -maxdepth 1 -type d -printf '%T@\t%f\n' 2>/dev/null |
    while IFS=$'\t' read -r when tag; do
      case "$tag" in
        '' | . | .. | -*) continue ;;
        *[!A-Za-z0-9._+-]*) continue ;;
      esac
      [ -f "$root/releases/$tag/holosmith" ] || continue
      printf '%s\t%s\n' "$when" "$tag"
    done | sort -k1,1gr -k2,2 | cut -f2
}

# older_than <tag> [<order>]: the release one step back from `tag` in the tree's own order, or nothing when `tag` is the
# oldest or is not in the tree — `release::older_than`. The order is a parameter so a caller that has read it once does
# not read it twice.
older_than() {
  local order="${2:-$(release_order)}"
  printf '%s\n' "$order" | awk -v tag="$1" '$0 == tag { found = 1; next } found && NF { print; exit }'
}

# The tag a `current` link names, when it names one of this tree's releases: `releases/<tag>`, or the same through an
# absolute path. Anything else — a link an operator keeps somewhere else, or a name that is not one path segment —
# answers nothing, which is `release::tag_of`'s rule and what lets a refusal say "not one of this tree's releases".
link_tag() {
  local rest="$1" tag
  [ -n "$rest" ] || return 0
  case "$rest" in
    "$root/releases/"*) rest="${rest#"$root/"}" ;;
  esac
  case "$rest" in
    releases/*) tag="${rest#releases/}" ;;
    *) return 0 ;;
  esac
  case "$tag" in
    '' | . | .. | -*) return 0 ;;
    *[!A-Za-z0-9._+-]*) return 0 ;;
  esac
  printf '%s\n' "$tag"
}

# The releases a tree holds, as one clause a refusal carries: `… holds a, b` or `… (no release at all)`.
release_listing() {
  if [ -z "$1" ]; then
    printf '%s (no release at all)' "$root/releases"
  else
    printf '%s holds %s' "$root/releases" "$(printf '%s\n' "$1" | sed 's/$/,/' | tr -d '\n' | sed 's/,$//;s/,/, /g')"
  fi
}

# ---- what a rollback switches to ------------------------------------------------------------------
#
# A rollback installs nothing, so it is given no artifact: the release it switches to is one the tree already holds, and
# `$bin` becomes that release's own binary — the one `doctor`, `image build`, `smoke` and `status` are asked through,
# because the release about to serve is the one whose answers matter.
#
# The target and its three refusals are read **here**, before the mode's phases and so before the drain, because a
# refusal after a drain leaves the machine draining: `--to` a tag this tree does not hold, `--to` the release that is
# already live, and a tree with no release behind the live one. Each names what the tree does hold, so the operator's
# next command is on the line, and all three write nothing — not even the log, which is why this runs before
# `open_log`. The order and the membership rule are `release::history`'s; the sentences follow `rollback::choose`'s.
resolve_rollback() {
  local order back
  order="$(release_order)"
  previous_tag="$(link_tag "$previous_link")"
  if [ -z "$previous_tag" ]; then
    refuse "$root/current names ${previous_link:-nothing at all}, which is not one of this tree's releases: a rollback switches \`current\` between releases/<tag> directories and has to know which one is live. Nothing was drained and nothing was switched"
  fi
  if [ -n "$to_tag" ]; then
    case "$to_tag" in
      . | .. | -*) refuse "--to $to_tag cannot name a release: a release directory is one path segment that is not '-', '.' or '..'. Nothing was drained and nothing was switched" ;;
      *[!A-Za-z0-9._+-]*) refuse "--to $to_tag cannot name a release: a release directory's name is one path segment of letters, digits, '.', '-', '_' and '+'. Nothing was drained and nothing was switched" ;;
    esac
    if ! grep -qx -- "$to_tag" <<<"$order"; then
      refuse "--to $to_tag names no release in this tree: $(release_listing "$order"). Nothing was drained and nothing was switched"
    fi
    if [ "$to_tag" = "$previous_tag" ]; then
      refuse "--to $to_tag is the release \`current\` already names: a rollback switches \`current\` away from what it names, so this would be a restart with no release changed (\`systemctl --user restart holosmith.service\` is that command). Nothing was drained and nothing was switched"
    fi
    back="$to_tag"
  else
    if ! grep -qx -- "$previous_tag" <<<"$order"; then
      refuse "\`current\` names releases/$previous_tag, and this tree holds no release by that name with a \`holosmith\` in it ($(release_listing "$order")): the order to go one back in is built from the directories that do, and none of them is the live one. Nothing was drained and nothing was switched"
    fi
    back="$(older_than "$previous_tag" "$order")"
    [ -n "$back" ] ||
      refuse "releases/$previous_tag is the oldest release this tree holds ($(release_listing "$order")), so there is no release behind it to go back to: --to TAG names one explicitly. Nothing was drained and nothing was switched"
  fi
  back_tag="$back"
  bin="$root/releases/$back/holosmith"
}

# ---- the mode the run is in ------------------------------------------------------------------------
#
# Printed first, because the first question an operator has is which of the four this run read and from what. A
# rollback's target is then resolved — it can refuse, and a refusal writes nothing at all, not even the log, which is
# why both come before `open_log`.
note "deploy: mode: $mode"
case "$mode" in
  rollback) resolve_rollback ;;
esac

# `--dry-run` writes nothing, so it cannot build: the artifact it would install has to be there already.
if [ "$dry_run" = 1 ] && [ ! -f "$bin" ]; then
  misuse "a plan builds nothing, so it installs the artifact that is already there — and $bin is not: build it with scripts/build.sh, or name one with --binary"
fi

# The log first, and the report's seed after it: `open_log` is what makes `$root` and `$data`, and `--report`
# conventionally names a file inside them — `<data>/update.json` is the promotion's — so a seed written first fails on a
# machine whose tree does not exist yet and exits 1 with a sentence about a report rather than about the machine. The
# seed is still before the first phase and before the machine is asked anything: a caller that polls `--report` reads a
# run from the moment one exists, which is what makes "is a promotion running, and since when" a question the file
# answers rather than one only `systemctl` could.
open_log
log_line "deploy: mode: $mode"
report_seed

# ---- what this run decides, and where -------------------------------------------------------------
#
# The half this run installs, and the role the machine ends with. `auto` is the config's role, which is what `install`
# asks: `hub` installs the hub's half and `server`/`both` the server's. The union is `deploy::union`'s rule — `both` is
# absorbing — and it is read **before** the tree phase writes the config, because afterwards the file would already
# hold what this run just decided.
resolve_half() {
  local phase="$1" found
  if [ -n "$half" ]; then
    return 0
  fi
  case "$role" in
    server) half=server ;;
    hub) half=hub ;;
    # The hub's half writes nothing the server's does not: the tree, the unit and the wait are the same, and what the
    # server's adds is the two images. So `both` is the server's half, and the union is what makes the config say so.
    both) half=server ;;
    auto)
      config_value role "$phase"
      found="$value"
      case "$found" in
        hub) half=hub ;;
        server | both) half=server ;;
        *) failed "$phase" "the config's role resolves to '$found', which is not a role: role is hub, server or both" ;;
      esac
      ;;
  esac
}

# The role the machine holds after this run's half is installed: `deploy::union`, in the four arms it has.
role_after() {
  case "$1:$half" in
    both:*) printf 'both\n' ;;
    server:server | hub:hub) printf '%s\n' "$1" ;;
    *) printf 'both\n' ;;
  esac
}

# One key of the config, resolved into `value`: `config get`'s answer, which is the value `config show` writes.
config_value() {
  holosmith config get "$1" || failed "$2" "$(first_line "$output")"
  value="$(first_line "$output")"
}

# One line of `holosmith version`, into `value`: `version`, `git_tag` or `release`.
version_value() {
  holosmith version || failed release "$(first_line "$output")"
  value="$(printf '%s\n' "$output" | awk -v key="$1" '$1 == key { print $2; exit }')"
}

# ---- gate -----------------------------------------------------------------------------------------
#
# `--with-gate`: the candidate tree's own proof, before the promotion's phases (ADR-0110 D2). One phase and not a
# wrapper around the run, so its line is read like every other phase's — and nothing is drained, written, switched or
# restarted until the tree has proven itself. A mode that promotes nothing says so and goes on.
#
# Four questions, and each one can only refuse:
#
#   1. **the candidate.** `[update] source` is the checkout whose gate proves the tree — read from the config and never
#      guessed, because a run that picked a tree would be proving one nobody asked about. Its `master` is the commit the
#      run is about, and `--commit`, when a press carried one, has to be that commit: a press that arrives after `master`
#      moved is a press about a tree nobody saw.
#   2. **the room.** The gate writes about ten gigabytes into that tree — `cargo build --locked`, `cargo clippy`, every
#      test binary and both musl release builds (ADR-0107) — so `df -Pk` has to answer ten gigabytes free on that
#      filesystem first, with `pass.rs`'s number and its sentence, because a run that fills the disk takes the machine's
#      database down with it.
#   3. **the gate itself.** `<source>/scripts/verify-in-container.sh`, in the tree's own project image — composed by the
#      wrapper, which is why this run names no image and **removes** `HOLOSMITH_VERIFY_IMAGE` and `HOLOSMITH_BASE_IMAGE`
#      from the environment it hands over: the tag is a digest over that tree's recipe over a base, so a caller's export
#      would be a caller composing the tag, and a gate in another tree's image would judge another tree's crates.
#   4. **the verdict**, the `SKIP ` count and the failing line: `gate_verdict` below is the one translation of the
#      wrapper's status, and the two kinds of red line the loop kept are what a refusal names.
#
# The gate's own lines go to the log as they arrive and to stderr, because it prints for about three quarters of an hour
# and that output is the whole feedback a job has. Its tail stays there, and **one line of it does not**: the red one
# that names the failing assertion — or the test whose block panicked — which `gate.failure` carries and a refused run's
# sentence quotes, because finding that line in a log of fourteen thousand lines is the whole cost of a refusal read on
# a phone (ADR-0166). That one line is the only thing this script ever quotes from the gate.
phase_gate() {
  local script status=0 line available needed commit_now tag_now source_tree status_file
  local gate_fail_pending=0 gate_in_test=0 gate_panicked="" gate_detail_line
  if [ "$dry_run" = 1 ]; then
    say gate skipped "a plan runs nothing: the gate is a container, a build of the web app and both musl artifacts and every test binary into that tree, and a plan starts none of them"
    return 0
  fi
  case "$mode" in
    repair)
      # A repair's bytes are the live release's — but only a run that does not rebuild them knows that: a run that builds
      # compares the *previous* build's `dist/`, and a build that writes something else makes this a promotion, which is
      # the one thing a press must not have skipped its gate for. `builds` is the classification's answer to that.
      if [ "$builds" = 0 ]; then
        say gate skipped "a repair writes nothing and restarts nothing, so there is no candidate for a gate to prove: this run measures the bytes the tree already holds"
        return 0
      fi
      ;;
    rollback)
      say gate skipped "a rollback promotes nothing: it switches \`current\` to a release this tree already holds, and the gate is the proof a candidate passes before it is made live"
      return 0
      ;;
  esac

  # 1. The candidate: the checkout the config names, its `master`, and the commit a press carried.
  if ! holosmith config get update.source; then
    gate_refuse "this machine's config names no [update] source, so there is no checkout whose gate could prove a candidate: a promotion runs the gate in the tree it would make live, and this run cannot guess one — set [update] source to a checkout of this repository in $config, and run this again. Nothing was run"
  fi
  source_tree="$(first_line "$output")"
  run git -C "$source_tree" rev-parse master ||
    gate_refuse "$source_tree's master cannot be read ($(first_line "$output")), so this run cannot say which commit the gate is about: [update] source has to name a checkout of this repository whose master has a commit. Nothing was run"
  commit_now="$(first_line "$output")"
  run git -C "$source_tree" describe --tags --always ||
    gate_refuse "$source_tree's \`git describe\` answered nothing ($(first_line "$output")), so the release this candidate would become has no tag: [update] source has to name a checkout of this repository. Nothing was run"
  tag_now="$(first_line "$output")"
  # Before the comparison, so a report about a refused press still names the candidate it was refused against.
  report_candidate=1
  report_source="$source_tree"
  report_commit="$commit_now"
  report_tag="$tag_now"
  if [ -n "$commit" ] && [ "$commit" != "$commit_now" ]; then
    gate_refuse "this press is about commit $commit and $source_tree's master is $commit_now, so the tree the gate would prove is not the tree that was pressed: nothing was run — press again, and the run will be about master's commit then"
  fi

  # 2. The room, measured the way `disk::measure` and `disk::available_gb` measure it — `df -Pk`'s second line, its
  #    available-blocks column in whole GB — against `pass::NEEDED_GB`'s ten.
  if ! run df -Pk -- "$source_tree"; then
    gate_refuse "the free space on the filesystem that holds $source_tree could not be measured ($(first_line "$output")), so this run cannot say whether the gate has room for its writes and nothing was run: install coreutils, or point [update] source at a checkout on a filesystem \`df -Pk\` can read"
  fi
  available="$(printf '%s\n' "$output" | sed -n '2p' | awk '{ print $4 }')"
  needed=10
  case "$available" in
    '' | *[!0-9]*)
      gate_refuse "\`df -Pk $source_tree\` answered no available-blocks column, so this run cannot say whether the gate has room for its writes and nothing was run: install coreutils, or point [update] source at a checkout on a filesystem \`df -Pk\` can read"
      ;;
  esac
  available=$((available / 1024 / 1024))
  if [ "$available" -lt "$needed" ]; then
    gate_refuse "$source_tree has $available GB free on its filesystem and a pass of the gate needs $needed GB there: it builds the web app, both musl artifacts and every test binary into that tree. Nothing was run — free $((needed - available)) GB on that filesystem, or point [update] source at a checkout on one that has it, and run this again"
  fi

  # 3. The gate: the candidate tree's own wrapper, from that tree's directory, with no image of this run's naming.
  script="$source_tree/scripts/verify-in-container.sh"
  [ -f "$script" ] ||
    gate_refuse "$script is not there: a pass of the gate runs the candidate tree's own wrapper, so [update] source has to point at a checkout of this repository. Nothing was run"
  report_gate=1
  report_gate_command="$script"
  report_gate_skips=0
  report_gate_skipped=()
  report_gate_failure=""
  log_line "  + $script (in $source_tree; HOLOSMITH_VERIFY_IMAGE and HOLOSMITH_BASE_IMAGE removed)"
  if [ "$quiet" = 0 ]; then
    printf 'deploy.sh: running %s in %s — about three quarters of an hour, and its own lines follow this one\n' \
      "$script" "$source_tree" >&2
  fi
  # Its output is forwarded line by line rather than captured whole: the run prints for three quarters of an hour, and
  # a caller watching it needs the lines as they arrive. The status comes back through a file because the reader is a
  # `while` over a process substitution — the loop stays in this shell (so the `SKIP ` count and the failing line
  # survive) and a subshell's exit status does not.
  #
  # **Two kinds of red line are kept, and one of them is reported** (ADR-0166): the last `FAIL <case>/<assertion>` line
  # with the indented detail under it — `scripts/verify.sh`'s `fail` writes the assertion at column 0 and its
  # `expected`/`got` sentence five columns in — and, for a log whose red line is a test's rather than an assertion's, the
  # first `panicked at` line of the last `---- <test> stdout ----` block. A `FAIL ` line wins when a log holds both,
  # because it is the gate's own last word on which assertion failed and it is printed after the test output it
  # summarizes; the panic is what a gate that printed no `FAIL ` line still says. The rest of the gate's output stays in
  # the log — this is one line of it, not a tail.
  status_file="$(mktemp)"
  while IFS= read -r line; do
    case "$line" in
      'SKIP '*)
        report_gate_skips=$((report_gate_skips + 1))
        report_gate_skipped+=("$line")
        ;;
      'FAIL '*)
        report_gate_failure="$line"
        gate_fail_pending=1
        ;;
      '---- '*' stdout ----')
        gate_in_test=1
        gate_panicked=""
        ;;
      *)
        if [ "$gate_fail_pending" = 1 ]; then
          gate_fail_pending=0
          case "$line" in
            [[:space:]]*)
              gate_detail_line="$(trimmed "$line")"
              [ -z "$gate_detail_line" ] || report_gate_failure="$report_gate_failure $gate_detail_line"
              ;;
          esac
        elif [ "$gate_in_test" = 1 ] && [ -z "$gate_panicked" ]; then
          case "$line" in
            *'panicked at'*) gate_panicked="$(trimmed "$line")" ;;
          esac
        fi
        ;;
    esac
    log_line "  | $line"
    if [ "$quiet" = 0 ]; then
      printf '%s\n' "$line" >&2
    fi
  done < <(
    status=2
    if cd -- "$source_tree"; then
      unset HOLOSMITH_VERIFY_IMAGE HOLOSMITH_BASE_IMAGE
      status=0
      "$script" 2>&1 || status=$?
    fi
    printf '%s\n' "$status" >"$status_file"
  )
  status="$(cat -- "$status_file")"
  rm -f -- "$status_file"
  # The one rule, in one place: an assertion's line if the gate printed one, and a test's panic otherwise. Empty stays
  # empty — the report writes that as `null`, and a verified gate's is always empty.
  [ -n "$report_gate_failure" ] || report_gate_failure="$gate_panicked"

  # 4. The verdict.
  report_gate_exit="$status"
  gate_verdict "$status" "$source_tree"
  report_gate_ending="$gate_ending"
  if [ "$gate_ending" = verified ]; then
    say gate ok "the gate ended verified (exit $status)$(skips_clause "$report_gate_skips"): the tree is proven, and the artifact its build phase wrote is the one this run promotes"
    return 0
  fi
  say gate failed "the gate ended $gate_ending (exit $status)$(skips_clause "$report_gate_skips"): $gate_said"
  case "$gate_ending" in
    refused) report_end refused "$gate_said" ;;
    *) report_end could-not-verify "$gate_said" ;;
  esac
  exit "$gate_code"
}

# The gate's own refusal: a phase line, so the run's list says where it stopped, and a report that says **refused**
# rather than `failed` — the tree was not judged and the machine was asked nothing, which is `pass::State::Refused`'s
# own distinction. Exit 1 is the run's: a gate that never ran is a phase that stopped the run.
gate_refuse() {
  say gate failed "$1"
  report_end refused "$1"
  exit 1
}

# The clause a refused promotion owes a reader: what to run to learn whether a repair worked, without spending the
# gate's whole cost again (ADR-0173).
#
# The gate's own red line is `FAIL <name>/<assertion>` with its detail after it, so the name is the line's words up to
# the slash — the same line the report carries verbatim as `gate.failure` (ADR-0166), which is why nothing is derived
# twice.
#
# **`<name>` is a case or a phase, and which one is the gate's answer rather than a list kept here.** `--list` prints
# one `<phase> <case> <tier>` line per case and exits before a run exists, so its second column is a name `--case` accepts
# and its first a phase `--phase` accepts. The phases that are a command and not a case — `fmt`, `clippy`, `web`, `test`,
# `migrations`, `build`, `embed` — appear in no `--list` line, so the second ask is the phase refusal, which names all
# thirteen and answers to the same rule: both of them are bash that reads no toolchain, claims no run record and sweeps
# nothing, so they cost milliseconds in a failure path.
#
# A name that is neither gets the sentence that says so rather than an invented one — the shape
# `FAIL <case>-<label>/no_cors` has, where the gate spells an assertion that belongs to no case name — and so does a
# `--list` that cannot be read, which is why neither ask leaves a guess behind it. An empty field gets nothing at all:
# the sentence above it already points a reader at the log.
#
# **The tier is the third column of that same list** (ADR-0177, ADR-0179). `--list` prints `<phase> <case> <tier>`, and a
# case's line says `sandbox` when its measurement needs no Docker daemon, `daemon` when its subject is one of ADR-0171
# D3's 20, and `network` when the measurement builds an image whose pinned source has to answer — so the gate that knows
# which case it dropped is the one that says who can pick it up, and no list of daemon-shaped
# cases is kept here. The two words an older gate printed, `session` and `host`, are read as the same answers: a
# candidate tree one release older is the shape a promotion meets on its first upgrade. A phase is the strongest answer
# any case the list credits to it is — `network` over `daemon` over `sandbox` — which is what makes
# `serve` a host's and `quick` a sandbox one; a phase the list does not carry (the seven that are a command and no case) is
# neither, and neither is any case on a checkout whose `--list` still prints two columns. Those are `null` in the
# report, which is the absence of an answer and not a fourth tier.
#
# **`scripts/verify-in-container.sh` in the candidate tree** is what the clause names, because that is the script the
# promotion ran: `scripts/verify.sh`'s `build` phase refuses a rustc that is not `pins/rust.txt`'s, which is the reason
# the wrapper exists, and the wrapper parses no argument of its own — its header says so — so the flag reaches the gate
# unchanged and this clause needs no second parse. The tree is quoted, so a checkout whose path holds a space prints a
# command that can be pasted and not a command that splits into two words.
#
# The command is `gate_replay`'s answer and the sentence is prose around it, because the report carries the command
# itself as `gate.repair.replay` (ADR-0175) and a second derivation there would be a second thing to keep true. That is
# why this sets globals rather than printing: a command substitution runs in a subshell, so the fields a caller needs
# beside the sentence would be lost with it.
gate_replay() {
  local tree="$1" rest="" name="" listed="" cases="" phase_column="" phases="" verb="" noun="case"
  replay_name=""
  replay_tier=""
  replay_command=""
  replay_tree=""
  replay_clause=""
  case "$report_gate_failure" in
    'FAIL '*)
      rest="${report_gate_failure#FAIL }"
      case "$rest" in
        */*) name="${rest%%/*}" ;;
      esac
      ;;
  esac
  if [ -n "$name" ]; then
    # The two asks, both of them ending before the gate's run exists, and both of them handled rather than left to
    # `set -e`: this is a refusal's failure path, and a probe that cannot run must cost the clause its name and not turn
    # the refusal into a crash.
    listed="$("$tree/scripts/verify.sh" --list 2>/dev/null)" || listed=""
    phase_column="$(printf '%s\n' "$listed" | awk '{ print $1 }')"
    cases="$(printf '%s\n' "$listed" | awk '{ print $2 }')"
    if grep -qxF -- "$name" <<<"$phase_column"; then
      verb=--phase
      noun=phase
    elif grep -qxF -- "$name" <<<"$cases"; then
      verb=--case
    fi
    if [ -z "$verb" ]; then
      # The phase refusal, whose own sentence is what `case_gate_selection` asserts word for word, so a gate that moved
      # it is a red line in this tree rather than a replay that quietly stops naming phases.
      phases="$({ "$tree/scripts/verify.sh" --phase nosuch 2>&1 || true; } |
        sed -n 's/^verify\.sh: these are the phases, cheapest first: //p')"
      if grep -qwF -- "$name" <<<"$phases"; then
        verb=--phase
        noun=phase
      fi
    fi
    if [ -n "$verb" ]; then
      replay_name="$name"
      replay_command="cd '$tree' && scripts/verify-in-container.sh $verb $name"
      replay_tree="cd '$tree' && scripts/verify.sh $verb $name"
      # The tier, from the list's third column and nothing else (ADR-0177, ADR-0179): a case's is its own line's, and a
      # phase's is the strongest any case its list credits to it is. A list that prints two columns is an older checkout
      # and a phase the list does not carry is a command rather than a case, so both leave the field empty — the file's
      # `null`, and not a guess that would tell a session to run a command it cannot. The two words an older gate printed
      # are answers too, so they are read rather than dropped. The names are matched as words and not as
      # lines, because a case is a name and not a pattern.
      # A here-string and not a pipe, the way `scripts/verify.sh` reads its own lists: an `awk` that answers at its first
      # match leaves the read end closed while the writer may still be writing, and under `pipefail` that writer's SIGPIPE
      # is the whole run's exit — a refusal turned into a 141 by its own repair. A here-string has no writer to signal.
      if [ "$verb" = --case ]; then
        replay_tier="$(awk -v n="$name" '$2 == n && $3 ~ /^(sandbox|daemon|network|session|host)$/ { print $3; exit }' <<<"$listed")"
      else
        replay_tier="$(awk -v p="$name" '$1 == p && $3 == "network" { net = 1; next }
          $1 == p && ($3 == "daemon" || $3 == "host") { host = 1; next }
          $1 == p && ($3 == "sandbox" || $3 == "session") { quiet = 1; next }
          $1 == p { other = 1 }
          END { if (net) print "network"; else if (host) print "daemon"; else if (quiet && !other) print "sandbox" }' <<<"$listed")"
      fi
      replay_clause="To re-run just that $noun, in the candidate tree: $replay_command"
    fi
  fi
  if [ -z "$replay_command" ] && [ -n "$report_gate_failure" ]; then
    replay_clause="That line names no case, so this run cannot say which case to re-run: the gate's log is the account of what failed"
  fi
}

# The wrapper's status in the three values a caller needs: the verdict's own word, the run's exit code, and the sentence
# the report carries.
#
# `scripts/verify-in-container.sh`'s header names every code, and `pass.rs`'s `verdict` is the same map for the verb this
# phase replaces, so the words are that function's: 0 **verified**, 1 the tree **failed the gate**, 3
# `scripts/check-crate-set.sh`'s **stale crate set** — a host act and not a broken registry — and 2, 4, 125, 126, 127,
# 137 and anything else a gate that reached **no verdict about the tree**.
#
# **The run's code is not always the gate's.** 0 and 1 already mean what they mean here, and 4 is forwarded because it is
# one fact at every layer: `scripts/verify.sh` writes it for a build that could not fetch a source it pins, `server
# deploy` answers it for step 3, and ADR-0111 gives it to a promotion's caller as a host that did not answer rather than
# as a verdict. Everything else is **2** — this run could not happen here — because a gate that reached no verdict
# measured nothing: 3 is a host act, 2 is the wrapper refusing to start, and 125, 126, 127 and 137 are `docker run`'s
# own.
#
# The exit-1 sentence carries the replay: the gate's `FAIL <case|phase>/<assertion>` line names the case or the phase,
# and re-running that one thing in the candidate tree is how a reader learns whether a repair worked without spending
# the gate's whole cost again (ADR-0173). `gate_replay` derives it from the line itself and from the gate's own
# vocabulary, so the sentence cannot name a case the gate did not and cannot name a phase the gate would refuse.
#
# **The same call fills the report's `gate.repair`** (ADR-0175): the class says who can repair the refusal, and the
# fields are the ones this verdict already knows — the case or phase, the tier the gate credits it to, and the two
# commands that re-run it, one per tier (ADR-0177). A verified gate's object is `null` — `report_repair_class` stays
# empty — and a gate that never reached a verdict is the machine's or, when its status is one this run cannot read,
# nobody's this run can name.
gate_verdict() {
  local code="$1" tree="${2:-}" reason=""
  # Rebuilt for this verdict, because empty is the report's `null` and no other ending's object may survive into this
  # one's file.
  report_repair_class=""
  report_repair_case=""
  report_repair_tier=""
  report_repair_replay=""
  report_repair_tree_replay=""
  report_repair_verb=""
  case "$code" in
    0)
      gate_ending=verified
      gate_code=0
      gate_said=""
      return 0
      ;;
    1)
      gate_ending=refused
      gate_code=1
      gate_said="the gate ran and the tree failed it (exit 1), so nothing was promoted: nothing was asked of the machine — no smoke run, no drain, nothing switched. Its \`FAIL\` line and the rest of what it printed are this run's log"
      if [ -n "$report_gate_failure" ]; then
        gate_said="the gate ran and the tree failed it (exit 1), so nothing was promoted: nothing was asked of the machine — no smoke run, no drain, nothing switched. The gate's own line is: $report_gate_failure"
      fi
      # The fields a reader acts on. Empty when there is nothing to replay: no red line at all, or one whose name is
      # neither a case nor a phase — `gate_replay` says which, in a sentence, rather than inventing a name.
      gate_replay "$tree"
      if [ -n "$replay_clause" ]; then
        gate_said="$gate_said. $replay_clause"
      fi
      # A tree failed the gate, so a session can repair it when the gate named what to re-run. A red line that named
      # neither leaves this run unable to say whose the refusal is, which is the fourth class rather than a guess. The
      # tier and the tree's own command are what makes the object answer the actor it names (ADR-0177): `replay` is the
      # wrapper's and stays the host's spelling, and `tree_replay` is the one a session's container can run.
      report_repair_case="$replay_name"
      report_repair_tier="$replay_tier"
      report_repair_replay="$replay_command"
      report_repair_tree_replay="$replay_tree"
      if [ -n "$replay_command" ]; then
        report_repair_class="tree fact"
      else
        report_repair_class="unattributed"
      fi
      return 0
      ;;
    3)
      gate_ending="stale crate set"
      gate_code=2
      report_repair_class="machine state"
      report_repair_verb="$(machine_state_verb)"
      gate_said="the gate answered 3: $(stale_crate_set_sentence). Nothing was asked of the machine — no smoke run, no drain, nothing switched."
      return 0
      ;;
    2)
      gate_code=2
      # Every status below reached no verdict about the tree, and each is this machine's to repair — a wrapper that would
      # not start, `docker run`'s own codes, a kernel kill — except the host that did not answer (4) and a status none of
      # these words names, which is this run's inability to read the gate and blames nothing (ADR-0175).
      report_repair_class="machine state"
      reason="\`scripts/verify-in-container.sh\` refused to start, or \`scripts/verify.sh\` was handed an argument it does not know (exit 2), and the gate's own first line says which"
      ;;
    4)
      gate_code=4
      report_repair_class="host fact"
      reason="a build in the gate could not fetch a source it pins (exit 4): the machine did not reach the host that serves the two musl cross toolchains, so the product images were never built and no case ever judged this tree — this is a host that did not answer and not a tree that failed, and running it again when that host answers is the whole of the repair"
      ;;
    125)
      gate_code=2
      report_repair_class="machine state"
      reason="\`docker run\` itself failed (exit 125), so no container ran the gate"
      ;;
    126)
      gate_code=2
      report_repair_class="machine state"
      reason="a command the gate's container runs is not executable (exit 126)"
      ;;
    127)
      gate_code=2
      report_repair_class="machine state"
      reason="a command the gate's container runs is not there (exit 127)"
      ;;
    137)
      gate_code=2
      report_repair_class="machine state"
      reason="the kernel killed the gate's container (exit 137), which is a signal and not a verdict about the tree"
      ;;
    *)
      gate_code=2
      report_repair_class="unattributed"
      reason="the gate answered $code, which is none of 0, 1, 2, 3, 4, 125, 126, 127 or 137, so it reached no verdict this run can read"
      ;;
  esac
  gate_ending="could not verify"
  gate_said="the gate could not verify this tree, so nothing was promoted: $reason. Nothing was asked of the machine — no smoke run, no drain, nothing switched."
}

# The clause a gate's ending carries when it skipped something: a `SKIP ` line is a case that measured nothing, so a green
# run says how many there were. `pass.rs`'s rule and its words, over the same number.
skips_clause() {
  case "$1" in
    0) printf '' ;;
    1) printf ', 1 SKIP (a line the gate measured nothing for)' ;;
    *) printf ', %s SKIP (lines the gate measured nothing for)' "$1" ;;
  esac
}

# ---- build ----------------------------------------------------------------------------------------
#
# `scripts/build.sh` is the tree's one build path, and the artifact it leaves is the only thing this run installs: a
# deploy that installed the file it happens to be running would make where it was started from a fact about the
# machine.
phase_build() {
  local status=0
  if [ -n "$binary_flag" ]; then
    say build skipped "the artifact is --binary's, so nothing was built: $bin"
    return 0
  fi
  if [ "$build" = 0 ]; then
    [ -f "$bin" ] ||
      misuse "--no-build with no artifact: $bin is not there, so there is nothing to install — build it with scripts/build.sh, or name one with --binary"
    say build ok "nothing was built (--no-build): $bin"
    return 0
  fi
  if [ "$dry_run" = 1 ]; then
    say build skipped "a plan builds nothing: $bin is the artifact it would install"
    return 0
  fi
  run "$repo_root/scripts/build.sh" || status=$?
  if [ "$status" != 0 ]; then
    failed build "scripts/build.sh failed (exit $status): $(first_line "$output")"
  fi
  [ -f "$bin" ] || failed build "scripts/build.sh answered 0 and left no artifact at $bin"
  say build changed "scripts/build.sh wrote $bin"
}

# ---- preflight ------------------------------------------------------------------------------------
#
# `doctor --quick --deploy` is the list an install reads, with the exit code that answers only the findings an install
# cannot repair — a held port, a wrong mode in the install tree and a `current` that does not resolve are the three,
# and they are this line's remark. Nothing is re-read here: the deploy's step 1 and this phase are one reading.
#
# **The list is asked with the config's own role**, which is the one place this phase is not the deploy's step 1: that
# step asks with the role of the half it installs (`deploy::run_as`'s `checked`), and the script has no way to say
# "read this file as another role" without writing a second copy of it. The two agree wherever the effect is real — on
# a fresh machine the defaults and the half are both the server's, and on a hub-configured machine both are the hub's —
# and they differ only for a `--role` that contradicts the config, where this phase asks one extra question rather than
# one too few.
#
# **The second question is the release the switch back would restart** (`switch_back_loads_config`), and it is here
# because this is the last cheap point before the machine is touched: a refusal above costs no smoke run, no drain and no
# write. Nothing else in the run asks it — every other phase asks the binary this run installs, and the release that is
# replaced answers nothing until a switch back hands it the file.
phase_preflight() {
  local status=0 tally remarks
  holosmith doctor --quick --deploy --root "$root" || status=$?
  if [ "$status" != 0 ]; then
    failed preflight "$(first_fail "$output")"
  fi
  tally="$(printf '%s\n' "$output" | sed -n 's/^doctor: \([0-9][0-9]* findings: .*\)$/\1/p' | tail -1)"
  remarks="$(printf '%s\n' "$output" | sed -n 's/^doctor: deploy: remarks: //p')"
  # **After** the doctor's answer has been read out of `output`: the second question is another child, and `run` leaves
  # that one's output there.
  switch_back_loads_config
  if [ -n "$remarks" ]; then
    say preflight ok "$tally; this run repairs $remarks"
  else
    say preflight ok "$tally"
  fi
}

# ---- the file the switch back restarts the release it replaced on ----------------------------------
#
# **A promotion's revert arm starts the release it replaced, on the file this run leaves** — and that file is the
# candidate's own rendering, because `config_body` is `config show` of this binary's key table. The walk refuses a name it
# does not know, deliberately, so a release that has added or removed a key refuses the other release's spelling of it:
# `agent_image` is `unknown key` to the release that named `base_image` and the other way round (`docs/config.md`'s "Keys
# that are gone"). A promotion that ends on a failed poll would put `current` back to a release handed a file it cannot
# load, restart it, and leave nothing live — an ending neither arm caused, which is the window this and `restore_config`
# close between them.
#
# **This half is the operator's own edit, which a copy taken at run start cannot help with**: a file already written in
# the candidate's spelling is one the *running* release cannot load, so the switch back would restore the same broken
# file. Asking the release `current` names — with its own binary, which is the one systemd would start — is the only
# answer that is about the release the switch back restarts, and it is asked before the machine is touched. The verb is
# `config validate`: it loads the file and nothing else, so a held port or a machine's disk cannot refuse a promotion
# through it, and it is a verb of the config module's first landing rather than one this release adds (ADR-0006).
#
# **The other half is the run's own write** (`restore_config`): a candidate that *adds* a key would otherwise be
# unpromotable, because the file this run writes names the added key and no file that names it loads in the release a
# switch back restarts — refusing that would refuse every release that grows the key table. So the tree phase keeps the
# bytes it found and the switch back puts them back. Two facts, and neither alone is the guarantee.
#
# A **rollback** shares none of this window and needs no second question: its own preflight above asks `$bin`, which for a
# rollback is the release it switches to, so a file that release cannot load is already refused before the drain. An
# **install** has nothing to switch back to and writes the file it will run on, and a **repair** writes nothing.
switch_back_loads_config() {
  local live_tag said
  if [ "$mode" != upgrade ] || [ ! -f "$config" ]; then
    return 0
  fi
  live_tag="$(current_release)"
  if run "$root/current/holosmith" config validate --config "$config"; then
    return 0
  fi
  said="$(first_line "$output")"
  failed preflight "$live_tag cannot load $config ($said), and it is the release \`current\` names — the one a switch back restarts on the file this run leaves — so a revert would restart it on a file that refuses it and leave nothing live, an ending neither arm caused. The release this run installs ($bin) does load that file, so this run will not guess a file both releases can load: nothing was drained, nothing was written and nothing was switched — edit $config so both releases can load it (a key one release no longer names is left out, not renamed), and run this again"
}

# The release `current` names, as a sentence can carry it: `releases/<tag>` when the link names one of this tree's
# releases, and the path it resolves to otherwise — an operator's own link is theirs, and a refusal has to name it.
current_release() {
  local tag resolved
  tag="$(link_tag "$previous_link")"
  if [ -n "$tag" ]; then
    printf 'releases/%s\n' "$tag"
    return 0
  fi
  resolved="$(readlink -f -- "$root/current" 2>/dev/null || true)"
  printf '%s\n' "${resolved:-${previous_link:-$root/current}}"
}

# ---- images ---------------------------------------------------------------------------------------
#
# The two images this binary belongs in, built before anything needs them: a fresh machine should not pay six minutes of
# build inside somebody's first turn. The read and the build are one call — `image build --product` — so this phase
# cannot build what the labels already call current, and exit 4 is the pinned fetch that did not answer rather than a
# verdict, forwarded unchanged (ADR-0111).
phase_images() {
  local status=0 sentence
  resolve_half images
  if [ "$half" = hub ]; then
    say images skipped "a hub builds no images: it runs no containers, so there is nothing for it to build"
    return 0
  fi
  if [ "$dry_run" = 1 ]; then
    say images skipped "a plan builds nothing: the label read and the build are one call, so there is no read to print"
    return 0
  fi
  holosmith image build --product || status=$?
  case "$status" in
    0) ;;
    4)
      # The build's own code, and the one status that is not this run's verdict: a host that could not reach the source
      # the recipe pins. `scripts/build.sh` and `scripts/verify.sh` answer 4 for the same fact. The line is the child's
      # own sentence — the one that names the host and the pinned fetch — and not its first line, which is the tag it
      # had started on.
      sentence="$(said 'image build')"
      say images failed "$sentence"
      # And the report's ending, which this arm was the one path through this script that left the file at its seed: a
      # caller polls the file and not a terminal, and `web/src/service.ts` reads `running` as "a promotion is under
      # way" — so a promotion whose build could not reach its pinned host would keep its Promote button disabled for
      # ever. The word is `failed`, the phase's own, because the run stopped on a phase that failed; the exit code still
      # says which failure it was (4, the host's — ADR-0111).
      report_end failed "$sentence"
      exit 4
      ;;
    *) failed images "$(said 'image build')" ;;
  esac
  # The child's sentence is the only signal there is: it either names what it built or says `no image needed building`.
  case "$output" in
    *"no image needed building"*) say images ok "$(first_line "$output")" ;;
    *) say images changed "$(first_line "$output")" ;;
  esac
}

# ---- smoke ----------------------------------------------------------------------------------------
#
# The candidate proven while this machine still serves the release it replaces: `scripts/smoke.sh` starts `$bin` as a
# `serve` with its own config, creates a session, launches it and judges the launch line, the terminal's bytes and a
# clean exit, so a candidate that fails it cannot serve anything and a promotion must not switch to it (ADR-0081,
# ADR-0148).
#
# The child's three codes are mapped one to one, because they are three different facts: **0** the candidate passed;
# **1** a measurement failed, which ends the run — nothing was drained, nothing was switched and nothing was written;
# and **2** this machine could not judge it (no daemon, no git, an artifact for another CPU), which is `skipped` with
# the script's own sentence and **the run goes on**. That last arm is the script's `skipped` in its own sense — the
# machine did not measure this — rather than a refusal of a candidate it cannot judge; a run whose smoke line says
# `skipped` has not proven its candidate and the line says so.
#
# **`--root` names a path the daemon can see**: the smoke run's config, its data root and its scratch repository live
# under it, which is why the promotion puts them at `<data>/smoke` and so does this. `--config` is passed only when the
# file is there, the same rule `holosmith()` above states: the script reads one fact from it, `docker_host`.
phase_smoke() {
  local status=0 said
  if [ "$dry_run" = 1 ]; then
    say smoke skipped "a plan runs nothing: $bin is proven by a session, its terminal's bytes and its exit, and a plan starts no container"
    return 0
  fi
  [ -f "$repo_root/scripts/smoke.sh" ] ||
    failed smoke "the candidate's smoke run is scripts/smoke.sh, and $repo_root/scripts/smoke.sh is not there: this run has no way to prove $bin, and a deploy that cannot measure its candidate must not switch to it"
  if [ -f "$config" ]; then
    run "$repo_root/scripts/smoke.sh" --binary "$bin" --root "$data/smoke" --config "$config" || status=$?
  else
    run "$repo_root/scripts/smoke.sh" --binary "$bin" --root "$data/smoke" || status=$?
  fi
  # The child's own sentence, not its first line: the script narrates one line per step (`smoke: binary:`, `smoke:
  # image:`) and ends with `smoke: failed: <sentence>` or `smoke: cannot run: <sentence>`, with the candidate's log
  # under the former.
  said="$(printf '%s\n' "$output" | sed -n -e 's/^smoke: failed: //p' -e 's/^smoke: cannot run: //p' | head -1)"
  [ -n "$said" ] || said="$(last_line "$output")"
  case "$status" in
    0) say smoke ok "the candidate ran a session, its terminal's bytes and its exit, under $data/smoke" ;;
    1) failed smoke "the candidate failed its smoke test, so nothing was drained, nothing was switched and nothing was written: $said" ;;
    2) say smoke skipped "$said" ;;
    *) failed smoke "\`scripts/smoke.sh\` answered $status, which is not one of its three codes: $said" ;;
  esac
}

# ---- drain ----------------------------------------------------------------------------------------
#
# The machine quiet before it is restarted: `holosmith drain` over the local unix socket — refuse new work, wait for the
# sessions whose row says `running`, stop the sessions that are only idle — and then say so. The socket is `<data>/run/drain.sock`,
# the one `serve` binds, and `--admin-dir` is how this run names it: a drain reads no config (`holosmith drain` accepts
# `--config` and has no question for it), because a drain that had to parse the machine's file could not tell an
# operator its socket path when the file is the thing that is broken.
#
# Three endings, and only one of them goes on. `result: drained` is the go-ahead: the machine stays draining until the
# restart below, which is what clears it. `result: expired` is a running row that outlasted `--wait`, and it is a refusal
# **before** anything is written or switched — with the sentence that says the machine keeps refusing new work and a
# restart is what clears it (ADR-0084). A socket that does not answer at all is the drain not happening.
#
# A machine that is **already** draining has two answers and they are `promote::Real`'s: an upgrade refuses, because
# waiting out a drain this run did not start in order to switch under a machine it did not quiet is the opposite of a
# refusal; a rollback **joins** it, because a machine left draining by a promotion that failed after its drain is
# exactly the machine that needs rolling back (ADR-0083 D4).
#
# `--no-drain` is the operator's own decision, and its line says what it cost: the turns running now end where they are.
phase_drain() {
  local status=0 result="" already=0
  if [ "$no_drain" = 1 ]; then
    say drain skipped "--no-drain: the sessions running on this machine were not stopped, and the restart below ends them where they are"
    return 0
  fi
  if [ "$dry_run" = 1 ]; then
    say drain skipped "a plan drains nothing: no running row was waited for and no idle session was stopped"
    return 0
  fi
  holosmith drain --wait "$wait" --admin-dir "$data/run" || status=$?
  result="$(printf '%s\n' "$output" | sed -n 's/^drain: result: //p' | tail -1)"
  case "$output" in
    *"state: already draining"*) already=1 ;;
  esac
  if [ "$status" = 0 ] && [ "$result" = drained ]; then
    if [ "$already" = 1 ] && [ "$mode" = upgrade ]; then
      failed drain "this machine is already draining (the drain answered \`state: already draining\`), so nothing was promoted: that drain is not this run's to wait out, and a drain is cleared by the restart it exists for rather than by finishing — nothing was written and nothing was switched"
    fi
    if [ "$already" = 1 ]; then
      say drain changed "the machine was already draining, and this run joined that drain rather than waiting for a promotion that will not come: \`result: drained\`, so it stays draining until the restart below"
    else
      say drain changed "the machine is quiet: \`result: drained\`, so no session is running and every idle session is stopped — it stays draining until the restart below, which is what clears it"
    fi
    drained=1
    return 0
  fi
  if [ "$result" = expired ]; then
    failed drain "the drain's wait ran out with a session still running, so nothing was written and nothing was switched: this machine keeps refusing new work and \`systemctl --user restart holosmith.service\` is what clears a drain"
  fi
  failed drain "the drain did not happen, so nothing was written and nothing was switched: $(last_line "$output")"
}

# ---- tree -----------------------------------------------------------------------------------------
#
# The install tree: the root, the two directories beside the config when the account has none of them, the data root,
# the secrets, the config, the key store and the unit. Two of those are treated differently on purpose, and the
# difference is the security property of this phase:
#
#   * the **config** is this run's own rendering and is written when the bytes differ;
#   * **keys.toml** holds every stored provider key and is never written over — created when absent, mode-repaired with
#     `chmod`, and its bytes not even read.
#
# The config's directory and the user manager's are the two items that are not under the root, and each is an item only
# while it is absent: they are the operator's own directories, already there on a machine that has a session, and their
# modes are not this run's to change.
phase_tree() {
  local wrote=0 body unit_body config_dir unit_dir unit keys differs

  resolve_half tree
  config_value role tree
  machine_role="$(role_after "$value")"

  if [ "$dry_run" = 0 ]; then
    staging="$root/.deploy-$$"
    install -d -m 0700 -- "$staging" || refuse "$staging cannot be made: the tree cannot be written"
  fi

  # The root and the data root are the list's first two items, and `open_log` already made them at these modes.
  wrote_dir "$root" 0700 && wrote=$((wrote + 1))
  wrote_dir "$data" 0755 && wrote=$((wrote + 1))
  # The secrets at 0700 around the two files, so a pair cannot be read by another account.
  wrote_dir "$data/secrets" 0700 && wrote=$((wrote + 1))

  config_dir="$(dirname -- "$config")"
  if [ "$config_dir" != "$root" ] && [ "${config_dir#"$root"/}" = "$config_dir" ] && [ ! -d "$config_dir" ]; then
    detail "install -d -m 0755 $config_dir"
    if [ "$dry_run" = 0 ]; then
      install -d -m 0755 -- "$config_dir" || refuse "$config_dir cannot be made"
    fi
    wrote=$((wrote + 1))
  fi
  unit_dir="$config_dir/systemd/user"
  if [ ! -d "$unit_dir" ]; then
    detail "install -d -m 0755 $unit_dir"
    if [ "$dry_run" = 0 ]; then
      install -d -m 0755 -- "$unit_dir" || refuse "$unit_dir cannot be made"
    fi
    wrote=$((wrote + 1))
  fi

  # The config: the machine's own resolved config with its two roots under `--root` and the role this run leaves, which
  # is `render`'s output byte for byte — `config show` *is* `render`, so the file the deploy writes and the file this
  # phase writes are one rendering with three lines changed. A machine with no config file gets
  # `scripts/deploy/config.toml.in`, and what it produced is checked against `config show` below.
  body="$(config_body "$machine_role")" ||
    failed tree "the config could not be rendered: the child that refused is in the log, and a config this run wrote and could not check is a step that failed rather than one that changed something"
  differs=0
  if cfg_differs "$body" "$config"; then
    differs=1
  fi
  # **The bytes this phase is about to replace**, kept before it writes and only when it writes both something — the file
  # is `config show`'s rendering of *this* binary's key table, and a release that has added or removed a key refuses the
  # other release's spelling of it. The copy is what `restore_config` puts back when the run ends with `current` still
  # naming the release it found, so a switch back restarts that release on the file it was serving (ADR-0184).
  if [ "$differs" = 1 ] && [ "$dry_run" = 0 ] && [ -f "$config" ]; then
    install -m 0600 -- "$config" "$staging/config.toml.before" ||
      refuse "$config cannot be copied into $staging: the switch back restarts the release this file was serving on, and a run that could not keep those bytes would hand that release a file written by another one"
    config_before=saved
  fi
  if [ "$differs" = 1 ]; then
    wrote=$((wrote + 1))
    detail "install -m 0644 <staged> $config"
    if [ "$dry_run" = 0 ]; then
      printf '%s\n' "$body" >"$staging/config.toml"
      install -m 0644 -- "$staging/config.toml" "$config" ||
        refuse "$config cannot be written: it is the file \`serve\` reads, and an empty one would be worse than a failure"
    fi
  fi

  # The key store: created when it is absent and never written over. A wrong mode is repaired with `chmod`, because
  # `install` would truncate every provider key the machine holds.
  keys="$data/secrets/keys.toml"
  if [ ! -e "$keys" ]; then
    wrote=$((wrote + 1))
    detail "install -m 0600 <staged> $keys"
    if [ "$dry_run" = 0 ]; then
      printf '[providers]\n[sessions]\n' >"$staging/keys.toml"
      install -m 0600 -- "$staging/keys.toml" "$keys" || refuse "$keys cannot be created"
    fi
  elif [ "$(stat -c '%a' -- "$keys")" != 600 ]; then
    wrote=$((wrote + 1))
    detail "chmod 0600 $keys"
    if [ "$dry_run" = 0 ]; then
      chmod 0600 -- "$keys" || refuse "$keys cannot be made 0600"
    fi
  fi

  # The unit: the user manager's file, rendered from three facts — where the binary is, the role the machine will hold
  # and the config's path. `ExecStart` names the release tree's binary through `current`, which is what makes the path
  # this run was started from stop mattering and what a later switch is read through.
  unit="$unit_dir/holosmith.service"
  unit_body="$(unit_text)"
  if cfg_differs "$unit_body" "$unit"; then
    wrote=$((wrote + 1))
    unit_changed=1
    detail "install -m 0644 <staged> $unit"
    if [ "$dry_run" = 0 ]; then
      printf '%s\n' "$unit_body" >"$staging/holosmith.service"
      install -m 0644 -- "$staging/holosmith.service" "$unit" || refuse "$unit cannot be written"
    fi
  fi

  if [ "$dry_run" = 1 ]; then
    if [ "$wrote" = 0 ]; then
      say tree ok "a plan: $root already holds every one of the tree's items"
    else
      say tree changed "a plan: $wrote writes under $root and beside the config"
    fi
    return 0
  fi

  # The bytes on disk against the binary's own reading of them. `config show` resolves the file it is given, so a
  # template — or a `sed` — that drifted from the key table is caught here, at the one install that used it, rather
  # than by the `serve` that would read it later.
  holosmith config show || failed tree "$(first_line "$output")"
  if [ "$(printf '%s\n' "$output" | tail -n +3)" != "$(cat -- "$config")" ]; then
    failed tree "$config is not the config this binary renders from it: the template this run installed it from has drifted from the key table"
  fi

  if [ "$wrote" = 0 ]; then
    say tree ok "$root holds the data root, the secrets and the keys with their modes, and the config is $config"
  else
    say tree changed "$wrote writes: $root, $config and the unit beside it"
  fi
}

# wrote_dir <path> <mode>: `install -d -m` a directory that is absent or has the wrong mode, and answer 0 when that
# wrote something. A directory that is already right is not touched — that is the read, and the reason a re-run is free.
wrote_dir() {
  local path="$1" mode="$2" found
  if [ -d "$path" ]; then
    found="$(stat -c '%a' -- "$path")"
    # `stat` prints a mode the way `chmod` takes one, without the leading zero (`700`), while the modes here are spelled
    # the way `install -m` wants them (`0700`): the two are compared as numbers, because compared as strings they are
    # never equal and every re-run would rewrite the three directories it already wrote.
    if [ "$((10#$found))" = "$((10#$mode))" ]; then
      return 1
    fi
  fi
  detail "install -d -m $mode $path"
  if [ "$dry_run" = 0 ]; then
    install -d -m "$mode" -- "$path" || refuse "$path cannot be made $mode"
  fi
  return 0
}

# cfg_differs <body> <path>: whether the file at `path` holds something other than `body` (or is not there). `cmp` on
# stdin, so the comparison is bytes and never a copy that could be mistaken for the file.
cfg_differs() {
  if [ ! -f "$2" ]; then
    return 0
  fi
  if printf '%s\n' "$1" | cmp -s - "$2"; then
    return 1
  fi
  return 0
}

# The config this run installs, on stdout: the machine's resolved config with three lines changed.
#
# `config show` prints the resolved config in `render`'s own bytes, so the file a deploy writes and the file this phase
# writes are one rendering. A machine with no config file has nothing to resolve, so the template is the whole of it —
# and the four values it cannot know are the ones this run decided: the role the machine ends with, the two roots under
# `--root`, and the base image tag, which carries this binary's version.
config_body() {
  local machine_role_wanted="$1" body base
  if [ -f "$config" ]; then
    holosmith config show || return 1
    body="$(printf '%s\n' "$output" | tail -n +3)"
  else
    config_value base_image tree
    base="$value"
    body="$(sed -e "s|@ROLE@|$machine_role_wanted|g" \
      -e "s|@DATA_ROOT@|$data|g" \
      -e "s|@PROJECTS_ROOT@|$root/projects|g" \
      -e "s|@BASE_IMAGE@|$base|g" \
      "$repo_root/scripts/deploy/config.toml.in")"
  fi
  printf '%s\n' "$body" | sed -e "s|^role = .*|role = \"$machine_role_wanted\"|" \
    -e "s|^data_root = .*|data_root = \"$data\"|" \
    -e "s|^projects_root = .*|projects_root = \"$root/projects\"|"
}

# The unit, rendered from `scripts/deploy/holosmith.service.in`, on stdout.
#
# `ExecStart` names `<root>/current/holosmith`, the release tree's own binary, and never the file this run was started
# from: systemd re-resolves `current` at every restart, so a switch is what a restart picks up.
unit_text() {
  sed -e "s|@ROLE@|$machine_role|g" \
    -e "s|@EXEC@|$root/current/holosmith|g" \
    -e "s|@CONFIG@|$config|g" \
    "$repo_root/scripts/deploy/holosmith.service.in"
}

# ---- release --------------------------------------------------------------------------------------
#
# `releases/<tag>/`, the two files a build leaves side by side: the binary and its digest. The tag is the binary's own
# `git_tag`, so a release directory cannot be named after a different build than the one inside it — and a directory
# that already holds a *different* binary for this tag is refused rather than overwritten, because one tag holding two
# binaries is the ambiguity a rollback cannot resolve (`release::placement`'s rule, and the sentence is `deploy.rs`'s
# `own_copy`/`unplaced` one).
#
# A **rollback** writes no release: the directory it switches to is one the tree already holds, so this phase is the
# measurement of that directory instead — its binary against the digest beside it, which is the file `sha256sum -c`
# reads. A release whose bytes changed under its own digest is refused before anything is drained, because the machine
# would otherwise start bytes nothing ever promoted.
phase_release() {
  local tag digest dir

  if [ "$mode" = rollback ]; then
    tag="$back_tag"
    release_tag="$tag"
    dir="$root/releases/$tag"
    if [ -f "$dir/holosmith.sha256" ]; then
      if ! (cd -- "$dir" && sha256sum -c holosmith.sha256 >/dev/null 2>&1); then
        refuse "$dir/holosmith is not the binary $dir/holosmith.sha256 names: a rollback switches \`current\` to a release this machine would then start, so a directory whose bytes changed under its own digest is refused rather than run. Nothing was drained and nothing was switched"
      fi
      say release ok "releases/$tag/holosmith checks against its own holosmith.sha256, and a rollback writes no release"
    else
      say release ok "releases/$tag/holosmith is the release this run switches to, and a rollback writes none: the directory holds no holosmith.sha256 to check it against"
    fi
    return 0
  fi

  version_value git_tag
  tag="$value"
  [ -n "$tag" ] || failed release "the artifact at $bin answered no \`git_tag\` line"
  case "$tag" in
    . | .. | -*) failed release "the artifact reports the git tag '$tag', which cannot name a release directory: a release is releases/<tag>/ and the tag has to be one path segment that is not '-', '.' or '..'" ;;
    *[!A-Za-z0-9._+-]*) failed release "the artifact reports the git tag '$tag', and a release directory's name has to be one path segment of letters, digits, '.', '-', '_' and '+'" ;;
  esac
  release_tag="$tag"
  digest="$(sha256sum -- "$bin" | cut -d' ' -f1)"
  [ -n "$digest" ] || failed release "$bin could not be hashed, so the release has no digest to name it"
  # The report's artifact: the binary this run hands the machine and the digest beside it — `pass::ArtifactReport`, whose
  # path was the gate's own output because a gate's build wrote it. Here it is the artifact this run installs, which is
  # the same file whenever the gate and this script are the same tree.
  report_artifact=1
  report_artifact_path="$bin"
  report_artifact_digest="$digest"
  dir="$root/releases/$tag"

  if [ -f "$dir/holosmith" ]; then
    if ! cmp -s -- "$bin" "$dir/holosmith"; then
      failed release "$dir/holosmith already holds a different binary for $tag, and nothing was replaced: one release directory holding two binaries is the ambiguity a rollback cannot resolve — build the binary under its own tag, or move that directory away"
    fi
    # The digest is the file `sha256sum -c` reads, so a directory that lost one gets it back.
    write_digest "$dir" "$digest"
    say release ok "releases/$tag/holosmith already holds these bytes"
    return 0
  fi

  detail "install -m 0755 $bin $dir/holosmith.pending; mv into place; $dir/holosmith.sha256"
  if [ "$dry_run" = 1 ]; then
    say release changed "a plan: releases/$tag/holosmith, from this artifact (sha256 ${digest:0:12})"
    return 0
  fi
  install -d -m 0755 -- "$dir" || refuse "$dir cannot be made"
  install -m 0755 -- "$bin" "$dir/holosmith.pending" || refuse "$dir/holosmith.pending cannot be written"
  mv -f -- "$dir/holosmith.pending" "$dir/holosmith" || refuse "$dir/holosmith cannot be renamed into place"
  write_digest "$dir" "$digest"
  say release changed "releases/$tag/holosmith, from this artifact (sha256 ${digest:0:12})"
}

# The digest file in `sha256sum`'s own format, written only when it differs.
write_digest() {
  local dir="$1" digest="$2" wanted
  wanted="$(printf '%s  holosmith' "$digest")"
  if [ -f "$dir/holosmith.sha256" ] && [ "$(cat -- "$dir/holosmith.sha256")" = "$wanted" ]; then
    return 0
  fi
  if [ "$dry_run" = 1 ]; then
    return 0
  fi
  printf '%s\n' "$wanted" >"$staging/holosmith.sha256"
  install -m 0644 -- "$staging/holosmith.sha256" "$dir/holosmith.sha256" ||
    refuse "$dir/holosmith.sha256 cannot be written"
}

# ---- switch ---------------------------------------------------------------------------------------
#
# `current` is a **relative** symlink to `releases/<tag>`, created beside the link and renamed onto it: `rename(2)`
# replaces the old link in one step, so a reader sees either the old target or the new one and never a moment with no
# `current` at all. The tag is the one the release phase decided: the artifact's own `git_tag` for an install or an
# upgrade, and the release the tree already holds for a rollback.
#
# **The link this run found is kept, verbatim**, and its tag beside it: the failure path below puts exactly that target
# back after a candidate that never answered, and a rollback's `--to` is judged against the tag. Verbatim because an
# operator's link is theirs — replacing an absolute target with a relative one would be a change nobody asked for. It was
# read before the run's first phase (`previous_link`), so this phase reads the variable rather than the link again: no
# phase moves `current` but this one and the switch back, and both of those are below it.
phase_switch() {
  local link
  [ -n "$release_tag" ] || failed switch "the release phase named no tag, so there is nothing to point \`current\` at: a switch is one release directory's name, read from the release this run wrote"
  link="$previous_link"
  previous_tag="$(link_tag "$link")"
  if [ "$link" = "releases/$release_tag" ]; then
    say switch ok "current -> releases/$release_tag"
    return 0
  fi
  detail "ln -s releases/$release_tag <staged>; mv -T <staged> $root/current"
  if [ "$dry_run" = 1 ]; then
    say switch changed "a plan: current -> releases/$release_tag"
    return 0
  fi
  point_current "releases/$release_tag" ||
    refuse "$root/current cannot be replaced by a link to releases/$release_tag: the switch is a rename, so a failure here leaves the previous release live"
  say switch changed "current -> releases/$release_tag"
}

# point_current <target>: `current` to `target`, atomically — a symlink staged beside it and one `mv -T` onto it. The
# switch is this function with a relative `releases/<tag>`, and the switch back after a health poll that ran out is the
# same one rename with the target that was read before it (`release::restore`). Answers 1 and leaves the old link in
# place when either step fails.
point_current() {
  local target="$1" staged
  staged="$root/current.$$.tmp"
  rm -f -- "$staged"
  ln -s -- "$target" "$staged" || return 1
  if ! mv -T -- "$staged" "$root/current"; then
    rm -f -- "$staged"
    return 1
  fi
  return 0
}

# ---- restart --------------------------------------------------------------------------------------
#
# `systemctl --user restart holosmith.service`, and nothing else. The unit is the operator's own file in their account's
# manager's directory: an earlier **install** enabled it and wrote it, an upgrade never writes `/etc/systemd` or any
# unit at all, and the manager re-resolves the unit's `ExecStart` — which names `current/holosmith` — so the switch
# above is what this restart picks up.
#
# `daemon-reload` runs **only when the tree phase wrote the unit**, which on a machine this product installed is never:
# a manager that has not reloaded keeps starting the `ExecStart` it read before, and a poll cannot tell those two
# apart, because every build of this program reports the same version.
#
# **The clock is read before the restart is asked for** and is what the health phase hands its poll: "a process younger
# than this second" is the only answer that is about the new release (`health::fresh`), because the version alone is
# also true of the process this restart replaced.
#
# A tree whose unit is not the one this account's manager loads is told so and not commanded, the rule `enable`
# applies and for the same reason (ADR-0091 D4): `systemctl --user` resolves the *name*, so commanding it would
# command the service the account actually has.
phase_restart() {
  local unit manager
  unit="$(unit_path)"
  manager="$(manager_unit)"
  if [ "$unit" != "$manager" ]; then
    say restart skipped "$unit is this tree's unit and not the one this account's manager loads ($manager): this run does not command a service it was not asked about, and nothing was restarted; still yours to run: systemctl --user restart holosmith.service"
    return 0
  fi
  startable=1
  if [ "$dry_run" = 1 ]; then
    say restart skipped "a plan restarts nothing: systemctl --user restart holosmith.service is the one command it would run"
    return 0
  fi
  if [ "$unit_changed" = 1 ]; then
    run systemctl --user daemon-reload || failed restart "$(first_line "$output")"
  fi
  since="$(date +%s)"
  run systemctl --user restart holosmith.service ||
    failed restart "$(first_line "$output") — the manager was asked to restart holosmith.service and answered that, so the release \`current\` names is not running; \`journalctl --user -u holosmith.service\` says what the unit printed"
  # The restart is what clears a drain (ADR-0084), so from here the machine is serving again rather than draining — and
  # a refusal after this line must not tell an operator to restart a machine that just restarted.
  drained=0
  say restart changed "\`systemctl --user restart holosmith.service\` ran: the manager has started releases/$release_tag through \`current\`, and the poll below is what says it answers"
}

# ---- enable ---------------------------------------------------------------------------------------
#
# The unit is the operator's own file, in the directory their account's manager reads, so the two commands are the
# account's own and need no privilege: `--user daemon-reload` makes the manager notice the file and `--user enable
# --now` starts it now and at every login.
#
# **A tree whose unit is not that manager's is told so and not commanded.** `systemctl --user` resolves the *name*, so
# commanding `holosmith.service` from a tree under `target/` would command the service the account actually has — one
# this run was never asked about (ADR-0091 D4). Such a tree is installed and not started, and the two commands are
# printed for the operator.
phase_enable() {
  local unit manager enabled active
  unit="$(unit_path)"
  manager="$(manager_unit)"
  if [ "$unit" != "$manager" ]; then
    say enable skipped "$unit is this tree's unit and not the one this account's manager loads ($manager): \`systemctl --user\` resolves the name holosmith.service in that manager's search path, and this run does not command a service it was not asked about; still yours to run: systemctl --user daemon-reload; systemctl --user enable --now holosmith.service"
    return 0
  fi
  startable=1
  # The read, then the apply only when it is needed: `is-enabled` says the unit comes back at the next boot and
  # `is-active` whether it is running now. A unit whose bytes this run wrote needs `daemon-reload` whatever the manager
  # says, which is why that fact comes first.
  run systemctl --user is-enabled holosmith.service || true
  enabled="$output"
  run systemctl --user is-active holosmith.service || true
  active="$output"
  if [ "$enabled" = enabled ] && [ "$active" = active ] && [ "$unit_changed" = 0 ]; then
    say enable ok "\`systemctl --user is-enabled\` answers enabled and \`is-active\` answers active, so holosmith.service starts at boot and is running"
    return 0
  fi
  if [ "$dry_run" = 1 ]; then
    say enable changed "a plan: systemctl --user daemon-reload; systemctl --user enable --now holosmith.service"
    return 0
  fi
  # The instant the start is asked for, which is what the health phase's poll is compared against: every build of this
  # program reports the same version, so the version alone would be satisfied by the process the start replaced.
  since="$(date +%s)"
  run systemctl --user daemon-reload || failed enable "$(first_line "$output")"
  run systemctl --user enable --now holosmith.service || failed enable "$(first_line "$output")"
  # **The exit status of `enable --now` is not the fact.** systemd reports the enable's success and exits 0 even when
  # the start it bundled failed, so the manager's own answer after the two commands is what this line reads.
  run systemctl --user is-active holosmith.service || true
  if [ "$output" != active ]; then
    failed enable "\`systemctl --user daemon-reload\` and \`systemctl --user enable --now holosmith.service\` ran, and the manager then answered '$(first_line "$output")' when asked whether the unit is running: \`enable --now\` exits 0 even when the start it bundles fails, so the manager's answer is the fact — \`journalctl --user -u holosmith.service\` names why"
  fi
  say enable changed "systemctl --user daemon-reload and enable --now ran: the manager has loaded the unit this run wrote and started it"
}

# `<config dir>/systemd/user/holosmith.service`: the unit this run writes, in the directory systemd's **user** manager
# reads. The config's directory, because the unit names the config's path and the two are one deliverable.
unit_path() {
  printf '%s/systemd/user/holosmith.service\n' "$(dirname -- "$config")"
}

# The unit this account's own manager resolves — a name in its search path, and nothing a flag can move.
manager_unit() {
  printf '%s/.config/systemd/user/holosmith.service\n' "$(account_home)"
}

# ---- linger ---------------------------------------------------------------------------------------
#
# The flag that makes the unit start at boot rather than only while a session is open. Setting it is the account's own
# and needs no privilege where policy allows it; where it does not, the answer is one command and the machine works
# either way — so a refusal here is `skipped` with the command, never a failed run.
phase_linger() {
  local name
  if [ "$(unit_path)" != "$(manager_unit)" ]; then
    say linger skipped "this tree's unit is not the one this account's manager loads, so there is no boot service to make of it; still yours to run: sudo loginctl enable-linger \$USER"
    return 0
  fi
  startable=1
  name="$(id -un)"
  run loginctl show-user "$name" --property=Linger --value || true
  if [ "$output" = yes ]; then
    say linger ok "\`loginctl show-user --property=Linger\` answers yes, so the daemon starts at boot and not only while a session is open"
    return 0
  fi
  if [ "$dry_run" = 1 ]; then
    say linger changed "a plan: loginctl enable-linger"
    return 0
  fi
  if run loginctl enable-linger; then
    say linger changed "loginctl enable-linger ran: the daemon starts at boot and not only while a session is open"
  else
    say linger skipped "this account's linger is off and \`loginctl enable-linger\` was refused ($(first_line "$output")), so the daemon serves only while a session is open; still yours to run: sudo loginctl enable-linger \$USER"
  fi
}

# ---- health ---------------------------------------------------------------------------------------
#
# `status --wait --since` is the poll: a process that started after the instant the start was asked for, answering
# `/api/health` with this release's version. `--since 0` is the case where this run started nothing because the manager
# was already running the unit — then any process of this version answering is the whole fact, and the epoch says so
# rather than pretending a restart happened.
#
# **A repair runs exactly that epoch poll, and only that one.** Its promise is that it writes nothing and restarts
# nothing, so "this machine is serving these bytes" is a measurement rather than something the run causes: any process
# of this version answering is the fact, and a machine whose unit is stopped is told so (exit 1) instead of being
# restarted by a mode that promised not to.
#
# **A restarted release gets twenty seconds, not `--wait`**: that is the window `holosmith upgrade` gives a release it
# has just restarted (`promote::WINDOW`), and it is the same number here rather than a second policy. A boot is
# different — an install's or a repair's process has a database to open and a disk to measure — and there `--wait` is
# the bound.
#
# # The one guess back
#
# A poll that runs out on an **upgrade** puts `current` back where it was: the link target read before the switch,
# moved back with `mv -T`, restarted, and polled once more — one rename, never an unlink and never a second guess. The
# run then ends saying which phase failed and where its log is, because a switch back is the one thing an operator
# cannot reconstruct from what is on screen.
#
# A **rollback** does not switch at all when its own poll fails: it *is* the way back, so the loud sentence names what
# is live now, the journal that says why the unit did not come up, and `--to` the release this rollback came from —
# which goes forward again (ADR-0083).
phase_health() {
  local window said
  if [ "$dry_run" = 1 ]; then
    say health skipped "a plan starts nothing, so there is no process to wait for"
    return 0
  fi
  if [ "$mode" = repair ]; then
    holosmith status --wait "$wait" --since 0 || failed health "$(first_line "$output")"
    live_ok=1
    say health ok "$(first_line "$output")"
    return 0
  fi
  if [ "$startable" = 0 ]; then
    say health skipped "nothing was started: this tree's unit is not the one this account's manager loads, so there is no new process to wait for"
    return 0
  fi
  window="$restart_window"
  if [ "$mode" = install ]; then
    window="$wait"
  fi
  if holosmith status --wait "$window" --since "$since"; then
    live_ok=1
    say health ok "$(first_line "$output")"
    return 0
  fi
  said="$(first_line "$output")"
  if [ "$mode" = rollback ]; then
    rollback_not_live "$said"
  fi
  upgrade_switch_back "$said"
}

# The upgrade's failure ending: `current` back to the link read before the switch, the config file back to the bytes
# the tree phase found, the manager restarted, one more poll.
#
# The switch back is `release::restore`'s — the captured target, verbatim, staged beside the link and renamed onto it —
# so a machine whose candidate never answered ends where it started, and a link an operator wrote by hand is put back
# byte for byte. **The config file goes back with it** (`restore_config`, ADR-0184): the tree phase wrote this binary's
# key table over the machine's file, and the release being restarted here may not know that table, so it is handed the
# file it was serving rather than one a newer release rendered. Nothing here is a second guess: after this poll the run
# ends wherever the tree is.
upgrade_switch_back() {
  local said="$1" restart_said="" answered=0 second sentence
  if [ -z "$previous_link" ]; then
    failed health "no process of the new release answered /api/health within $restart_window ($said), and \`current\` named no release before this switch, so there is nothing to put back: this machine needs somebody, and the log is $log"
  fi
  if ! point_current "$previous_link"; then
    failed health "no process of the new release answered /api/health within $restart_window ($said), and \`current\` could not be put back to $previous_link: this machine names the release that did not answer, and the log is $log"
  fi
  restore_config
  since="$(date +%s)"
  if run systemctl --user restart holosmith.service; then
    drained=0
  else
    restart_said="$(first_line "$output")"
  fi
  if holosmith status --wait "$restart_window" --since "$since"; then
    answered=1
    second="$(first_line "$output")"
  fi
  if [ "$answered" = 1 ]; then
    sentence="no process of the new release answered /api/health within $restart_window ($said), so \`current\` was put back to $previous_link and the manager restarted it: $second — the candidate is not live, and nothing was guessed a second time$(config_clause)"
  elif [ -n "$restart_said" ]; then
    sentence="no process of the new release answered /api/health within $restart_window ($said), \`current\` was put back to $previous_link and the restart itself was refused ($restart_said): nothing is confirmed live, \`systemctl --user status holosmith.service\` says what the user manager makes of the unit and \`journalctl --user -u holosmith.service\` says what it printed$(draining_clause)$(config_clause)"
  else
    sentence="no process of the new release answered /api/health within $restart_window ($said), and neither did $previous_link after \`current\` was put back to it and the manager restarted it: nothing is confirmed live, \`systemctl --user status holosmith.service\` says what the user manager makes of the unit and \`journalctl --user -u holosmith.service\` says what it printed$(config_clause)"
  fi
  # The ending is a phase line **and** the report's, through the same sentence: this path leaves the shell with its own
  # `exit` rather than through `failed`, and a report left at the seed would tell a caller polling `--report` that the
  # run is still under way — forever, on the one path an operator most needs the record of.
  say health failed "$sentence"
  report_end failed "$sentence"
  verdict
  exit 1
}

# The rollback's failure ending: loud, with the next step named, and nothing switched a second time.
rollback_not_live() {
  local said="$1" was="" sentence
  was="${previous_tag:+ --to $previous_tag}"
  sentence="releases/$release_tag did not answer /api/health as a process younger than the restart ($said), so this rollback is not confirmed live and \`current\` still names it — \`systemctl --user status holosmith.service\` says what the user manager makes of the unit and \`journalctl --user -u holosmith.service\` says what it printed; \`scripts/deploy.sh --rollback$was\` switches back to the release that was live before this rollback. The database was not restored: the migration rule (expand/contract) is what makes switching \`current\` safe, and a release older than the database refuses it in its own \`doctor --quick\`."
  # The report's ending as well as the line, for the reason `upgrade_switch_back` gives: this path exits on its own.
  say health failed "$sentence"
  report_end failed "$sentence"
  verdict
  exit 1
}

# The run's last line when a failure belongs to a switch: which phase failed and where the log is, on one line an
# operator can copy out of a terminal. It is not a phase line — the phase has already said its word — so it is printed
# here rather than through `say`, and it is printed under `--quiet` too, because a failure always is.
verdict() {
  local line="deploy: failed: health — log: $log"
  log_line "$line"
  printf '%s\n' "$line"
}

# ---- prune ----------------------------------------------------------------------------------------
#
# `keep_releases` newest, and **always** the live release and the one behind it: the two a rollback needs, which is the
# property the layout exists for (`release::prune`). So the room a prune fills is `keep_releases` minus those two, and a
# count below two — which the config refuses anyway — still keeps both rather than deleting the machine's way back.
#
# It runs **only after the release answered**: a tree nobody has measured is what an operator reads while diagnosing it,
# and the rollback target is in it. A directory the matcher does not recognise — a name that is not one path segment,
# or no `holosmith` inside — is never counted and never touched. A directory it cannot delete is one release too many,
# a fact to print, never a reason to call a serving machine failed.
phase_prune() {
  local keep room held order tag behind="" removed="" n=0 reserved=0 protected
  if [ "$dry_run" = 1 ]; then
    say prune skipped "a plan removes nothing: the releases this tree would keep are a report to print, and a plan is one"
    return 0
  fi
  if [ "$live_ok" != 1 ]; then
    say prune skipped "nothing was pruned: this run did not confirm the release live, and the tree a machine keeps while somebody diagnoses it is not this phase's to delete"
    return 0
  fi
  config_value keep_releases prune
  keep="$value"
  case "$keep" in
    '' | *[!0-9]*) failed prune "the config's keep_releases is '$keep', which is not a count: nothing was pruned" ;;
  esac
  order="$(release_order)"
  held="$(printf '%s\n' "$order" | awk 'NF { n++ } END { print n + 0 }')"
  behind="$(older_than "$release_tag" "$order")"
  # The room is `keep_releases` minus the protected two **that this tree actually holds** — `release::prune`'s own
  # arithmetic, so a tree whose live release is the only one it has still keeps what it has instead of counting a
  # release that is not there.
  for protected in "$release_tag" "$behind"; do
    [ -n "$protected" ] || continue
    if grep -qx -- "$protected" <<<"$order"; then
      reserved=$((reserved + 1))
    fi
  done
  room=$((keep - reserved))
  if [ "$room" -lt 0 ]; then
    room=0
  fi
  while IFS= read -r tag; do
    [ -n "$tag" ] || continue
    if [ "$tag" = "$release_tag" ] || [ "$tag" = "$behind" ]; then
      continue
    fi
    if [ "$room" -gt 0 ]; then
      room=$((room - 1))
      continue
    fi
    if ! rm -rf -- "$root/releases/$tag"; then
      say prune skipped "releases/$tag could not be removed, so it is still there with the releases behind it: a prune stops at the first directory it cannot delete, keeps the live release and the one behind it either way, and this machine is live"
      return 0
    fi
    removed="${removed:+$removed, }releases/$tag"
    n=$((n + 1))
  done <<<"$order"
  if [ "$n" = 0 ]; then
    say prune ok "kept $held of $held releases (keep_releases = $keep, always including the live release and the one behind it): there was nothing else to remove"
  else
    say prune changed "kept $((held - n)) of $held releases (keep_releases = $keep, always including the live release and the one behind it); removed: $removed"
  fi
}

# ---- full -----------------------------------------------------------------------------------------
#
# `doctor --full` is the machine after a start: the network self-test, the proxies, the agent image's pi version, the
# stored tool key and whether this machine's Linear configuration has a key to spend, which `--quick` deliberately does
# not ask. It comes after the health phase because that is the machine it describes — one that is serving, not one that is
# about to.
#
# **Two failures are remarks and not this phase's**, and both are credentials rather than machine fitness: the stored
# tool key (`tool-key`, a workspace's), and a `[linear] mcp` mode with no key stored (`linear`, an operator's). Either of
# them would end a machine that serves fine at run 1: `doctor` exits 1 for every `fail:` finding alike, while neither is
# something `serve` refuses over, `holosmith key set <tool>` is the fix for both, and an operator who has to re-deploy a
# machine whose workspace revoked a key must be able to. So the finding's own sentence goes on the green line as a
# remark, named for the check it came from, and every other failure still stops the run. The exemption was
# `deploy::blocking`'s and `stored_key_remark`'s in the verb this script replaced (ADR-0101 D2, ADR-0157), and
# `docs/keys.md` states it; a phase that reads `doctor`'s exit code as the verdict loses it.
#
# The list is one variable because the filter and the remark have to name the same findings: a second spelling of it
# would leave a line that is exempt and still blocking, or a remark about a finding the run already refused.
exempt_findings="tool-key linear"
phase_full() {
  local status=0 tally blocking remark
  if [ "$dry_run" = 1 ]; then
    say full skipped "a plan starts nothing, so there is no serving machine for \`doctor --full\` to measure"
    return 0
  fi
  holosmith doctor --full --root "$root" || status=$?
  # The first failure that is this phase's, as its sentence. `awk` rather than a `sed`-then-`grep` pipeline because
  # `set -o pipefail` reads a `grep` that matched nothing as the pipeline's own failure, and one program because the
  # exempt names are a list rather than a name.
  blocking="$(printf '%s\n' "$output" |
    awk -F': fail: ' -v exempt="$exempt_findings" '
      BEGIN { n = split(exempt, names, " "); for (i = 1; i <= n; i++) skip[names[i]] = 1 }
      /^[a-z-]+: fail: / && !($1 in skip) { print $2; exit }')"
  if [ -n "$blocking" ]; then
    failed full "$blocking"
  fi
  # Non-zero with no finding to explain it is not a report at all: a config file with a problem in it, or a program that
  # would not run. That is still this phase's failure, and its sentence is the child's first line.
  if [ "$status" != 0 ] &&
    ! printf '%s\n' "$output" | awk '/^[a-z-]+: fail: / { found = 1 } END { exit found ? 0 : 1 }'; then
    failed full "$(first_fail "$output")"
  fi
  tally="$(printf '%s\n' "$output" | sed -n 's/^doctor: \([0-9][0-9]* findings: .*\)$/\1/p' | tail -1)"
  # The first exempt failure **with its own name**: the two are two different credentials — a stored key a workspace
  # refused, and a configuration with no key at all — and a green line saying "a stored key" over the second would name a
  # value this machine never held.
  remark="$(printf '%s\n' "$output" |
    awk -F': fail: ' -v exempt="$exempt_findings" '
      BEGIN { n = split(exempt, names, " "); for (i = 1; i <= n; i++) skip[names[i]] = 1 }
      /^[a-z-]+: fail: / && ($1 in skip) { print $1 ": " $2; exit }')"
  if [ -n "$remark" ]; then
    say full ok "$tally; $remark — a credential is a workspace's or an operator's to fix and not this machine's fitness, so neither this run nor \`serve\` refuses over it"
  else
    say full ok "$tally"
  fi
}

# ---- the run --------------------------------------------------------------------------------------
#
# The phases are the **mode's**, and the four lists are the contract the gate reads back line by line. A repair is the
# three phases that measure a machine already holding these bytes — the build (an operator repairing a tree they have
# just pulled), the preflight and the health — and not one of the six that write, switch, enable or restart. An upgrade
# adds what a machine that is *serving* needs before and after the switch: the candidate proven and drained for, the
# restart, and the prune of the releases it no longer needs. A rollback is the upgrade's list without the build and the
# tree and the prune: it installs nothing, writes no release and deletes none.
#
# `--with-gate` leads, before any mode's own list: nothing about the machine is asked until the candidate tree has proven
# itself, and a gate that does not verify ends the run here (ADR-0110 D2).
#
# **The build then runs once, outside the lists, and the mode is read again from what it wrote.** `build` is the first
# phase of every mode but the rollback, so hoisting it here keeps every list's words in the order the header's table
# gives them, and the second reading is what makes a run that builds honest about which of the three it is: `$bin` was
# `dist/`'s *previous* build until this phase wrote it, and a tree pulled since the last deploy would otherwise read as a
# repair of bytes the machine does not run. A reading that changes the answer says so on its own line, because which of
# the four this run is, is the first question an operator has.
if [ "$with_gate" = 1 ]; then
  phase_gate
fi
if [ "$mode" != rollback ]; then
  phase_build
fi
if [ "$builds" = 1 ]; then
  mode_before_build="$mode"
  decide_mode
  if [ "$mode" != "$mode_before_build" ]; then
    if [ "$mode" = repair ]; then
      note "deploy: mode: $mode (the artifact this run built is the bytes \`current\` resolves to, so it measures the tree it found rather than promoting anything)"
    else
      note "deploy: mode: $mode (the artifact this run built is not the bytes \`current\` resolves to, so it promotes rather than repairing the tree it found: \`dist/\` held a previous build's bytes when the run classified itself)"
    fi
  fi
fi
case "$mode" in
  repair)
    phase_preflight
    phase_health
    ;;
  upgrade)
    phase_preflight
    phase_images
    phase_smoke
    phase_drain
    phase_tree
    phase_release
    phase_switch
    phase_restart
    phase_health
    phase_prune
    ;;
  rollback)
    phase_preflight
    phase_images
    phase_smoke
    phase_drain
    phase_release
    phase_switch
    phase_restart
    phase_health
    ;;
  install)
    phase_preflight
    phase_images
    phase_tree
    phase_release
    phase_switch
    phase_enable
    phase_linger
    phase_health
    phase_full
    ;;
esac

# The run's last word. `live` is the ticket's word for exit 0 and says the one thing an operator wants next: where the
# machine answers. It is printed when a process of these bytes **answered** — the health phase set `live_ok` — which is
# why a repair says it too: its epoch poll just measured exactly that. A tree whose unit the manager does not load is
# installed or switched and not started, and its own lines already carry the command that finishes it.
#
# The report's ending is `live` for both: `pass::Report` has one word for a run that succeeded, and the run's own last
# line is what tells a machine that answered from one that was only installed — `live_ok` is this script's fact and not
# `pass::State`'s, so a state invented here would be a fifth word the app does not know. A report that wrote nothing
# would be worse: a polling caller would read `running` for a run that had ended.
if [ "$dry_run" = 1 ]; then
  note "deploy: plan: nothing was written"
elif [ "$live_ok" = 1 ]; then
  config_value control_origin finish
  note "deploy: live: $value"
  report_end live
else
  note "deploy: installed: $root"
  report_end live
fi
