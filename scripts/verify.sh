#!/usr/bin/env bash
# The one command that proves this tree builds, that its code passes, and that the shipped stack serves.
#
# Usage: scripts/verify.sh [--keep] [--no-build] [--case <name>]... [--phase <name>] [--list]
#
# A run with no selection is every phase and every case, and its last line is the verdict a host records. A selected
# run prints one `SKIP <phase>:` line for each phase it does not reach, names what it skipped above its last line, and
# counts the cases it ran: `verify: <n> assertions over <k> of <m> cases, ok`. A daemon-free session's run withholds
# `ok` and says its container had no Docker daemon; a Sysbox session whose inner daemon answers runs the full shape.
# `--list` prints one `<phase> <case> <tier>` line per case and exits: `sandbox` measures without a daemon, `daemon`
# needs one, and `network` builds an image through a pinned fetch.
#
# Before the first phase the run cleans up what killed runs left behind (`scripts/gate-cleanup.sh`, ADR-0089) and
# claims its own record (`target/verify-run-<pid>`). The gate's own containers and networks carry the run's
# `org.holosmith.gate.run` label; stale labels are swept, and a foreign container under a fixed name is never touched.
# `scripts/check-crate-set.sh` compares the tree's lock files with the ones the project image vendored and exits 3
# when they differ; that is a stale image rather than a broken tree. A build whose pinned fetch did not answer exits
# 4 with `UNREACHABLE <case>`.
#
# Eleven phases, cheapest first: `fmt`, `clippy`, `web` (rebuild the app when `web/dist` is present), `test`,
# `quick` (the worker gate's contract), `summary` (this run's last-line shapes and the build sites), `cleanup` (the
# cleanup script's contract), `selection` (`--list`, `--case`, `--phase` and selected-run endings), `build`
# (`scripts/build.sh`), `embed` (`scripts/check-embed.sh`) and `controller` (the fixed-name controller and its
# cases). The controller phase boots `dist/<host-triple>/holosmith-controller` from a config in `$WORK`, with a stub
# backend and the fixed proxy names, and runs every controller case against it. The Compose smoke case builds and
# starts the real Compose stack in an isolated project and override.
#
# `--no-build` keeps the artifact in `dist/`; `--keep` keeps the work dir of a green run. A failure prints
# `FAIL <assertion>`, keeps the work dir, and exits 1. HTTP cases use a `/dev/tcp` fetch and need no curl or jq.
# Put the pinned toolchain on PATH first (AGENTS.md).

set -euo pipefail

# Prints this script's header comment, whatever its line count.
usage() {
  sed -n '2,/^$/{/^$/d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"
}

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

# The two commands this gate must run, and the predicate that says whether a built app is there, come from one
# file the worker gate sources too (scripts/gates.sh): a flag changed in one and not the other would make a
# worker's green into this run's red, which is the one thing their agreement may not tolerate.
# shellcheck source=scripts/gates.sh
. "$repo_root/scripts/gates.sh"

# Every answer a browser gets from the booted artifact: one function per case, in the order `phase_controller` runs
# them. Adding a case is one case_* function and one line in controller_cases, and every later story adds at least one
# (AGENTS.md).
#
# "No CORS header, ever" is deliberately *not* one of them: `case_no_cors_header` sweeps every answer the cases
# above saved, so it runs after the loop instead of being a member of it. That way a case appended by a later story
# is covered without anyone having to remember to place it before this one.
#
# The list sits here rather than beside the phase that iterates it because three things read it **before this run
# exists**: `--list`, the refusal that names what `--case` accepts, and the last line's count of cases. A run that
# ends on a typo with 2 must not have claimed a run record or swept the machine's leftovers first, so everything the
# argument parser needs is above it.
controller_cases=(
  case_health
  case_schema_version
  case_sessions_table
  case_events_table
  case_app_shell
  case_api_not_found
  case_guard_bad_host
  case_guard_bad_origin
  case_guard_bad_client
  case_guard_bad_owner
  case_guard_passes
  case_guard_loopback_origin
  case_health_is_exempt
  case_create_session
  case_create_is_idempotent
  case_create_bad_project
  case_events_stream
  case_backend_from_config
  case_provisioning_steps
  case_state_transition_payload
  case_sessions_list
  case_session_detail
  case_session_screen
  case_resume_on_an_idle_session
  case_resume_unknown_session
  case_delete_without_the_client_header
  case_delete_session
  case_delete_keeps
  # `case_images` builds the base here, before the cases that need a session image: a fresh Sysbox inner daemon has no
  # hand-tagged `pi-agent:local`, and the gate seeds its stand-in over that base when the first case needs it.
  case_images
  case_stopped_expiry
  case_pwa
  case_retrospect_api
  case_retrospect_trigger
  case_retrospect_screen
  case_idle_stop
  case_drain
  case_drain_restart
  case_delete_unknown_session
  case_create_at_cap_evicts
  case_resume_at_cap_evicts
  case_exit_classification
  case_create_at_cap_refused
  case_backup
  case_worktree
  case_changes
  case_changes_diff
  case_changes_screen
  case_merge
  case_merge_strategies
  case_merge_guards
  case_publish
  case_docker_preflight
  case_broker_daemon
  case_companions
  case_runtime_device_catalogues
  case_doctor_quick
  case_doctor_tool_key
  case_disk_floor
  case_disk_quota
  case_image_fetch
  case_base_image_fetch
  case_update
  case_compose_stack
  case_tls_proxy_serve
  case_project_file
  case_project_image
  case_project_image_failure
  case_base_image_lazy
  case_session_build
  case_image_run
  case_build_cache
  case_root_refusal
  case_doctor_full
  case_project_create
  case_worktree_refusal
  case_container_mounts
  case_agent_launch
  case_terminal_chunks
  case_terminal_pane
  case_docker_resume
  case_delete_takes_everything
  case_reconcile
  case_reconcile_orphans
  case_network_selftest
  case_key_proxy
  case_key_proxy_request
  case_mcp_proxy
  case_mcp_proxy_request
  case_egress_proxy
  case_pinned_proxy
  case_tls_proxy
  case_internet_toggle
  case_controller_no_docker
  case_schema_mismatch
)

# Controller cases whose subject is a container, a session network or an image: each opens with a
# Docker CLI/daemon guard that prints one `SKIP` and returns before measuring anything.
daemon_cases=(
  case_agent_launch
  case_base_image_lazy
  case_broker_daemon
  case_build_cache
  case_companions
  case_compose_stack
  case_container_mounts
  case_docker_resume
  case_image_run
  case_images
  case_internet_toggle
  case_controller_no_docker
  case_network_selftest
  case_project_image
  case_project_image_failure
  case_root_refusal
  case_session_build
  case_terminal_chunks
  case_terminal_pane
  case_tls_proxy_serve
)

# Cases whose measurement builds an image through `run_build`, so an unanswered pinned fetch reaches exit 4.
network_cases=(
  case_base_image_lazy
  case_compose_stack
  case_images
  case_project_image
)

# Every case this gate counts, as one `<phase> <case> <tier>` line each: the phases that are one case, then the
# controller phase's list.
listed_cases() {
  printf '%s\n' 'quick case_gate_quick sandbox' 'summary case_gate_summary sandbox' \
    'cleanup case_gate_cleanup sandbox' 'selection case_gate_selection sandbox'
  local name tier hosts=" ${daemon_cases[*]} " networks=" ${network_cases[*]} "
  for name in "${controller_cases[@]}"; do
    tier=sandbox
    case "$hosts" in
      *" $name "*) tier=daemon ;;
    esac
    case "$networks" in
      *" $name "*) tier=network ;;
    esac
    printf 'controller %s %s\n' "$name" "$tier"
  done
}

keep=0
build=1
list=0
# The selection: what the caller asked this run to be, and the words that asked for it. `selection` is empty for a run
# of every phase and every case — the gate — and non-empty for a smaller run (ADR-0173). It is the display spelling too,
# because a replay copies it: `--case case_health`, `--phase test`.
selection=""
selected_phase=""
selected_cases=()

# misuse <sentence>: exit 2, before this run exists — no run record claimed, no leftovers swept, no phase reached. The
# names come with the sentence for `scripts/gate-quick.sh`'s reason: they are the part a caller does not remember, and
# looking them up by failing twice is the turn this is trying to give back.
misuse() {
  printf 'verify.sh: %s\n' "$1" >&2
  exit 2
}

while [ $# -gt 0 ]; do
  case "$1" in
    --keep)
      keep=1
      shift
      ;;
    --no-build)
      build=0
      shift
      ;;
    --case)
      [ $# -ge 2 ] || misuse "--case needs a case name: --list prints them, one 'phase case tier' line each"
      selected_cases+=("$2")
      selection="${selection:+$selection }--case $2"
      shift 2
      ;;
    --phase)
      [ $# -ge 2 ] || misuse "--phase needs a phase name: --help names them"
      [ -z "$selected_phase" ] ||
        misuse "--phase names one phase: this run already has --phase $selected_phase, and a second would be a selection this script cannot read"
      selected_phase="$2"
      selection="${selection:+$selection }--phase $2"
      shift 2
      ;;
    --list)
      list=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "verify.sh: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

# `--list` after the loop rather than in it: it takes no selection, and a flag's own position must not decide
# whether `--list --case x` is refused. It prints and exits before the run exists, as `--help` does.
if [ "$list" -eq 1 ]; then
  [ "${#selected_cases[@]}" -eq 0 ] && [ -z "$selected_phase" ] ||
    misuse "--list takes no selection: it prints the cases and the phase each runs in, to choose from"
  listed_cases
  exit 0
fi

# The selection, checked against the gate's own lists rather than a copy of them: every name here is one `listed_cases`
# prints, so `--list`, `--case`, `--phase` and the run's count cannot disagree about what this gate has. The eleven
# phases are one array read by both arms below — the word each name is checked against and the sentence a refusal prints
# — so a phase added here is a phase `--phase` accepts and the one the refusal names.
phases=(fmt clippy web test quick summary cleanup selection build embed controller)
if [ -n "$selection" ]; then
  [ -z "$selected_phase" ] || [ "${#selected_cases[@]}" -eq 0 ] ||
    misuse "--phase and --case are two selections: name the phase, or name the cases in it"
  if [ -n "$selected_phase" ]; then
    phase_known=0
    for each in "${phases[@]}"; do
      if [ "$selected_phase" = "$each" ]; then
        phase_known=1
        break
      fi
    done
    if [ "$phase_known" -eq 0 ]; then
      printf 'verify.sh: no phase named %s\n' "$selected_phase" >&2
      printf 'verify.sh: these are the phases, cheapest first: %s\n' "${phases[*]}" >&2
      exit 2
    fi
  fi
  if [ "${#selected_cases[@]}" -gt 0 ]; then
    known_cases="$(listed_cases | awk '{ print $2 }')"
    for asked in ${selected_cases[@]+"${selected_cases[@]}"}; do
      # A here-string rather than a pipe, for `scripts/gate-quick.sh`'s reason: `grep -q` closes early, and under
      # `pipefail` the writer's SIGPIPE would turn a match into a 141.
      #
      # **`-F` is load-bearing**, and so is the `--`: this is a lookup of one whole name and not a pattern, so
      # `--case 'case_healt.'` is refused here instead of matching `case_health` and then dispatching nothing — a run of
      # 0 cases that would otherwise end `ok`. And a name spelled `-e` is a name and not an option.
      if ! grep -qxF -- "$asked" <<<"$known_cases"; then
        printf 'verify.sh: no case named %s\n' "$asked" >&2
        printf 'verify.sh: these are the cases, one <phase> <case> <tier> line each (scripts/verify.sh --list prints them too):\n' >&2
        listed_cases | sed 's/^/  /' >&2
        exit 2
      fi
    done
  fi
fi

# ---- child hygiene, before anything of this run exists -------------------------------------------------
# One call does both halves, in this order: clean up what a *killed* run left (its trap never ran, so its children are
# reparented to `systemd --user` and outlive it), then claim the record that names this run. `--claim` holds the
# repository's lock across both, writes `target/verify-run-<pid>/owner`, and prints that directory on stdout while
# every report line goes to stderr — which is what lets this capture work at all.
#
# Two details here are load-bearing:
#
# `--owner "$$"` is not decoration. Inside `$( )`, the script's `$PPID` is the command substitution's own shell, which
# is gone the moment the substitution ends; a record naming it would read as a *dead* run to the very next cleanup,
# and that cleanup would then kill this run's children. The pid that names the run is this script's own.
#
# The status and the path are separate facts. `--claim` exits 1 when the cleanup it ran first could not remove a
# directory or a process survived, and it still writes and prints the record, so the capture takes the `||` form —
# an assignment whose failure is handled, the one shape `set -e` does not abort on — and keeps the path whatever the
# status says. A cleanup that reports a survivor deserves a loud line; it does not deserve this run's marker.
#
# None of this fails the gate: a machine-hygiene problem is not a broken tree, and a leftover listener on a pinned port
# already fails in the case that wanted it (ADR-0089).
run_root=""
claim_rc=0
cleanup_err="$repo_root/target/gate-cleanup.err"
# Only so the redirect below has somewhere to land; the script creates it too.
mkdir -p "$repo_root/target"
run_root="$(scripts/gate-cleanup.sh --claim --owner "$$" 2>"$cleanup_err")" || claim_rc=$?
# The cleanup's own lines, ahead of the first phase: that is where a reader of the log looks first, and a clean pass
# prints nothing at all.
[ ! -s "$cleanup_err" ] || cat "$cleanup_err" >&2
if [ -n "$run_root" ]; then
  export HOLOSMITH_GATE_RUN="$run_root"
  [ "$claim_rc" -eq 0 ] ||
    printf 'warn gate-cleanup: the cleanup exited %d (above); the record was still claimed\n' "$claim_rc" >&2
else
  printf 'warn gate-cleanup: no run record was claimed; a killed run of this one will not be cleaned up\n' >&2
fi

# The owner the bad_owner case needs. Every other setting is the default: --port and --data-dir
# override the two that would otherwise point at this machine.
owner="verify@example"

WORK="$(mktemp -d)"
mkdir -p "$WORK/responses"
controller_pid=""
controller_data=""
broker_pid=""
socket_pid=""
controller_err="$WORK/controller.err"
holosmith_project_image=""
created_id=""
assertions=0
# Where a case's `skip` writes its one line: the file the run's last line counts, and the reason it is a file rather
# than a counter is in `skip`'s own comment below.
skip_log="$WORK/skips"

# The only cleanup path: the work dir is removed on success, kept on failure (and with --keep),
# and a server a failure left running is stopped here rather than outliving the run.
# The session the running Docker case made, if any: the cases that start a real container set this, so a `fail`
# in the middle of one does not leave a live container and network on the machine (the review — the EXIT
# trap is the only hook a `fail` leaves, because `fail` exits the script). A case that makes **two** sessions
#  sets the second one too: one id cannot describe a pair, and a half-cleaned failure leaves exactly
# the orphan the trap exists to prevent.
docker_session_id=""
docker_second_session_id=""
# The row a create that must fail left, written by `base_lazy_create_under_fetch` and read by the caller: the create
# runs in the case's own shell — its server has to be one the EXIT trap knows about — so the row it failed into is a
# value the two cannot pass through a pipe without putting the server in a subshell.
failed_create_row=""
# A case that runs a **process of its own** sets this, so `fail` — which exits the script, leaving the EXIT trap as
# the only hook — takes it down too (`case_config_cli`'s editor stand-in and the deploy cases' promoted server are
# two: a child that outlived a failing run once, before the trap learned about it).
extra_pid=""
# The image `case_root_refusal` imports, so a `fail` between the import and its removal does not leave a tag behind.
root_refusal_image=""
# The throwaway image a terminal case builds for its stand-in `pi`, removed on success and by the trap on failure.
scratch_image=""
# The stand-in image this run seeded over the base for `$HOLOSMITH_TEST_IMAGE` when the daemon had neither the caller's
# image nor `pi-agent:local`; removed on exit so the next run seeds from the base it just rebuilt.
seeded_test_image=""
# The four fixed proxy fixtures a gate boot needs, and the resources this run created for them (`ensure_gate_proxies`).
gate_proxy_state=""
gate_proxy_ids=""
gate_proxy_image=""
gate_proxy_network=""
gate_proxy_run_root=""
# Auxiliary containers this run created outside the proxy fixtures (the Docker-less controller arm, sysbox, etc.).
aux_containers=""
# The isolated Compose project `case_compose_stack` built and started, and the paths its trap cleanup needs.
compose_project=""
compose_override=""
compose_started=0
compose_root=""

# Fixed names the single-machine stack composes. One spelling here, and the cases read these functions instead of
# spelling a suffix of a prefix.
session_container_name() { printf 's_%s' "$1"; }
session_network_name() { printf 'agents_%s' "$1"; }
proxy_container_name() {
  case "$1" in
    egress) printf 'egress-proxy' ;;
    key) printf 'key-proxy' ;;
    mcp) printf 'mcp-proxy' ;;
    pinned) printf 'pinned-proxy' ;;
    *) printf '%s' "$1" ;;
  esac
}
probe_network_name() { printf 'holosmith-selftest'; }

# The Docker label that marks every container and network this gate run created. Cleanup removes objects by this label
# and never by a broad name pattern, so a machine's own stack and a foreign fixed-name container are never touched.
gate_run_label() {
  if [ -n "${HOLOSMITH_GATE_RUN:-}" ]; then
    printf '%s' "${HOLOSMITH_GATE_RUN##*/}"
  fi
}

# gate_sweep: remove containers and networks carrying a dead run's gate label, plus this run's own label when it is set.
gate_sweep() {
  local dir owner label labels=() leftover
  for dir in "$repo_root"/target/verify-run-*; do
    [ -d "$dir" ] || continue
    owner="$(cut -d' ' -f1 "$dir/owner" 2>/dev/null || true)"
    case "$owner" in
      '' | *[!0-9]*) continue ;;
    esac
    [ -d "/proc/$owner" ] && continue
    labels+=("${dir##*/}")
  done
  label="$(gate_run_label)"
  [ -z "$label" ] || labels+=("$label")
  for label in "${labels[@]}"; do
    for leftover in $(docker ps -aq --filter "label=org.holosmith.gate.run=$label" 2>/dev/null || true); do
      docker rm --force "$leftover" >/dev/null 2>&1 || true
    done
    for leftover in $(docker network ls -q --filter "label=org.holosmith.gate.run=$label" 2>/dev/null || true); do
      docker network rm "$leftover" >/dev/null 2>&1 || true
    done
  done
}

# stop_gate_proxies: remove only the proxy containers and network this run created, and a fallback image it built.
stop_gate_proxies() {
  local id
  for id in ${gate_proxy_ids:-}; do
    docker rm --force "$id" >/dev/null 2>&1 || true
  done
  if [ -n "$gate_proxy_network" ]; then
    docker network rm "$gate_proxy_network" >/dev/null 2>&1 || true
  fi
  if [ -n "$gate_proxy_image" ]; then
    docker image rm -f "$gate_proxy_image" >/dev/null 2>&1 || true
  fi
  if [ -n "$gate_proxy_run_root" ]; then
    rm -rf "$gate_proxy_run_root"
  fi
  gate_proxy_ids=""
  gate_proxy_network=""
  gate_proxy_image=""
  gate_proxy_run_root=""
  gate_proxy_state=""
}

# compose_down: tear down the isolated Compose stack case_compose_stack started, leaving host images and fixed objects.
# Nothing is torn down until the generated override exists: without it, `docker compose down` would read the production
# compose.yaml's fixed names and could remove the machine's own stack.
compose_down() {
  if [ -z "$compose_override" ]; then
    compose_project=""
    compose_started=0
    compose_root=""
    return 0
  fi
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    HOLOSMITH_UID="$(id -u)" HOLOSMITH_GID="$(id -g)" HOME="${compose_root:-$HOME}/home" PWD="$repo_root" \
      docker compose -p "$compose_project" -f "$repo_root/compose.yaml" -f "$compose_override" \
      down --remove-orphans --volumes >/dev/null 2>&1 || true
  fi
  if [ -f "$compose_override" ]; then rm -f "$compose_override"; fi
  compose_project=""
  compose_override=""
  compose_started=0
  compose_root=""
}

cleanup() {
  local status=$?
  if [ -n "$controller_pid" ] && kill -0 "$controller_pid" 2>/dev/null; then
    kill -TERM "$controller_pid" 2>/dev/null || true
    wait "$controller_pid" 2>/dev/null || true
  fi
  stop_broker_pid broker_pid
  if [ -n "$socket_pid" ] && kill -0 "$socket_pid" 2>/dev/null; then
    kill "$socket_pid" 2>/dev/null || true
    wait "$socket_pid" 2>/dev/null || true
  fi
  socket_pid=""
  if [ -n "$extra_pid" ] && kill -0 "$extra_pid" 2>/dev/null; then
    kill "$extra_pid" 2>/dev/null || true
    wait "$extra_pid" 2>/dev/null || true
  fi
  extra_pid=""
  compose_down
  stop_gate_proxies
  local id container
  for id in ${docker_session_id:-} ${docker_second_session_id:-}; do
    docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
    for proxy in egress key mcp pinned; do
      docker network disconnect --force "$(session_network_name "$id")" "$(proxy_container_name "$proxy")" >/dev/null 2>&1 || true
    done
    docker network rm "$(session_network_name "$id")" >/dev/null 2>&1 || true
  done
  docker_session_id=""
  docker_second_session_id=""
  for container in ${aux_containers:-}; do
    docker rm --force "$container" >/dev/null 2>&1 || true
  done
  aux_containers=""
  gate_sweep
  if [ -n "$root_refusal_image" ]; then
    docker image rm -f "$root_refusal_image" >/dev/null 2>&1 || true
    root_refusal_image=""
  fi
  if [ -n "$scratch_image" ]; then
    docker image rm -f "$scratch_image" >/dev/null 2>&1 || true
    scratch_image=""
  fi
  if [ -n "$seeded_test_image" ]; then
    docker image rm -f "$seeded_test_image" >/dev/null 2>&1 || true
    seeded_test_image=""
  fi
  if [ "$status" -ne 0 ] || [ "$keep" -eq 1 ]; then
    printf 'work dir kept: %s\n' "$WORK" >&2
    return 0
  fi
  rm -rf "$WORK"
  return 0
}
trap cleanup EXIT

gate_sweep

# fail <assertion> [detail]: the failure contract. The EXIT trap prints the work dir after this.
fail() {
  local assertion="$1" detail="${2:-}"
  printf 'FAIL %s\n' "$assertion" >&2
  [ -z "$detail" ] || printf '     %s\n' "$detail" >&2
  exit 1
}

# The code an image build answers when a **pinned fetch did not answer**, and so the code a case whose build could not
# fetch ends the run with. 0 is a pass, 1 a tree nobody passed, 2 a gate invoked wrongly, 3
# `scripts/check-crate-set.sh`'s stale image (`images::FETCH_UNANSWERED`).
fetch_unanswered=4

# unreachable <case> [detail]: a case that could not measure because a source a build fetches did not answer.
#
# **4, not 1 and not a `SKIP`.** `fail` would exit 1, which every caller reads as "the tree is not proven", about a tree
# no case ever judged. `SKIP` would exit 0, which is a green gate over a run that never built the product images. So the
# line carries one marker token at column 0 — the `SKIP ` line's discipline, a word this script writes and nothing parses
# out of English — and the run ends with **4**, its own code, which is also the code an image build answers when its
# pinned capture did not answer (`images::FETCH_UNANSWERED`): one fact, one spelling, from the build to the gate
# (ADR-0111).
unreachable() {
  local name="$1" detail="${2:-}"
  printf 'UNREACHABLE %s\n' "$name" >&2
  [ -z "$detail" ] || printf '            %s\n' "$detail" >&2
  exit "$fetch_unanswered"
}

# build_fetch_unanswered <log>: whether a failed raw image-build log is a pinned download that did not answer.
#
# `run_build` runs both the product's image-build verbs, which classify their own logs (`images::unanswered_fetch`) and
# answer 4, and Compose's `build`, which prints BuildKit's own log and answers 1 for every failure. This is the same
# signature over the raw log: the log names the pinned host, the instruction the build stopped at spends that download,
# and the ending is that fetch's kind of ending (a curl status meaning the request never arrived, or npm's away-code
# with exit 1). A digest mismatch, a tree failure, and a diagnostic from an earlier layer stay exit 1.
build_fetch_unanswered() {
  [ -f "$1" ] || return 1
  awk '
    function trim(s) { sub(/^[ \t\r]+/, "", s); sub(/[ \t\r]+$/, "", s); return s }
    function strip_prefix(s) {
      if (match(s, /^#[0-9]+ [0-9.]+ /)) return substr(s, RLENGTH + 1)
      return s
    }
    {
      text = text $0 "\n"
      if (index($0, "did NOT match") > 0) mismatch = 1
      line = $0
      sub(/\r$/, "", line)
      if (match(line, /did not complete successfully: exit code: [0-9]+/)) {
        code = substr(line, RSTART, RLENGTH)
        sub(/^.*exit code: /, "", code)
        exit_code = code + 0
      }
      trimmed = trim(line)
      if (marked == "" && (pos = index(trimmed, ">>> ")) > 0) marked = trim(substr(trimmed, pos + 4))
      if (layer == "" && substr(trimmed, 1, 2) == "> ") layer = trim(substr(trimmed, 3))
      if (index(trimmed, "process \"") > 0) process = trim(substr(trimmed, index(trimmed, "process \"") + 9))
      child = strip_prefix(line)
      if (child ~ /^[ \t]*npm (error|ERR!) code /) {
        npm_code = child
        sub(/^[ \t]*npm (error|ERR!) code /, "", npm_code)
        npm_code = trim(npm_code)
      }
    }
    END {
      if (mismatch || exit_code == "") exit 1
      instruction = marked
      if (instruction == "") instruction = layer
      if (instruction == "") instruction = process
      if (instruction == "") exit 1
      if (index(text, "musl.cc") > 0 && index(instruction, "curl") > 0) {
        if (exit_code == 6 || exit_code == 7 || exit_code == 28 || exit_code == 35 || exit_code == 52 || exit_code == 56 ||
            (exit_code == 22 && index(text, "returned error: 5") > 0)) exit 0
      }
      if (index(text, "registry.npmjs.org") > 0 && index(instruction, "@earendil-works/pi-coding-agent@") > 0 && exit_code == 1) {
        if (npm_code == "EAI_AGAIN" || npm_code == "ENOTFOUND" || npm_code == "ETIMEDOUT" ||
            npm_code == "ECONNRESET" || npm_code == "ECONNREFUSED" || npm_code == "E503") exit 0
      }
      exit 1
    }
  ' "$1"
}

# run_build <case> <log> <command ...>: run a command whose ending a case is about to judge, with the one ending that
# is not the case's.
#
# The status is the command's own and the case still fails on it — **except 4**, which is an image build whose pinned
# fetch did not answer: nothing was built, so the case measured nothing, and `unreachable` says that in the run's own
# words and exits 4. That rule lives here rather than in each case because every case that builds an image meets the same
# fact, and a case that forgot the arm would record a host that was away as a tree that failed — which is the defect
# ADR-0111 exists for, one recipe further in (ADR-0167). Compose's build answers 1 for a failed build, so its raw
# BuildKit log is read by `build_fetch_unanswered` and reaches the same ending. The last two lines of <log> are the
# marker's detail; the whole log stays where the case put it. A case that reads the status itself instead carries a
# `# build-status:` line directly above the statement saying why, and `unchecked_build_sites` is the needle that
# measures both halves of that.
run_build() {
  local case_name="$1" log="$2"
  shift 2
  local status=0
  "$@" >"$log" 2>&1 || status=$?
  if [ "$status" -eq "$fetch_unanswered" ]; then
    unreachable "$case_name" "$(tail -2 "$log")"
  elif [ "$status" -ne 0 ] && build_fetch_unanswered "$log"; then
    unreachable "$case_name" "$(tail -2 "$log")"
  fi
  return "$status"
}

# unchecked_build_sites <file>: every statement in <file> that runs `holosmith image build` or `holosmith image run`
# without going through `run_build` and without a marker saying why it reads the build's status itself.
#
# `run_build` is where the gate's one translation of a build's status lives — 4 is a pinned fetch that did not answer,
# which is a host that was away and not a verdict about the tree (ADR-0167). That is a convention until something
# measures it: the helper is one a case opts into, so a case that typed the verb itself would record an outage as its
# own `FAIL`. This is that measurement, run by `case_gate_summary` over this script and over fixtures of its own, and it
# answers one line per site it cannot accept: `<file>:<line>: <function it sits in>: <statement>`.
#
# **A comment line directly above the statement is the exemption**, spelled `# build-status: <why the code is the fact
# here>`. Adjacent on purpose: a marker allowed anywhere in the paragraph above a statement drifts away from what it
# marks, and an exemption is a decision about one invocation.
#
# **A command, and not a sentence.** The verb appears in prose throughout this script — a `fail` message quoting what
# did not happen, a row of a data table, a comment explaining the rule — so a `grep` for it is red on this tree before
# it measures anything. Every physical line is therefore read once, left to right, dropping what a shell would not run:
# comments, the inside of single- and double-quoted spans, and heredoc bodies. The quote state is a stack, because a
# `$( … )` inside a double-quoted span is code again — which is how a build reached through an assignment is seen at
# all — and it lives across lines, because a call's verb and its closing quote can sit on different ones. A
# statement's continuation lines are joined, because the verb is often on the second line of a call whose first word is
# the helper. A heredoc or a quote it opens and never closes is a line of its own rather than a silent stop: a needle
# that read nothing past a point would answer clean about the rest of the file.
#
# What it cannot see: a verb spelled by a variable, a build another helper runs, and a second verb on a statement that
# is `run_build`'s — the exemption is a statement's first word, so `run_build "$name" "$log" true; "$artifact" image
# build --base` reads as a build through the helper although the second verb reads its own status. None of the three
# is a spelling this file has, and none is a site `case_gate_summary`'s floor on `run_build` sites would count either.
unchecked_build_sites() {
  awk '
    BEGIN { SQ = "\047"; DQ = "\042"; q = "none"; prev = ""; name = "" }
    # code_of: one physical line with what a shell would not run dropped, and the quote state carried to the next.
    function code_of(s,   i, n, c, nxt, out) {
      out = ""
      n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        nxt = substr(s, i + 1, 1)
        if (q == "single") {
          if (c == SQ) q = "none"
          continue
        }
        if (q == "double") {
          if (c == "\\") { i++; continue }
          if (c == DQ) { q = "none"; continue }
          if (c == "$" && nxt == "(") { stack[++depth] = "double"; q = "none"; i++; continue }
          continue
        }
        if (c == "\\") { out = out nxt; i++; continue }
        if (c == SQ) { q = "single"; continue }
        if (c == DQ) { q = "double"; continue }
        if (c == "$" && nxt == "(") { stack[++depth] = "none"; i++; continue }
        if (c == ")" && depth > 0) { q = stack[depth--]; continue }
        if (c == "#" && (i == 1 || substr(s, i - 1, 1) ~ /[ \t;(|&]/)) break
        out = out c
      }
      return out
    }
    {
      raw = $0
      # A heredoc is read as data until the word that opened it comes back, however much of it looks like a command.
      if (cur > 0) {
        line = raw
        if (strip[cur]) sub(/^\t+/, "", line)
        if (line == term[cur]) {
          cur = (cur < queued ? cur + 1 : 0)
          if (cur == 0) queued = 0
        }
        prev = raw
        next
      }
      code = code_of(raw)
      if (index(code, "<<") > 0) {
        rest = raw
        while (index(rest, "<<") > 0) {
          rest = substr(rest, index(rest, "<<") + 2)
          tabs = 0
          if (substr(rest, 1, 1) == "-") { tabs = 1; rest = substr(rest, 2) }
          word = ""
          while (length(rest) > 0) {
            c = substr(rest, 1, 1)
            rest = substr(rest, 2)
            if (c == SQ || c == DQ) continue
            if (c ~ /[ \t;|&()<>]/) break
            word = word c
          }
          if (word != "") {
            queued++
            term[queued] = word
            strip[queued] = tabs
            opened[queued] = FNR
          }
        }
        if (queued > 0) cur = 1
      }
      if (raw ~ /^[A-Za-z_][A-Za-z0-9_]*\(\) \{$/) {
        name = raw
        sub(/\(\) \{$/, "", name)
      } else if (raw == "}") {
        name = ""
      }
      if (!started) {
        started = 1
        at = FNR
        where = (name == "" ? "-" : name)
        marked = (prev ~ /^[ \t]*# build-status: /)
        text = ""
        words = ""
      }
      cont = (raw ~ /\\[ \t]*$/)
      line = raw
      if (cont) sub(/\\[ \t]*$/, "", line)
      text = text " " line
      words = words " " code
      if (cont) { prev = raw; next }
      started = 0
      if (words ~ /(^|[^A-Za-z0-9_])image[ \t]+(build|run)([^A-Za-z0-9_-]|$)/ &&
          words !~ /^[ \t]*run_build[ \t]/ && !marked) {
        gsub(/[ \t]+/, " ", text)
        sub(/^ /, "", text)
        if (length(text) > 200) text = substr(text, 1, 200) "..."
        printf "%s:%d: %s: %s\n", FILENAME, at, where, text
      }
      prev = raw
    }
    END {
      if (cur > 0) {
        printf "%s:%d: -: a heredoc opened here is never closed, so this needle could not read past it: %s\n",
          FILENAME, opened[cur], term[cur]
      }
      if (q != "none") {
        printf "%s:-: -: a quote opened here is never closed, so this needle could not read past it\n", FILENAME
      }
    }
  ' "$1"
}

# A phase, named in the assertion it fails under, so a broken build says FAIL build/failed.
run_phase() {
  local phase="$1"
  shift
  printf '== %s ==\n' "$phase"
  "$@" || fail "$phase/failed" "$* exited non-zero"
  printf 'ok %s: %s\n' "$phase" "$*"
}

# skip <format> [args...]: a case that could not measure its fact, printed exactly as the caller spelled it and counted
# once for the run's last line.
#
# **A file and not a counter**, and that is the whole reason this is a function rather than the `printf` it replaces: an
# append lands in a command substitution, a pipeline and a backgrounded case, where an increment dies with the shell that
# made it and the gate would name fewer checks as unmeasurable than the `SKIP` lines it had just printed. Most of this
# script's cases run in the current shell today — `phase_controller` calls each one with its output redirected, not in a
# subshell — so a counter would serve every skip the tree has; the file is what stays right for one that does not
# (ADR-0171).
#
# It never fails the gate. A write that does not land reads as one check fewer, which is a number that errs toward
# claiming too much and is still honest; a run stopped under `set -e` because a bookkeeping file would not open would
# be this script failing on the shape of its own log rather than on the tree. The stderr redirect is on the **group** and
# not on the `printf` for that reason: a `>>` that cannot open is the shell's own complaint, written before the command's
# own redirections apply, and a raw `bash: …: No such file or directory` in a gate's log reads like a defect.
#
# The line itself is the caller's, byte for byte: `phase_controller` greps `^SKIP` out of a case's output to withhold
# its `ok`, and the documents quote `SKIP <case>: <why>`.
#
# `printf "$@"` takes the caller's line as the *format* on purpose: a fixed format with the caller's text as an argument
# would be a second spelling of every skip's line, which is the one thing this function may not have.
skip() {
  # shellcheck disable=SC2059 # the caller's line is the format: this prints it exactly as the case spelled it.
  printf "$@"
  if [ -n "${skip_log:-}" ]; then
    { printf 'not measured\n' >>"$skip_log"; } 2>/dev/null || true
  fi
}

# skip_phase <format> [args...]: a skip that is the run's rather than a case's — `--no-build`, a tree with no
# `web/dist` — printed exactly as the caller spelled it and **not** counted, because the last line's `<k>` is what this
# gate's own cases could not measure and a phase is not one (ADR-0171 D2). Same text and same exit status as `skip`: the
# one reader (`phase_controller`'s `^SKIP` grep) reads the line, not the call.
skip_phase() {
  # shellcheck disable=SC2059 # the caller's line is the format, as in `skip`.
  printf "$@"
}

# check <name> <expected> <actual>
check() {
  local name="$1" expected="$2" actual="$3"
  [ "$actual" = "$expected" ] || fail "$name" "expected '$expected', got '$actual'"
  assertions=$((assertions + 1))
}

# expect_status <name> <response> <code>: parses the status line.
expect_status() {
  local name="$1" response="$2" expected="$3" status
  status="$(printf '%s\n' "$response" |
    sed -n '1s/^HTTP\/1\.[01] \([0-9][0-9][0-9]\).*/\1/p')"
  check "$name/status" "$expected" "$status"
}

# expect_code <name> <response> <code>: the `code` of the ADR-0008 envelope, read with sed so the
# harness needs no jq.
expect_code() {
  local name="$1" response="$2" expected="$3" code
  code="$(printf '%s\n' "$response" |
    sed '1,/^\r$/d' |
    sed -n 's/.*"code": *"\([A-Za-z0-9_]*\)".*/\1/p')"
  check "$name/code" "$expected" "$code"
}

# expect_no_cors <name> <response>: no access-control-* header, and no Vary that implies one.
#
# The header block is cut with bash's own suffix removal rather than `sed '/^\r$/q'`, and the reason is
# measured: a `sed …q` closes the pipe at the blank line while `printf` is still writing, and under
# `pipefail` that SIGPIPE is a 141 that kills the whole run — which is exactly what a 256 KB answer did. Bash's
# `${var%%pattern}` cannot be interrupted.
expect_no_cors() {
  local name="$1" response="$2" headers
  headers="${response%%$'\r\n\r\n'*}"
  headers="$(printf '%s\n' "$headers" | tr -d '\r')"
  if printf '%s\n' "$headers" | grep -qi '^access-control-'; then
    fail "$name/no_cors" "the answer carried a CORS header: $headers"
  fi
  if printf '%s\n' "$headers" | grep -qi '^vary:.*origin'; then
    fail "$name/no_cors" "the answer carried Vary: origin: $headers"
  fi
  assertions=$((assertions + 1))
}

# fetch <label> <method> <path> [Header: value]...: one HTTP/1.1 request over /dev/tcp, so the
# harness needs no curl. The answer is saved as $WORK/responses/<label>.http with the body alone
# in <label>.body, and the read has a deadline: a connection the server never closes would
# otherwise hang the run.
fetch() {
  local label="$1" method="$2" path="$3"
  shift 3
  local -a sent=("$@")
  local request="$method $path HTTP/1.1"$'\r\n' fd header
  for header in "${sent[@]}"; do
    request+="$header"$'\r\n'
  done
  request+=$'Connection: close\r\n\r\n'
  exec {fd}<>"/dev/tcp/127.0.0.1/$port" || return 1
  printf '%s' "$request" >&"$fd"
  if ! timeout 10 cat <&"$fd" >"$WORK/responses/$label.http"; then
    exec {fd}<&-
    return 1
  fi
  exec {fd}<&-
  sed '1,/^\r$/d' "$WORK/responses/$label.http" >"$WORK/responses/$label.body"
}

# fetch_body <label> <method> <path> <body> [Header: value]...: the same fetch with a request
# body. `Content-Length` is written explicitly and the body follows the header block: a bare
# `Content-Length` would leave the server waiting for bytes until the read deadline. The length is
# the body's bytes, not its characters, because `${#body}` counts characters and its result is
# locale-dependent: a non-ASCII body would send a short length and hang the reader.
fetch_body() {
  local label="$1" method="$2" path="$3" body="$4"
  shift 4
  local -a sent=("$@")
  local request="$method $path HTTP/1.1"$'\r\n' fd header
  for header in "${sent[@]}"; do
    request+="$header"$'\r\n'
  done
  request+="Content-Length: $(printf '%s' "$body" | wc -c)"$'\r\n'$'Connection: close\r\n\r\n'
  request+="$body"
  exec {fd}<>"/dev/tcp/127.0.0.1/$port" || return 1
  printf '%s' "$request" >&"$fd"
  if ! timeout 10 cat <&"$fd" >"$WORK/responses/$label.http"; then
    exec {fd}<&-
    return 1
  fi
  exec {fd}<&-
  sed '1,/^\r$/d' "$WORK/responses/$label.http" >"$WORK/responses/$label.body"
}

answer() {
  cat "$WORK/responses/$1.http"
}

# answer_headers <label>: the response header block alone, for an answer whose body is binary (the app icons):
# command substitution strips NUL bytes and warns once per byte, so a header read must not load the body.
answer_headers() {
  sed -n '1,/^\r$/p' "$WORK/responses/$1.http"
}

# fetch_stream <label> <path> [Header: value]...: a GET whose answer never ends, so it cannot use
# `fetch`: an event stream sends its header block at once and then nothing until the first event,
# and `fetch` would sit in `timeout 10 cat` until the deadline and then report a failure. This
# reads the header block line by line with bash's own `read -t 3` and stops at the blank line, so
# the read ends when the headers do and nothing is thrown away: an early close, a 404 or a
# plain-text refusal is still saved and asserted like any other answer.
fetch_stream() {
  local label="$1" path="$2"
  shift 2
  local -a sent=("$@")
  local request="GET $path HTTP/1.1"$'\r\n' fd header line
  for header in "${sent[@]}"; do
    request+="$header"$'\r\n'
  done
  request+=$'Connection: close\r\n\r\n'
  exec {fd}<>"/dev/tcp/127.0.0.1/$port" || return 1
  printf '%s' "$request" >&"$fd"
  : >"$WORK/responses/$label.http"
  while IFS= read -r -t 3 line <&"$fd"; do
    printf '%s\n' "$line" >>"$WORK/responses/$label.http"
    # The empty line ends the header block; the body is deliberately not read.
    [ "$line" != $'\r' ] || break
  done
  exec {fd}<&-
  sed '1,/^\r$/d' "$WORK/responses/$label.http" >"$WORK/responses/$label.body"
}

# fetch_sse_until <label> <path> <needle> [Header: value]...: the header block like
# `fetch_stream`, then body lines until one contains <needle>. An event stream never ends, so
# "read until the event that settles the question" is the only bounded way to watch a producer:
# every line has its own three-second timeout, so a stalled stream fails the case after one of them
# instead of hanging the run. The line budget is 800 rather than 200 because a stream replays the whole
# session's log from its beginning, and every case after this one adds transitions to the shared session's row.
fetch_sse_until() {
  local label="$1" path="$2" needle="$3"
  shift 3
  local -a sent=("$@")
  local request="GET $path HTTP/1.1"$'\r\n' fd header line count=0
  for header in "${sent[@]}"; do
    request+="$header"$'\r\n'
  done
  request+=$'Connection: close\r\n\r\n'
  exec {fd}<>"/dev/tcp/127.0.0.1/$port" || return 1
  printf '%s' "$request" >&"$fd"
  : >"$WORK/responses/$label.http"
  while IFS= read -r -t 3 line <&"$fd"; do
    printf '%s\n' "$line" >>"$WORK/responses/$label.http"
    case "$line" in
      *"$needle"*) break ;;
    esac
    count=$((count + 1))
    [ "$count" -lt 800 ] || break
  done
  exec {fd}<&-
  sed '1,/^\r$/d' "$WORK/responses/$label.http" >"$WORK/responses/$label.body"
}

# expect_header <name> <response> <header> <expected>: one header's value, compared exactly.
expect_header() {
  local name="$1" response="$2" header="$3" expected="$4" value headers
  # The header block alone, for `expect_no_cors`'s reason: a `sed '/^\r$/q'` on a large answer is a SIGPIPE
  # under `pipefail` (measured), so the cut is bash's own.
  headers="${response%%$'\r\n\r\n'*}"
  value="$(printf '%s\n' "$headers" | tr -d '\r' |
    { grep -i "^${header}:" || true; } | sed -n '1s/^[^:]*: *//p')"
  check "$name/$header" "$expected" "$value"
}

# V1: the hardened `.git` mounts, measured on a real daemon. Three writes must fail, three git
# commands must work, the process must not be root and the container must not be able to remount or
# unmount. This case needs no server: it is a fact about `docker run` and the mounts, so it never touches
# the booted artifact — `broker_fake` asserts the arguments the broker composes are these.
#
# Two environment facts, both measured (ADR-0035): the daemon resolves host paths in the *host's* mount
# namespace, so the scratch repository lives under `target/` rather than in `$WORK` (`mktemp -d` is on
# `/tmp`, which a sandbox can put on a tmpfs the daemon cannot see, and `-v` then silently creates an
# empty root-owned directory instead of mounting anything); and Docker's own English is never parsed — the
# case reads exit codes and the host's files.
case_container_mounts() {
  # daemon-only: .git is read-only as the daemon resolves the mount, which no fake can prove
  local name=case_container_mounts
  local id=0123456789abcdef image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  # A checkout can itself be mounted at /work — the gate running inside a session — and then a scratch
  # root under target would be under the worktree's own /work mount, so the git-dir bind's target path
  # would be recreated inside the worktree as root. Keep the scratch outside /work there; everywhere
  # else target/ is the mount source the daemon sees.
  local base_root="$repo_root/target"
  [ "$repo_root" = /work ] && base_root=/tmp
  local root="$base_root/verify-container-$$" projects="$base_root/verify-container-$$/projects"
  local project="$base_root/verify-container-$$/projects/holosmith"
  local git_dir hooks wrote
  # The guards come first: a machine without a daemon is a supported machine (a hub), and this case is
  # the shipped gate's share of V1 only because it is cheap here.
  if ! command -v docker >/dev/null 2>&1; then
    skip 'SKIP %s: no docker CLI (case_container_mounts is the same check)\n' "$name"
    return 0
  fi
  if ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (case_container_mounts is the same check)\n' "$name"
    return 0
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$image"
    return 0
  fi

  rm -rf "$root"
  mkdir -p "$project" || fail "$name/mkdir" "could not create $project"
  git -C "$project" init --quiet -b main . || fail "$name/git" "git init did not work in $project"
  git -C "$project" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $project"
  git -C "$project" worktree add -b "agent/$id" "$projects/.worktrees/$id" HEAD >/dev/null \
    2>&1 || fail "$name/worktree" "git worktree add did not work"
  git_dir="$project/.git"
  hooks="$git_dir/hooks"
  cp "$git_dir/config" "$WORK/config-before"

  # The four mounts of spec item 1, spelled the way the spec spells them.
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
  wrote="$(docker run --name "$(session_container_name "$id")" --cap-drop ALL --security-opt no-new-privileges \
    --workdir /work --env "HS_SESSION_ID=$id" \
    -v "$projects/.worktrees/$id":/work \
    -v "$git_dir":"$git_dir" \
    -v "$hooks":"$hooks":ro \
    -v "$git_dir/config":"$git_dir/config":ro \
    "$image" sh -c "
      id -u 2>/dev/null || echo missing
      ( echo x > $hooks/pre-commit ) >/dev/null 2>&1; echo hooks_write=\$?
      ( echo '# x' >> $git_dir/config ) >/dev/null 2>&1; echo config_append=\$?
      ( mv $hooks $hooks.renamed ) >/dev/null 2>&1; echo hooks_rename=\$?
      ( echo two > second.txt && git add second.txt &&
        git -c user.email=verify@example -c user.name=verify commit --quiet -m second ) \
        >/dev/null 2>&1; echo commit=\$?
      git branch agent/v1-probe >/dev/null 2>&1; echo branch=\$?
      git worktree list; echo worktree_list=\$?
      command -v mount >/dev/null 2>&1 && command -v umount >/dev/null 2>&1 \
        && echo tools=present || echo tools=missing
      mount -o remount,rw / >/dev/null 2>&1; echo remount=\$?
      umount /work >/dev/null 2>&1; echo umount=\$?
    " 2>"$WORK/responses/$name.err")" || fail "$name/docker_run" "docker run failed: $(cat "$WORK/responses/$name.err")"
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true

  # 127 is "no such file": a missing tool is not a refused mount, so it fails rather than passing for the
  # wrong reason (the review of this story's test found the same hole).
  printf '%s\n' "$wrote" | grep -qx 'tools=present' ||
    fail "$name/tools" "the image has no mount/umount, so that clause cannot be measured: $wrote"
  assertions=$((assertions + 1))
  local refused
  for refused in hooks_write config_append hooks_rename remount umount; do
    case "$wrote" in
      *"$refused=0"*) fail "$name/$refused" "the container was allowed to do it: $wrote" ;;
      *"$refused=127"*) fail "$name/$refused" "not a program in this image: $wrote" ;;
      *"$refused="*) assertions=$((assertions + 1)) ;;
      *) fail "$name/$refused" "the container reported no $refused: $wrote" ;;
    esac
  done
  local worked
  for worked in commit branch worktree_list; do
    case "$wrote" in
      *"$worked=0"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/$worked" "git $worked failed inside the container: $wrote" ;;
    esac
  done
  # The host is where a refusal is observable: no hook arrived, the config is unchanged and the hooks
  # directory was not moved.
  [ ! -e "$hooks/pre-commit" ] || fail "$name/hook_reached_host" "a hook reached the host"
  assertions=$((assertions + 1))
  [ -d "$hooks" ] || fail "$name/hooks_moved" "the hooks directory was moved out from under the host"
  assertions=$((assertions + 1))
  cmp -s "$WORK/config-before" "$git_dir/config" ||
    fail "$name/config_changed" "the repository's config was rewritten through a read-only mount"
  assertions=$((assertions + 1))
  # The commit is in the host's repository, on the session's branch.
  git -C "$project" log --format=%s "agent/$id" | grep -q second ||
    fail "$name/commit_lost" "the container's commit is not on agent/$id"
  assertions=$((assertions + 1))
  git -C "$project" branch --list agent/v1-probe | grep -q agent/v1-probe ||
    fail "$name/branch_lost" "the branch the container created is not in the host's repository"
  assertions=$((assertions + 1))
  # Not root: the image's own user runs the agent, and the uid is the first line the container printed.
  local uid
  uid="$(printf '%s\n' "$wrote" | sed -n '1p')"
  case "$uid" in
    '' | *[!0-9]*) fail "$name/uid" "the container reported no numeric uid, so \"not root\" proves nothing: $wrote" ;;
  esac
  [ "$uid" != "0" ] || fail "$name/root" "the agent runs as root: $wrote"
  assertions=$((assertions + 1))

  rm -rf "$root"
}

# the proof from the artifact: a Docker boot runs the session's network and its container, and the row
# therefore ends `error` at the **agent** step rather than at the network or the container one.
#
# The container's own flags are `broker_daemon`'s (it inspects a real container, which the API cannot
# show: the provisioner takes the container back the moment the agent step fails, exactly as ADR-0015 says).
# What this case proves is the *order* — two steps that go to a real daemon succeeded — and the teardown: no
# container, no network and no worktree are left behind, and the registration list is back to one entry.
#
# Its projects root lives under `target/` because the daemon resolves bind-mount sources in the host's
# namespace and `$WORK` is on `/tmp` (ADR-0035's measurement).
# the proof from the artifact: a Docker boot runs the session's network, its container **and the
# agent**, so a create reaches `idle` and the container is the terminal's helper with pi on the pty it owns and the
# session's own agent directory mounted into it (ADR-0137). Then the container is removed from under the server, and
# the exit the attached stdio observed is classified: the row is `error` with the exit code and the last thing the
# terminal drew, exactly spec item 6's third row.
#
# The container's flags are `broker_daemon`'s (the API cannot show them, and `docker inspect` is the only
# place a running container's real configuration is visible). What this case adds is the *artifact's* half:
# the four provisioning steps end in `idle`, the launch line and everything a start writes into the agent directory
# are on disk where the data root says, and the delete takes all of it away.
#
# **The argv's delegation words are the image's answer, so the expected vector is derived from the image**: the case
# asks `$image` the same one-question `docker run` the backend asks (`image_has_subagents`) and asserts the whole
# vector in the shape it found. `pi-agent:local` carries pi and no `pi-subagents`, and pi fed an `-e` naming a path
# that is not there prints one error and exits instead of starting the TUI — so an image without the package must get
# the two fixed words, and the launch line must say `subagents absent` (ADR-0155).
#
# Its projects root **and its data root** live under `target/` because the daemon resolves bind-mount
# sources in the host's namespace and `$WORK` is on `/tmp` (ADR-0035): a data root the daemon
# cannot see would mount an empty agent directory, draw nothing, and leave the session failing at the pi step.
case_agent_launch() {
  # daemon-only: a session's main process is the pty helper with pi on the terminal it owns
  local name=case_agent_launch body id image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-agent-$$" projects="$repo_root/target/verify-agent-$$/projects"
  local repo="$repo_root/target/verify-agent-$$/projects/holosmith"
  local data="$repo_root/target/verify-agent-$$/data"
  local home log extension words delegation
  local golden subagent_timeout subagent_checkpoint
  local host_skills host_prompts resource_args resource_words
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (case_agent_launch is the same check)\n' "$name"
    return 0
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$image"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  # Two host resource directories under the case's own target root, which the host daemon can see: a skill tree and a
  # prompt-template directory configured under `[agent]`, mounted into the session and passed to Pi as flags
  # (ADR-0215).
  host_skills="$root/host-skills"
  host_prompts="$root/host-prompts"
  mkdir -p "$host_skills/verify-skill" "$host_prompts" || fail "$name/resources" "could not create the host resource directories"
  printf -- '---\nname: verify-skill\ndescription: A gate skill.\n---\n\nRead the project.\n' >"$host_skills/verify-skill/SKILL.md"
  printf -- 'Verify the project.\n' >"$host_prompts/verify.md"
  # The image is a key, and so is every limit, so the boot proves the config carries them into a real `docker
  # run`. `idle_stop_min = 0` because this boot lasts seconds and a sweeper would only be noise. The two host
  # resource lists make the real container carry `--mount`, `--skill` and `--prompt-template` too.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\ncontainer_cpus = 1\ncontainer_memory_mb = 512\ncontainer_pids = 128\nmin_free_gb = 1\nidle_stop_min = 0\n\n[agent]\nskill_dirs = ["%s"]\nprompt_dirs = ["%s"]\n' \
    "$owner" "$projects" "$image" "$host_skills" "$host_prompts" >"$WORK/config-agent.toml"
  start_controller "$WORK/config-agent.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-agent-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"

  # The row is the wait: four steps against a real daemon, the last of them a container start plus the
  # **first bytes off the helper**, which is what "ready" means now. `idle` is the story's demo — pi drew, so the
  # session is up.
  wait_for_idle_docker "${name}_row" "$id"
  body="$(cat "$WORK/responses/${name}_row.body")"
  expect_status "${name}_row" "$(answer "${name}_row")" 200
  printf '%s\n' "$body" | grep -qF "\"worktree\":\"$projects/.worktrees/$id\"" ||
    fail "${name}_row/worktree" "the row does not record the worktree path: $body"
  assertions=$((assertions + 1))

  # The agent's own directory, seeded from the template with the row's two preferences (spec item 2). The controller was
  # booted on `controller_data`, which can be a short symlink to `$data`; the container's environment names that path.
  home="$controller_data/sessions/$id/pi-home"
  log="$controller_data/sessions/$id/session.log"
  [ -f "$home/settings.json" ] ||
    fail "${name}/seed" "the agent directory was not seeded at $home"
  assertions=$((assertions + 1))
  grep -qF 'claude-sonnet-4.5' "$home/settings.json" ||
    fail "${name}/seed_model" "the seed does not carry the row's model: $(cat "$home/settings.json")"
  assertions=$((assertions + 1))
  grep -qF 'high' "$home/settings.json" ||
    fail "${name}/seed_thinking" "the seed does not carry the row's thinking level"
  assertions=$((assertions + 1))
  # What a start writes beside the seed, and what nothing else measures being rendered in a real start: the environment
  # the agent is told (pi reads `<agent dir>/AGENTS.md` in every working directory) and the delegation extension's own
  # two deadlines, rendered from this machine's `[agent]` section. The config above names no `[agent]` section, so the
  # values are the defaults — and they are read out of the golden fixture rather than repeated here, so a key whose
  # default moved fails in the case that renders it (ADR-0155).
  [ -f "$home/AGENTS.md" ] ||
    fail "${name}/instructions" "the agent directory carries no AGENTS.md at $home"
  assertions=$((assertions + 1))
  grep -qF 'HS_SESSION_ID' "$home/AGENTS.md" ||
    fail "${name}/instructions_session" "AGENTS.md does not name the variable a session is identified by: $(cat "$home/AGENTS.md")"
  assertions=$((assertions + 1))
  grep -qF '/work' "$home/AGENTS.md" ||
    fail "${name}/instructions_worktree" "AGENTS.md does not say /work is this session's own worktree: $(cat "$home/AGENTS.md")"
  assertions=$((assertions + 1))
  # The reason the session image is extended by a recipe now carries the Sysbox inner daemon and its boundaries: no
  # host Docker socket or `ssh`, `docker info` decides whether the full gate runs, and recipe guidance names Docker
  # Engine and no `ENTRYPOINT` (ADR-0200).
  for marker in 'inner Docker daemon' 'no host Docker socket' 'docker info' 'scripts/verify.sh' 'Docker Engine' 'ENTRYPOINT' 'pinned-proxy' 'The image build has Internet' 'no general Internet'; do
    grep -qF "$marker" "$home/AGENTS.md" ||
      fail "${name}/instructions_marker" "AGENTS.md does not carry '$marker': $(cat "$home/AGENTS.md")"
    assertions=$((assertions + 1))
  done
  if grep -qF 'There is **no Docker daemon** here' "$home/AGENTS.md"; then
    fail "${name}/instructions_stale" "AGENTS.md still says the container has no Docker daemon"
  fi
  assertions=$((assertions + 1))
  [ -f "$home/APPEND_SYSTEM.md" ] ||
    fail "${name}/append" "the agent directory carries no APPEND_SYSTEM.md at $home"
  grep -qF 'User Guidelines' "$home/APPEND_SYSTEM.md" ||
    fail "${name}/append_content" "APPEND_SYSTEM.md does not carry the global guidelines: $(cat "$home/APPEND_SYSTEM.md")"
  assertions=$((assertions + 1))
  [ ! -e "$home/skills" ] ||
    fail "${name}/builtin_skills" "the session still carries a built-in skills tree at $home/skills"
  assertions=$((assertions + 1))
  golden="$repo_root/crates/holosmith-cli/tests/golden/config-default.toml"
  subagent_timeout="$(sed -n 's/^subagent_timeout_ms = //p' "$golden")"
  subagent_checkpoint="$(sed -n 's/^subagent_checkpoint_ms = //p' "$golden")"
  [ -n "$subagent_timeout" ] && [ -n "$subagent_checkpoint" ] ||
    fail "${name}/subagent_golden" "the golden config names no [agent] deadlines: $golden"
  [ -f "$home/extensions/subagent/config.json" ] ||
    fail "${name}/subagent_config" "the delegation extension's config was not written at $home/extensions/subagent/config.json"
  assertions=$((assertions + 1))
  grep -qF "\"timeoutMs\": $subagent_timeout" "$home/extensions/subagent/config.json" ||
    fail "${name}/subagent_timeout" "the extension's config does not carry this machine's timeoutMs ($subagent_timeout): $(cat "$home/extensions/subagent/config.json")"
  assertions=$((assertions + 1))
  grep -qF "\"checkpointBeforeDeadlineMs\": $subagent_checkpoint" "$home/extensions/subagent/config.json" ||
    fail "${name}/subagent_checkpoint" "the extension's config does not carry this machine's checkpointBeforeDeadlineMs ($subagent_checkpoint): $(cat "$home/extensions/subagent/config.json")"
  assertions=$((assertions + 1))
  # The launch line, so a failed launch is diagnosable from the data root.
  [ -f "$log" ] || fail "${name}/log" "there is no session.log at $log"
  grep -qF "launched $image" "$log" ||
    fail "${name}/launch_line" "the launch line is missing or does not name the image: $(cat "$log")"
  assertions=$((assertions + 1))
  grep -qF 'project trust approved' "$log" ||
    fail "${name}/trust" "the launch line does not record the trust decision: $(cat "$log")"
  assertions=$((assertions + 1))
  # The argv's delegation words are the image's answer, so this asks the image the same question the backend asks and
  # asserts the shape it found: an image carrying `pi-subagents` gets `-e <path>`, an image without it gets neither word
  # (`pi-agent:local` is the second kind, and pi *refuses to start* on an `-e` naming a path that is not there). The
  # launch line says which of the two it was, which is the fact an operator has when a session has no delegation tool.
  if image_has_subagents "$image"; then
    extension=",\"-e\",\"$subagents_in_image\""
    words="-e $subagents_in_image "
    delegation="subagents present"
  else
    extension=""
    words=""
    delegation="subagents absent"
  fi
  grep -qF "pi $(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION), $delegation" "$log" ||
    fail "${name}/delegation" "the launch line does not record whether the image carries the delegation extension ($delegation): $(cat "$log")"
  assertions=$((assertions + 1))

  # The container really is this build's helper on a terminal, attached, with the session's agent directory in its
  # environment.
  docker inspect --format '{{.State.Running}}' "$(session_container_name "$id")" 2>/dev/null | grep -qx true ||
    fail "${name}/container" "the session's container is not running"
  assertions=$((assertions + 1))
  # The container's main process is the helper, and the words after it are pi's own (ADR-0137): the vector is asserted
  # whole, in both shapes. The JSON says what the vector *is* — its elements, their count and their order, and an empty
  # element would show up as `""` — and the words say the same thing in the form the ADR names. The first word is the
  # helper at the path its read-only mount binds, which is the artifact a machine runs.
  local cmd0 launch_json launch_words
  cmd0="$(docker inspect --format '{{index .Config.Cmd 0}}' "$(session_container_name "$id")" 2>/dev/null || true)"
  [ -f "$cmd0" ] && [ "$(basename "$cmd0")" = holosmith ] ||
    fail "${name}/cmd" "the container's main process is not the helper this build mounted: '$cmd0'"
  assertions=$((assertions + 1))
  resource_args=",\"--skill\",\"$home/resources/skills/0\",\"--prompt-template\",\"$home/resources/prompts/0\""
  resource_words="--skill $home/resources/skills/0 --prompt-template $home/resources/prompts/0"
  launch_json="$(docker inspect --format '{{json .Config.Cmd}}' "$(session_container_name "$id")" 2>/dev/null || true)"
  check "${name}/cmd_vector" \
    "[\"$cmd0\",\"pty\",\"--protocol\",\"1\",\"--\",\"pi\",\"--approve\",\"--continue\"$extension,\"--model\",\"claude-sonnet-4.5\",\"--thinking\",\"high\"$resource_args]" \
    "$launch_json"
  # `docker inspect --format` ends its template's output with a newline of its own and `{{println .}}` has already ended
  # each element, so the capture carries one **empty last line**; `paste` joins what is left with one space and adds no
  # separator of its own, so nothing here produces a trailing space and then strips it back. (An element that really
  # was empty would be dropped by `sed` here — which is why the vector above is asserted too.)
  launch_words="$(docker inspect --format '{{range .Config.Cmd}}{{println .}}{{end}}' "$(session_container_name "$id")" 2>/dev/null |
    tail -n +2 | sed '/^$/d' | paste -sd ' ' -)"
  check "${name}/cmd_words" "pty --protocol 1 -- pi --approve --continue ${words}--model claude-sonnet-4.5 --thinking high ${resource_words}" "$launch_words"
  # The two configured host directories are real read-write bind mounts at their indexed targets.
  session_mounts="$(docker inspect --format '{{range .Mounts}}{{.Source}}|{{.Destination}}|{{.RW}}{{println}}{{end}}' "$(session_container_name "$id")" 2>/dev/null || true)"
  for expected_mount in "$host_skills|$home/resources/skills/0|true" "$host_prompts|$home/resources/prompts/0|true"; do
    printf '%s\n' "$session_mounts" | grep -qxF "$expected_mount" ||
      fail "${name}/resource_mount" "the session does not bind $expected_mount read-write: $session_mounts"
    assertions=$((assertions + 1))
  done
  docker inspect --format '{{json .Config.Env}}' "$(session_container_name "$id")" 2>/dev/null |
    grep -qF "PI_CODING_AGENT_DIR=$home" ||
    fail "${name}/env" "the agent directory is not in the container's environment"
  assertions=$((assertions + 1))

  # The exit classifier's third row, from the artifact: removing the container out from under the server ends
  # the attached process, and the row becomes `error` with the exit code and the last thing the terminal drew.
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
  body=""
  for _ in $(seq 1 300); do
    fetch "${name}_crashed" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_crashed/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_crashed.body")"
    case "$body" in
      *'"status":"error"'*) break ;;
    esac
    sleep 0.1
  done
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "${name}_crashed/status" "the removed container did not leave an error row: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"reason":null' &&
    fail "${name}_crashed/reason" "the crash recorded no reason: $body"
  assertions=$((assertions + 1))

  # The delete takes the row, the event log, the worktree and the session's own directory.
  fetch "${name}_delete" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_delete/no_answer" "DELETE did not answer"
  expect_status "${name}_delete" "$(answer "${name}_delete")" 202
  # The removal is a background task (the 202 promised it), so the row is polled for its 404 rather than
  # asserted once: a `deleting` row answers 200 and is not a failure.
  local gone=""
  for _ in $(seq 1 300); do
    fetch "${name}_gone" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_gone/no_answer" "GET /api/sessions/$id did not answer"
    gone="$(answer "${name}_gone" | sed -n '1s/^HTTP\/1\.[01] \([0-9][0-9][0-9]\).*/\1/p')"
    [ "$gone" = "404" ] && break
    sleep 0.1
  done
  check "${name}_gone/status" "404" "$gone"
  if docker container inspect "$(session_container_name "$id")" >/dev/null 2>&1; then
    fail "${name}/container_left" "the delete left the container behind"
  fi
  assertions=$((assertions + 1))
  if docker network inspect "$(session_network_name "$id")" >/dev/null 2>&1; then
    fail "${name}/network_left" "the delete left the network behind"
  fi
  assertions=$((assertions + 1))
  [ ! -d "$projects/.worktrees/$id" ] ||
    fail "${name}/worktree_left" "the delete left the worktree at $projects/.worktrees/$id"
  assertions=$((assertions + 1))
  [ ! -d "$data/sessions/$id" ] ||
    fail "${name}/session_dir_left" "the delete left the session's own directory at $data/sessions/$id"
  assertions=$((assertions + 1))
  check "$name/registrations" "1" \
    "$(git -C "$repo" worktree list --porcelain | grep -c '^worktree ' || true)"
  docker_session_id=""

  # Its server is left running: `phase_controller` stops whatever is up after the last case.
  rm -rf "$root"
}

# terminal_record_of <database> <session id> <marker>: what the machine's own database holds of one session's
# recorded terminal output, as five `key=value` lines — the row count, whether the seqs strictly increase, whether
# `marker` is in the concatenation of the bytes, the session's chunk counter, and the newest row's seq.
#
# python3's stdlib `sqlite3` over a read-only URI, which is how `drain_row` reads a live database too; a database a
# running `serve` holds is readable this way (WAL). A case that needs it SKIPs without python3 rather than guessing.
terminal_record_of() {
  python3 - "$1" "$2" "$3" <<'PY'
import sqlite3, sys
database, session, marker = sys.argv[1], sys.argv[2], sys.argv[3]
connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
rows = list(connection.execute(
    "select seq, bytes from terminal_chunks where session_id = ? order by seq", (session,)))
seqs = [seq for seq, _ in rows]
recorded = b"".join(bytes for _, bytes in rows)
counter = connection.execute(
    "select last_chunk_seq from sessions where id = ?", (session,)).fetchone()
print(f"rows={len(rows)}")
print("increasing=" + ("yes" if all(a < b for a, b in zip(seqs, seqs[1:])) else "no"))
print("marker=" + ("yes" if marker.encode() in recorded else "no"))
print(f"counter={counter[0] if counter else 'none'}")
print(f"newest={seqs[-1] if seqs else 'none'}")
PY
}

# the proof from the artifact that a session's terminal output is durable: a real container's pi prints a known
# string with **no pane ever attached**, and the machine's own database holds it afterwards — rows for that session,
# seqs strictly increasing, the chunk counter agreeing with the newest row, and the concatenation of the bytes
# containing what pi printed. Then the delete removes them, which is what "kept until the session is deleted" means
# (ADR-0140).
#
# A real session's `pi` is whatever its image supplies, so the image is this case's own: the base image plus one layer
# that puts a shell script at `/usr/local/bin/pi`. The script answers `--version` with the pinned version — the launch
# asserts that against `compose.yaml's HOLOSMITH_PI_VERSION`, which this file reads rather than repeats — and otherwise prints the marker and
# waits, so the session is still running when the rows are read. Nothing here needs a provider key or the network: the
# container prints and sleeps.
#
# Its root is under `target/` because it is a mount source (a `mktemp -d` under a tmpfs `/tmp` is an empty directory
# the daemon cannot see, not an error), and its sockets are `start_controller`'s own under `$WORK`.
case_terminal_chunks() {
  # daemon-only: the bytes a container's pty produced, recorded as the terminal's chunks
  local name=case_terminal_chunks body id base image root projects repo data record rows counter newest
  local marker='holosmith verify: the terminal drew this line'
  base="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  root="$repo_root/target/verify-terminal-$$"
  projects="$root/projects"
  repo="$projects/holosmith"
  data="$root/data"
  image="hs-verify-terminal:$$"
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  if ! docker image inspect "$base" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s to build the stand-in pi from (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$base"
    return 0
  fi
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to read app.db\n' "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/image" "$repo" || fail "$name/mkdir" "could not create $root"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  cat >"$root/image/pi" <<PI
#!/bin/sh
if [ "\$1" = "--version" ]; then
  printf '%s\\n' '$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)'
  exit 0
fi
printf '%s' '$marker'
sleep 20
exit 0
PI
  chmod 0644 "$root/image/pi"
  # `USER root` before the `COPY`, because a base image may run as an unprivileged user (`pi-agent:local` is `node`)
  # and `docker build` honours it: a `COPY` into `/usr/local/bin` as that user is a permission denied at build time,
  # not at run time. It decides nothing about who runs a session — the session's own `docker run` passes
  # `--user <uid>:<gid>` — and the `USER` line adds no layer.
  printf 'FROM %s\nUSER root\nCOPY pi /usr/local/bin/pi\nRUN chmod 0755 /usr/local/bin/pi\n' "$base" \
    >"$root/image/Dockerfile"
  docker build --quiet --tag "$image" "$root/image" >"$WORK/terminal-image.log" 2>&1 ||
    fail "$name/image" "could not build $image from $base: $(tail -n 5 "$WORK/terminal-image.log")"
  # The tag exists from this line on, so the EXIT trap is what removes it if a later step fails — `fail` exits, and a
  # tag named for a pid nothing will reuse is the orphan that leaves.
  scratch_image="$image"
  # The image is the session's, and so is every limit: `idle_stop_min = 0` because this boot lasts seconds and a
  # sweeper would only be noise.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\ncontainer_cpus = 1\ncontainer_memory_mb = 512\ncontainer_pids = 128\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$image" >"$WORK/config-terminal.toml"
  start_controller "$WORK/config-terminal.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-terminal-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"

  for _ in $(seq 1 300); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF '"status":"idle"' ||
    fail "${name}_row/status" "the session did not become idle with the stand-in pi: $body"
  assertions=$((assertions + 1))

  # No WebSocket was opened anywhere above: these rows are what the reader recorded with nobody looking, which is the
  # whole fact this case exists for. Polled because the recording is its own thread — a read taken the instant the row
  # says `idle` can be a commit behind.
  rows=0
  record=""
  for _ in $(seq 1 50); do
    record="$(terminal_record_of "$data/app.db" "$id" "$marker")" ||
      fail "$name/read" "could not read $data/app.db"
    rows="$(printf '%s\n' "$record" | sed -n 's/^rows=//p')"
    [ "${rows:-0}" -gt 0 ] && break
    sleep 0.1
  done
  check "$name/rows" "yes" "$([ "${rows:-0}" -gt 0 ] && echo yes || echo no)"
  check "$name/increasing" "yes" "$(printf '%s\n' "$record" | sed -n 's/^increasing=//p')"
  check "$name/marker" "yes" "$(printf '%s\n' "$record" | sed -n 's/^marker=//p')"
  counter="$(printf '%s\n' "$record" | sed -n 's/^counter=//p')"
  newest="$(printf '%s\n' "$record" | sed -n 's/^newest=//p')"
  check "$name/counter" "$newest" "$counter"

  # The delete is the only thing that removes them: the session's row and its recorded output go in one transaction,
  # which is what makes "kept until the session is deleted" true by construction (ADR-0140).
  remove_session "${name}_removed" "$id" force
  docker_session_id=""
  record="$(terminal_record_of "$data/app.db" "$id" "$marker")" ||
    fail "$name/read_after" "could not read $data/app.db after the delete"
  check "$name/deleted" "0" "$(printf '%s\n' "$record" | sed -n 's/^rows=//p')"

  # Its server is left running: `phase_controller` stops whatever is up after the last case. A `stop_controller` here would
  # empty `controller_pid`, and the next case's own `stop_controller` — every booting case starts by stopping the one before it
  # — would then signal nothing, which is a `FAIL serve/sigterm` about a server this case already stopped.
  docker image rm --force "$image" >/dev/null 2>&1 || true
  scratch_image=""
  rm -rf "$root"
}

# pane_client: the WebSocket client every step of `case_terminal_pane` speaks through, written once into `$WORK` and
# imported by each step.
#
# A function rather than an inline heredoc per step, because the framing is **one** idea and four connections use it:
# a second copy of the mask, the three length forms and the close frame is a second thing to be wrong. What each step
# keeps is its own reading of the bytes — the assertions stay in the shell, in `key value` lines a step prints and
# `check` compares — several round trips of one hand-written codec (`tests/terminal.rs` carries the same codec
# test-side rather than as a dev-dependency, ADR-0138).
#
# A pane is one WebSocket per pane of one session: a **binary** message down is bytes the pty receives, a binary
# message up is bytes it drew, and a **text** message is a frame — the pane's grid upward (ADR-0139), and downward the
# `{"seq": n}` that names the bytes before it (ADR-0180). Client frames are masked and server frames are not, as the
# protocol says; a close frame is read as the pane's end rather than as bytes.
pane_client() {
  cat >"$WORK/pane.py" <<'PYPANE'
"""One pane, spoken by hand: the framing `case_terminal_pane` measures a session's terminal through."""
import base64
import json
import os
import socket
import struct
import time

GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
CONTINUATION, TEXT, BINARY, CLOSE = 0x0, 0x1, 0x2, 0x8

class Refused(Exception):
    """The handshake was answered with ADR-0008's envelope instead of 101."""

    def __init__(self, head):
        super().__init__(head.split(b"\r\n")[0].decode())
        self.head = head

    @property
    def body(self):
        return self.head.split(b"\r\n\r\n", 1)[-1].decode(errors="replace")

class Pane:
    """One connection to one session's terminal, and the grid it reports."""

    def __init__(self, port, session, origin, since=None):
        key = base64.b64encode(os.urandom(16)).decode()
        self.socket = socket.create_connection(("127.0.0.1", port), timeout=20.0)
        self.buffer = b""
        # The seqs the frames named, in order: the record's own marks, so a pane can resume from the last one it drew.
        self.marks = []
        # A pane that has drawn some of the record asks for the rest rather than for the table again (ADR-0180).
        resume = "" if since is None else "?since=%d" % since
        self.socket.sendall((
            f"GET /api/sessions/{session}/terminal{resume} HTTP/1.1\r\n"
            f"Host: 127.0.0.1:{port}\r\n"
            f"Origin: {origin}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            f"Sec-WebSocket-Key: {key}\r\n\r\n"
        ).encode())
        deadline = time.monotonic() + 20.0
        while b"\r\n\r\n" not in self.buffer:
            if time.monotonic() > deadline:
                raise SystemExit("the handshake never finished")
            chunk = self.socket.recv(4096)
            if not chunk:
                raise SystemExit("the socket closed during the handshake")
            self.buffer += chunk
        head, self.buffer = self.buffer.split(b"\r\n\r\n", 1)
        self.status = head.split(b"\r\n")[0].decode()
        if not self.status.startswith("HTTP/1.1 101"):
            raise Refused(head)

    def _take(self, count):
        while len(self.buffer) < count:
            chunk = self.socket.recv(65536)
            if not chunk:
                raise EOFError("the pane's socket closed")
            self.buffer += chunk
        taken, self.buffer = self.buffer[:count], self.buffer[count:]
        return taken

    def _send(self, opcode, payload):
        # A read's bound is the read's: a write is not this socket's slow direction, and a send inherited a 50 ms
        # timeout from whatever `drawn` left behind is a keystroke that fails on a busy socket.
        self.socket.settimeout(20.0)
        mask = os.urandom(4)
        masked = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
        length = len(payload)
        if length < 126:
            header = struct.pack("!BB", 0x80 | opcode, 0x80 | length)
        elif length < 65536:
            header = struct.pack("!BBH", 0x80 | opcode, 0x80 | 126, length)
        else:
            header = struct.pack("!BBQ", 0x80 | opcode, 0x80 | 127, length)
        self.socket.sendall(header + mask + masked)

    def type(self, text):
        """Bytes the terminal receives: what an operator's keyboard would send."""
        self._send(BINARY, text.encode())

    def report(self, cols, rows):
        """This pane's grid, as the one control frame this channel has (ADR-0139)."""
        self._send(TEXT, ('{"cols":%d,"rows":%d}' % (cols, rows)).encode())

    def close(self, code=1000, reason=b""):
        self._send(CLOSE, struct.pack("!H", code) + reason)

    def drawn(self, seconds, until=None):
        """What the terminal drew, for `seconds` or until `until` appears in it.

        Returns `(bytes, close)`: `close` is `None`, or the close frame's payload — two bytes of code and then the
        reason, which is how a pane is ended when the session's terminal has ended (ADR-0140).
        """
        drawn, close, held, held_opcode = b"", None, b"", None
        # The bytes that satisfied `until` are half a pair: every binary frame down is followed by the `{"seq": n}`
        # frame naming it, so stopping on the bytes would leave that frame in the socket and `marks` a seq behind what
        # the pane was handed. The reader therefore stops on the frame, not on the message before it.
        pair_awaited = False
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            self.socket.settimeout(max(0.05, deadline - time.monotonic()))
            try:
                head = self._take(2)
            except (EOFError, socket.timeout):
                break
            final, opcode = head[0] & 0x80, head[0] & 0x0F
            if head[1] & 0x80:
                raise SystemExit("the server masked a frame, and a server's frames are never masked")
            length = head[1] & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._take(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._take(8))[0]
            payload = self._take(length) if length else b""
            if opcode == CONTINUATION:
                held += payload
                if not final:
                    continue
                opcode, payload, held = held_opcode, held, b""
            elif not final:
                held_opcode, held = opcode, payload
                continue
            if opcode == CLOSE:
                close = payload
                break
            if opcode == TEXT:
                # The seq frame that names the bytes sent before it: the mark a resume is read from (ADR-0180). It is
                # recorded rather than accumulated, because this method's subject is what the terminal drew.
                self.marks.append(int(json.loads(payload.decode())["seq"]))
                if pair_awaited:
                    break
                continue
            if opcode == BINARY:
                drawn += payload
                if until is not None and until in drawn:
                    pair_awaited = True
        return drawn, close

    def settle(self, quiet=0.6):
        """Everything this pane is handed before the stream goes quiet, which is the record a reconnect opens on.

        A step that asks about what happens *next* reads this first: the replay is the whole recorded screen
        (ADR-0140), so a needle the record already carried would answer a later question with an earlier fact.
        """
        collected, close = b"", None
        while True:
            part, close = self.drawn(quiet)
            collected += part
            if close is not None or not part:
                return collected, close

def size(pane, expect=None, tries=20):
    """The grid the terminal reports, read **through the pty** and not from anything Holosmith keeps.

    `stty size` is typed at the pane, so the program on the other end of the pty asks the kernel for its winsize and
    prints the answer: the one reader of the grid that cannot be reading a server's own bookkeeping. Retried until
    it is `expect`, because a resize crosses a socket, a registry and a frame before it reaches the terminal.
    """
    seen = ""
    for _ in range(tries):
        pane.type("stty size\n")
        drawn, _ = pane.drawn(0.5)
        for line in drawn.replace(b"\r", b"").split(b"\n"):
            words = line.decode(errors="replace").split()
            if len(words) == 2 and all(word.isdigit() for word in words):
                seen = " ".join(words)
        if expect is None or seen == expect:
            return seen
    return seen
PYPANE
}

# A session's terminal, driven from the artifact at the pane's own channel: a real container on this machine's
# daemon, a pty inside it, and bytes both ways (ADR-0138, ADR-0144). Six groups of fact, and each is read back from
# **the terminal** rather than from Holosmith's own bookkeeping:
#
# - **both directions, on one pane.** A known string typed at the pane comes back in what the terminal drew — the
#   pty's own echo of what it received — and the shell command that string is moves the answer with it, so what comes
#   back a second time is a program's output in the container and not an echo;
# - **a resize**, read with `stty size` through the pty: the pane reports a grid as a text message, and what answers
#   is the kernel's winsize for that pty;
# - **a replay**: the pane closes, a new one opens, and the marker written before the reconnect is in the bytes the
#   new pane is handed, because a pane opens on the session's whole recorded screen (ADR-0140);
# - **a resume**: a pane that names the last seq it drew is handed only what the terminal drew after it, and the frame
#   that names what it does draw moves its mark past the one it asked from (ADR-0180);
# - **two panes at two widths**: the session's grid is the per-dimension minimum over the panes that reported
#   (ADR-0139), so the wider pane writes the narrower grid and both still see one terminal — what the narrow pane
#   types, the wide one reads — and when the narrow one leaves the survivor gets its own grid back;
# - **the empty states**: an evicted session's container goes, and a pane opened afterwards is handed the recorded
#   screen and then closed with the code and sentence that say the terminal has ended; `resume` gives the pane back.
#
# What it is not: a browser. No emulator is in this case, so "the screen" is nobody's measurement here — the bytes
# are, and so is the grid the kernel was told (ADR-0144).
#
# The stand-in `pi` is an image this case builds from the machine's own base: a real session's `pi` is whatever the
# image supplies, so this case supplies one that answers `--version` with `compose.yaml's HOLOSMITH_PI_VERSION` (this file reads the pin rather
# than repeating it) and then **runs what is typed at it** on the pty. That is what makes `stty size` a question about
# the terminal rather than about the product: the shell on the other end of the pty answers it. No provider key and no
# network is needed, because the typed lines are shell commands.
#
# It boots its own server, like `case_terminal_chunks`: `base_image` is a config key, and the shared boot must keep the
# machine's own so its creates are not built on this case's stand-in. Its root is under `target/` because it is a mount
# source (a `mktemp -d` under a tmpfs `/tmp` is an empty directory the daemon cannot see, not an error), and its socket
# is `start_controller`'s own under `$WORK` — never under this checkout, whose path alone can overrun AF_UNIX's cap
# (AGENTS.md).
case_terminal_pane() {
  # daemon-only: a pane on a real pty in a container — typed bytes, a resize, a replay
  local name=case_terminal_pane base image root projects repo data id second body gone
  base="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  root="$repo_root/target/verify-terminal-pane-$$"
  projects="$root/projects"
  repo="$projects/holosmith"
  data="$root/data"
  image="hs-verify-pane:$$"
  # The socket budget first, because it is the one guard a deep checkout fails and it costs nothing: `start_controller`
  # binds its admin socket under `$WORK`, so a work dir this deep is a machine where the case cannot measure its
  # fact — a SKIP naming the bytes and the cap, not a FAIL naming a missing socket.
  unix_socket_fits "$name" "$WORK/data/run/drain.sock" || return 0
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  if ! docker image inspect "$base" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s to build the stand-in pi from (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$base"
    return 0
  fi
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak the pane'"'"'s WebSocket (tests/terminal.rs speaks it against the real App)\n' \
      "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/image" "$repo" || fail "$name/mkdir" "could not create $root"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  # The stand-in pi: a shell on the pty. Its banner is the first bytes the launch waits for — a program that printed
  # nothing would leave the session `starting` — and after it every line typed at the terminal is *run*, which is what
  # lets the case ask the terminal for its grid with `stty size`.
  cat >"$root/image/pi" <<PI
#!/bin/sh
if [ "\$1" = "--version" ]; then
  printf '%s\\n' '$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)'
  exit 0
fi
printf 'the pane terminal is open\\r\\n'
while IFS= read -r line; do
  eval "\$line" 2>&1
done
PI
  chmod 0644 "$root/image/pi"
  # `USER root` before the `COPY`, for `case_terminal_chunks`'s reason: a base image may run as an unprivileged user
  # and `docker build` honours it, so a `COPY` into `/usr/local/bin` as that user is a permission denied at build time.
  printf 'FROM %s\nUSER root\nCOPY pi /usr/local/bin/pi\nRUN chmod 0755 /usr/local/bin/pi\n' "$base" \
    >"$root/image/Dockerfile"
  docker build --quiet --tag "$image" "$root/image" >"$WORK/terminal-pane-image.log" 2>&1 ||
    fail "$name/image" "could not build $image from $base: $(tail -n 5 "$WORK/terminal-pane-image.log")"
  scratch_image="$image"
  # The image is the session's, and so is every limit: `idle_stop_min = 0` because this boot lasts seconds and a
  # sweeper would only be noise.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\ncontainer_cpus = 1\ncontainer_memory_mb = 512\ncontainer_pids = 128\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$image" >"$WORK/config-terminal-pane.toml"
  start_controller "$WORK/config-terminal-pane.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-terminal-pane-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_idle_docker "${name}_idle" "$id"

  pane_client
  # ---- both directions, and a resize the terminal itself answers ------------------------------------------------
  # One pane, opened on a session a real `docker run` made. Every `key value` line below is a fact about the pty:
  # what it echoed, what the program on it printed, and what the kernel says its grid is.
  python3 - "$WORK" "$port" "$id" "$control_origin" >"$WORK/pane-open.txt" 2>&1 <<'PY' ||
import sys
sys.path.insert(0, sys.argv[1])
import pane

one = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4])
print("handshake " + one.status)
# The record a fresh session already has is the banner the launch waited for, so this reads it and gets out of the
# way of what the case types next.
first, _ = one.settle()
print("banner " + ("yes" if b"the pane terminal is open" in first else "no"))
# A known string, and a command the string is: the pty echoes what it received, and the shell the input reached
# prints `HOLO-MARK-42`. Two facts from one write — the bytes went in, and the container's program moved the answer.
one.type("echo HOLO-MARK-$((6*7))\n")
drawn, _ = one.drawn(20.0, until=b"HOLO-MARK-42")
print("echoed " + ("yes" if b"HOLO-MARK-$((6*7))" in drawn else "no"))
print("computed " + ("yes" if b"HOLO-MARK-42" in drawn else "no"))
# The resize: a grid reported as the one control frame, and read back with `stty size` run by the program on the pty.
one.report(100, 30)
print("grid " + pane.size(one, expect="30 100"))
one.close()
PY
    fail "$name/pane" "the pane's first connection failed: $(cat "$WORK/pane-open.txt")"
  check "$name/handshake" "HTTP/1.1 101 Switching Protocols" "$(sed -n 's/^handshake //p' "$WORK/pane-open.txt")"
  check "$name/banner" yes "$(sed -n 's/^banner //p' "$WORK/pane-open.txt")"
  check "$name/echoed" yes "$(sed -n 's/^echoed //p' "$WORK/pane-open.txt")"
  check "$name/computed" yes "$(sed -n 's/^computed //p' "$WORK/pane-open.txt")"
  check "$name/grid" "30 100" "$(sed -n 's/^grid //p' "$WORK/pane-open.txt")"

  # ---- the replay, and two panes at two widths ------------------------------------------------------------------
  # The first connection is gone, so this is a reconnect: what it is handed before it says anything is the record,
  # and the marker typed above is in it. Then the **narrow** pane reports its grid first and the wide one reports
  # after it, so the `12 40` the pty answers is only the per-dimension minimum over the panes that reported — a grid
  # that took the newest report would answer `40 120`. The wide pane, the one that has to letterbox, reads that
  # minimum back from the pty, reads what the narrow pane typed, and gets its own grid back when the narrow pane
  # leaves.
  python3 - "$WORK" "$port" "$id" "$control_origin" >"$WORK/pane-two.txt" 2>&1 <<'PY' ||
import sys
sys.path.insert(0, sys.argv[1])
import pane

big = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4])
replayed, _ = big.settle()
print("replayed " + ("yes" if b"HOLO-MARK-42" in replayed else "no"))
small = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4])
small.settle()
small.report(40, 12)
big.report(120, 40)
# The per-dimension minimum over the panes that reported, written by the wider pane and answered by the kernel. The
# narrower grid went in first, so `12 40` is what a minimum answers and `40 120` is what "the newest report wins"
# would.
print("smallest " + pane.size(big, expect="12 40"))
# One pty and two panes: what the narrow one types, the wide one reads, which is the loser's screen still coherent.
small.type("echo TWO-PANES-$((5+5))\n")
shared, _ = big.drawn(20.0, until=b"TWO-PANES-10")
print("shared " + ("yes" if b"TWO-PANES-10" in shared else "no"))
small.close()
print("restored " + pane.size(big, expect="40 120"))
big.close()
# The resume: the pane above asked for the whole record and was told the seq it reached with every page; a pane that
# names the last of those is handed what came after it and nothing before it (ADR-0180). What it must not see again
# is the record's beginning — the launch's banner, or the marker typed at the first pane.
resumed = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4], since=big.marks[-1])
quiet, _ = resumed.drawn(1.0)
print("resumed_quiet " + ("no" if b"HOLO-MARK-42" in quiet or b"the pane terminal is open" in quiet else "yes"))
resumed.type("echo RESUMED-$((3+4))\n")
after, _ = resumed.drawn(20.0, until=b"RESUMED-7")
print("resumed_next " + ("yes" if b"RESUMED-7" in after else "no"))
print("resumed_mark " + ("yes" if resumed.marks and resumed.marks[-1] > big.marks[-1] else "no"))
resumed.close()
PY
    fail "$name/panes" "the reconnect and the two-pane step failed: $(cat "$WORK/pane-two.txt")"
  check "$name/replayed" yes "$(sed -n 's/^replayed //p' "$WORK/pane-two.txt")"
  check "$name/smallest" "12 40" "$(sed -n 's/^smallest //p' "$WORK/pane-two.txt")"
  check "$name/shared" yes "$(sed -n 's/^shared //p' "$WORK/pane-two.txt")"
  check "$name/restored" "40 120" "$(sed -n 's/^restored //p' "$WORK/pane-two.txt")"
  check "$name/resumed_quiet" yes "$(sed -n 's/^resumed_quiet //p' "$WORK/pane-two.txt")"
  check "$name/resumed_next" yes "$(sed -n 's/^resumed_next //p' "$WORK/pane-two.txt")"
  check "$name/resumed_mark" yes "$(sed -n 's/^resumed_mark //p' "$WORK/pane-two.txt")"

  # ---- the empty states: a stopped session's pane, and the pane `resume` gives back --------------------------------
  # A second create at the cap of one evicts the first, which is the one request in the API that stops a session: its
  # container goes, so its terminal ends, and a pane opened afterwards is answered with the screen it drew and then
  # closed (ADR-0140).
  fetch_body "${name}_second" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-terminal-pane-2" ||
    fail "${name}_second/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_second" "$(answer "${name}_second")" 202
  body="$(cat "$WORK/responses/${name}_second.body")"
  second="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$second" ] || fail "${name}_second/id" "the response names no id: $body"
  docker_second_session_id="$second"
  wait_for_stopped_id "${name}_evicted" "$id"
  printf '%s\n' "$(cat "$WORK/responses/${name}_evicted.body")" | grep -qF '"status_reason":"evicted"' ||
    fail "${name}_evicted/reason" "the eviction recorded no reason: $(cat "$WORK/responses/${name}_evicted.body")"
  assertions=$((assertions + 1))
  # The stop is a task of its own that runs *after* the row moves (ADR-0024's ordering), so a row that says
  # `stopped` is not yet a promise that the container has gone: the name is polled, like every other fact this gate
  # reads that a background task writes.
  gone=no
  for _ in $(seq 1 300); do
    if ! docker container inspect "$(session_container_name "$id")" >/dev/null 2>&1; then
      gone=yes
      break
    fi
    sleep 0.1
  done
  check "$name/evicted/container_gone" yes "$gone"
  # The pane on a terminal that has ended: it is handed the record — the screen the session drew, marker and all —
  # and then closed with the one code and sentence that say so (ADR-0140). That is the empty state, and it is
  # deliberately not `no_terminal`: that code is a session whose terminal never launched at all, while a stopped
  # session's screen is kept until the session is deleted, so the pane that asks for it is answered and then ended.
  python3 - "$WORK" "$port" "$id" "$control_origin" >"$WORK/pane-stopped.txt" 2>&1 <<'PY' ||
import sys
sys.path.insert(0, sys.argv[1])
import pane

ended = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4])
drawn, close = ended.drawn(30.0)
print("kept " + ("yes" if b"HOLO-MARK-42" in drawn else "no"))
print("close " + ("" if close is None else "%d %s" % (int.from_bytes(close[:2], "big"), close[2:].decode(errors="replace"))))
PY
    fail "$name/stopped" "the ended terminal's pane could not be read: $(cat "$WORK/pane-stopped.txt")"
  check "$name/stopped/kept" yes "$(sed -n 's/^kept //p' "$WORK/pane-stopped.txt")"
  check "$name/stopped/close" "1000 the session's terminal has ended" \
    "$(sed -n 's/^close //p' "$WORK/pane-stopped.txt")"

  # The slot the second session took (the cap is one) is given back before the resume, so the resume provisions into a
  # free slot rather than evicting the session it would otherwise have to stop — and then
  # the pane is back: a new container, a new pty, and the same two facts about it.
  remove_session "${name}_second_removed" "$second"
  docker_second_session_id=""
  fetch_body "${name}_resume" POST "/api/sessions/$id/resume" '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$id/resume did not answer"
  expect_status "${name}_resume" "$(answer "${name}_resume")" 202
  wait_for_idle_docker "${name}_resumed" "$id"
  python3 - "$WORK" "$port" "$id" "$control_origin" >"$WORK/pane-resumed.txt" 2>&1 <<'PY' ||
import sys
sys.path.insert(0, sys.argv[1])
import pane

again = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4])
again.settle()
again.type("echo HOLO-RESUMED-$((5+5))\n")
drawn, _ = again.drawn(20.0, until=b"HOLO-RESUMED-10")
print("resumed " + ("yes" if b"HOLO-RESUMED-10" in drawn else "no"))
again.close()
PY
    fail "$name/resumed" "the resumed session's pane failed: $(cat "$WORK/pane-resumed.txt")"
  check "$name/resumed" yes "$(sed -n 's/^resumed //p' "$WORK/pane-resumed.txt")"

  # What this case made of the machine, it takes back; its server is left running, for `case_terminal_chunks`'s
  # reason (`phase_controller` stops whatever is up after the last case, and the next booting case stops this one itself).
  remove_session "${name}_removed" "$id" force
  docker_session_id=""
  docker image rm --force "$image" >/dev/null 2>&1 || true
  scratch_image=""
  rm -rf "$root"
}

# the proof from the artifact, now over a live agent: a session reaches `idle`, the container dies from
# under it (the row is `error`, the exit classified), and `POST /resume` brings it back to `idle` with the same
# worktree and a new container. The resume's container step is the path that clears the expected-stop flag
#  and the launch that replaces an exit nobody is waiting for.
#
# Its projects root and data root live under `target/` for `case_agent_launch`'s reason.
case_docker_resume() {
  # daemon-only: a real container is removed and started again, with the pty the launch made
  local name=case_docker_resume body id image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-resume-$$" projects="$repo_root/target/verify-resume-$$/projects"
  local repo="$repo_root/target/verify-resume-$$/projects/holosmith"
  local data="$repo_root/target/verify-resume-$$/data"
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (case_agent_launch is the same check)\n' "$name"
    return 0
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$image"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$image" >"$WORK/config-resume-agent.toml"
  start_controller "$WORK/config-resume-agent.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-resume-agent-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_idle_docker "${name}_row1" "$id"

  # The container dies from under the server: the attached process ends, and the classifier records an
  # `error` (spec item 6's third row) — which is what makes the resume below a real one.
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
  body=""
  for _ in $(seq 1 300); do
    fetch "${name}_row2" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row2/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row2.body")"
    case "$body" in
      *'"status":"error"'*) break ;;
    esac
    sleep 0.1
  done
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "${name}_row2/status" "the removed container did not leave an error row: $body"
  assertions=$((assertions + 1))

  fetch_body "${name}_resume" POST "/api/sessions/$id/resume" '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$id/resume did not answer"
  expect_status "${name}_resume" "$(answer "${name}_resume")" 202

  # The resume's container step re-creates the network and the container and launches the helper with pi on its
  # terminal again; the row is `idle` only once the terminal has drawn (ADR-0137).
  wait_for_idle_docker "${name}_row3" "$id"
  docker inspect --format '{{.State.Running}}' "$(session_container_name "$id")" 2>/dev/null | grep -qx true ||
    fail "${name}/container" "the resume left no running container"
  assertions=$((assertions + 1))

  # Cleaning up its own session: the gate's cap is one live session, and this case's would otherwise be the
  # next case's eviction victim.
  fetch "${name}_delete" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_delete/no_answer" "DELETE did not answer"
  expect_status "${name}_delete" "$(answer "${name}_delete")" 202
  # The removal is a background task, so it is waited for: removing the case's scratch root underneath it
  # would let the teardown run against paths that are already gone and prove nothing.
  local gone=""
  for _ in $(seq 1 300); do
    fetch "${name}_gone" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_gone/no_answer" "GET /api/sessions/$id did not answer"
    gone="$(answer "${name}_gone" | sed -n '1s/^HTTP\/1\.[01] \([0-9][0-9][0-9]\).*/\1/p')"
    [ "$gone" = "404" ] && break
    sleep 0.1
  done
  check "${name}_gone/status" "404" "$gone"
  # The session's own directory is gone and **stays** gone: this is the case that deletes a *live* session, so
  # it is where the exit the delete provokes would put `session.log` (and with it the directory) back if the
  # backend did not forget the launch first (ADR-0039).
  [ ! -d "$data/sessions/$id" ] ||
    fail "${name}/session_dir_left" "the delete left (or re-created) $data/sessions/$id"
  assertions=$((assertions + 1))
  docker_session_id=""
  # Its server is left running: `phase_controller` stops whatever is up after the last case.
  rm -rf "$root"
}

# A session with a commit on `agent/<id>`, an uncommitted change and a WIP ref a previous release left, deleted from
# the shipped artifact against a real repository. **Every name goes** — the branch, the ref, the worktree and the
# session directory — and the only thing kept is the session's record under `<data>/archive`, which holds
# `session.log` and pi's transcripts, flattened, and no key material.
#
# **The rule is measured here with no daemon at all, and that arm is the case's** (ADR-0188). The worktree step is host
# `git`, so a create on the broker backend under the gate's stand-in makes the branch, the worktree and the row's
# `worktree` column before its container step fails — the stand-in runs no container, so the row ends `error` and the
# case is what a delete takes, not how a session got live. The container is a record in the stand-in's ledger, planted
# for the row, and what the delete is measured to have done to it is the **call** it made by name. What only a daemon
# can add is the live-launch fact the real arm keeps: an attached `docker run` whose exit would otherwise put
# `session.log` — and with it the directory the delete just removed — back (ADR-0039).
#
# **The transcript is this case's own.** Nothing is typed at this session, and pi writes no session file at launch, so
# the case writes the files where pi would have put them (`<pi-home>/sessions/<cwd>--work--/<uuid>.jsonl`) and a second
# one a level deeper, beside a key-carrying `auth.json`. What pi does with a real terminal is `case_terminal_pane`'s
# subject and what an archive of pi's own files holds is `tests/delete.rs`'s; this case's subject is the record a
# delete leaves.
#
# The cleanup is explicit rather than a trap because a gate case that fails should still not leave the next run a
# container to trip over.
case_delete_takes_everything() {
  local name=case_delete_takes_everything body id response head record pi_home level names transcripts
  local image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-keeps-$$" projects="$repo_root/target/verify-keeps-$$/projects"
  local repo="$repo_root/target/verify-keeps-$$/projects/holosmith"
  local data="$repo_root/target/verify-keeps-$$/data"
  local bin="$root/bin" state="$root/docker" sock="$WORK/docker-keeps.sock"
  local worktree branch ref saved_path
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker pre-flight (tests/worktree.rs and tests/delete.rs prove the rule)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$sock" || return 0
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet -b main . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"
  socket_pid="$(fake_docker_ping "$sock")"
  for _ in $(seq 1 100); do
    [ -S "$sock" ] && break
    sleep 0.05
  done
  [ -S "$sock" ] || fail "$name/socket" "the fake daemon socket never appeared"
  fake_docker_bookkeeping "$bin" "$state"
  fake_docker_image "$state" "$image"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$sock" "$image" >"$WORK/config-keeps.toml"
  saved_path="$PATH"
  export PATH="$bin:$PATH" HS_FAKE_DOCKER="$state"
  start_controller "$WORK/config-keeps.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-keeps-work-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  worktree="$projects/.worktrees/$id"
  branch="agent/$id"
  ref="refs/holosmith/wip/$id"
  # The create's steps are a background task's, so the row is what the wait is on. It ends `error` here — the stand-in
  # has no container to attach — and that is the whole of what this case does not need: the worktree step came first.
  wait_for_failed_id "${name}_row" "$id"
  body="$(cat "$WORK/responses/${name}_row.body")"
  printf '%s\n' "$body" | grep -qF "\"worktree\":\"$worktree\"" ||
    fail "${name}/worktree_column" "the row does not name the worktree its step made: $body"
  assertions=$((assertions + 1))
  # The worktree step is the one that ran, and then the provisioner took it back: an undo takes what that provision
  # made, and a container step that failed is a create that never finished (ADR-0029). So the agent's half is put where
  # a live session's would be, by hand — the branch name and the directory the delete derives from this row and its
  # project, which is the same pair the step used.
  git -C "$repo" worktree add --quiet -b "$branch" "$worktree" HEAD ||
    fail "${name}/worktree" "could not make the worktree $worktree"

  # The agent's work, simulated — this case is about what a delete takes, not about what an agent writes:
  # one commit on the branch, one uncommitted change, and the WIP ref a previous release's snapshot would have left.
  printf 'committed\n' >"$worktree/work.txt" || fail "${name}/commit" "could not write in the worktree"
  git -C "$worktree" -c user.name=verify -c user.email=verify@example add work.txt ||
    fail "${name}/commit" "git add did not work in the worktree"
  git -C "$worktree" -c user.name=verify -c user.email=verify@example commit --quiet \
    -m "the agent's commit" || fail "${name}/commit" "git commit did not work in the worktree"
  printf 'uncommitted\n' >"$worktree/tracked.txt"
  head="$(git -C "$worktree" rev-parse HEAD)"
  git -C "$repo" update-ref "$ref" "$head" || fail "${name}/ref" "could not write the WIP ref"
  # The daemon holds a container for this row, as a live create's would have: the stand-in cannot run one, so the
  # record is planted and what the delete is measured to have removed is that record.
  fake_docker_container "$state" "$(session_container_name "$id")" >/dev/null

  # The record's transcript half, written where pi would have put it: pi's own directory level (the container's
  # working directory, `--work--`) and, one level deeper, a second session file — so the flattening is measured
  # rather than asserted. `auth.json` beside them is what the allow-list has to refuse: it holds the session's dummy
  # key and every session's `pi-home` has one. `session.log` is written for the same reason the transcripts are: the
  # launch line a real container writes is the real arm's, and the archive's rule is what this case is about.
  pi_home="$data/sessions/$id/pi-home"
  level="$pi_home/sessions/a4f1--work--"
  mkdir -p "$level/deeper" || fail "${name}/pi_home" "could not make pi's sessions directory"
  printf '%s\n' '{"type":"session","version":3,"id":"9c1e"}' \
    '{"type":"message","role":"user"}' '{"type":"message","role":"assistant"}' \
    >"$level/9c1e.jsonl" || fail "${name}/transcript" "could not write pi's session file"
  printf '%s\n' '{"type":"session","version":3,"id":"7b2d"}' \
    >"$level/deeper/7b2d.jsonl" || fail "${name}/transcript" "could not write the second session file"
  printf '%s\n' '{"key":"sk-dummy"}' >"$pi_home/auth.json" ||
    fail "${name}/pi_home" "could not write the pi-home's auth.json"
  printf 'launch: holosmith pty --protocol 1 -- pi --continue\nexit 0\n' \
    >"$data/sessions/$id/session.log" || fail "${name}/log" "could not write the session's log"

  fetch "${name}_deleted" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_deleted/no_answer" "DELETE /api/sessions/$id did not answer"
  response="$(answer "${name}_deleted")"
  expect_status "${name}_deleted" "$response" 202
  body="$(cat "$WORK/responses/${name}_deleted.body")"
  case "$body" in
    *'"kept"'*) fail "${name}/kept" "the 202 still carries a keep-rule's answer: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  wait_for_gone "${name}_gone" "$id"
  # The daemon was asked to remove the container the row owned, by the name the prefix composes — and its ledger no
  # longer holds it.
  fake_docker_asked "$state" "rm --force $(session_container_name "$id")" ||
    fail "${name}/container/asked" "the delete asked the daemon for no container: $(cat "$state/argv.log")"
  assertions=$((assertions + 1))
  [ ! -f "$state/containers/$(session_container_name "$id")" ] ||
    fail "${name}/container" "the session's container outlived the delete"
  assertions=$((assertions + 1))

  # Every name the session had is gone: the branch with the agent's commit on it, the WIP ref, the worktree and
  # the session's own directory.
  if git -C "$repo" rev-parse --verify --quiet "refs/heads/$branch" >/dev/null; then
    fail "${name}/branch" "the branch outlived the delete: $branch"
  fi
  assertions=$((assertions + 1))
  if git -C "$repo" rev-parse --verify --quiet "$ref" >/dev/null; then
    fail "${name}/ref" "the WIP ref outlived the delete"
  fi
  assertions=$((assertions + 1))
  [ ! -e "$worktree" ] || fail "${name}/worktree" "the worktree is still there: $worktree"
  assertions=$((assertions + 1))
  [ ! -e "$data/sessions/$id" ] || fail "${name}/session_dir" "the session directory is still there"
  assertions=$((assertions + 1))

  # What is left is the record: one directory named for the session, holding `session.log` and pi's transcripts
  # flattened into a single `transcript/` level — pi's working-directory level is a name about the container and it
  # does not reach the corpus — and no file from the pi-home that carries key material.
  record="$(find "$data/archive/holosmith" -mindepth 1 -maxdepth 1 -type d -name "*-$id" 2>/dev/null | head -n 1)"
  [ -n "$record" ] || fail "${name}/archive" "the delete archived no record for the session"
  [ -f "$record/session.log" ] || fail "${name}/log" "the record holds no session.log: $record"
  assertions=$((assertions + 1))
  # The listing, exactly. A `--work--` directory left in the record would be a name from this line.
  names="$(cd "$record" && find . -mindepth 1 -maxdepth 1 | sed 's|^\./||' | sort | tr '\n' ' ')"
  [ "$names" = "session.log transcript " ] ||
    fail "${name}/record" "the record is not the log and one transcript directory: $names"
  assertions=$((assertions + 1))
  transcripts="$(cd "$record/transcript" && find . -mindepth 1 | sed 's|^\./||' | sort | tr '\n' ' ')"
  [ "$transcripts" = "7b2d.jsonl 9c1e.jsonl " ] ||
    fail "${name}/transcript" "the record's transcripts are not two flattened files: $transcripts"
  assertions=$((assertions + 1))
  for forbidden in auth.json models.json models-store.json mcp.json; do
    if [ -e "$record/$forbidden" ] || [ -e "$record/transcript/$forbidden" ]; then
      fail "${name}/key_material" "the record carries $forbidden: $record"
    fi
  done
  assertions=$((assertions + 1))
  # ...and the same names under the whole corpus, which is the tree a later reader opens.
  if find "$data/archive" \( -name 'auth.json' -o -name 'models.json' -o -name 'models-store.json' -o -name 'mcp.json' \) \
    -print 2>/dev/null | grep -q .; then
    fail "${name}/corpus_key_material" "the corpus carries a file that holds the session's key"
  fi
  assertions=$((assertions + 1))

  # The machine as it was found.
  export PATH="$saved_path"
  unset HS_FAKE_DOCKER
  docker_session_id=""
  stop_controller
  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
  rm -rf "$root"
  start_controller

  # The real arm: a **live** session's delete, where the exit the removal provokes is the fact only a daemon has.
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1 &&
    docker image inspect "$image" >/dev/null 2>&1; then
    delete_takes_everything_on_a_daemon "$name" "$image"
  else
    printf 'note %s: no Docker daemon with %s answers, so the delete of a *live* session (and the exit it provokes) was not measured (every name, and the record kept, were)\n' \
      "$name" "$image"
  fi
}

# The real arm: the same delete over a session that reached `idle`, which is where the exit an attached `docker run`
# reports would put back the directory the removal just took if the backend did not forget the launch first (ADR-0039).
delete_takes_everything_on_a_daemon() {
  local name="$1" image="$2" body id response head record pi_home level names transcripts
  local root="$repo_root/target/verify-keeps-$$" projects="$repo_root/target/verify-keeps-$$/projects"
  local repo="$repo_root/target/verify-keeps-$$/projects/holosmith"
  local data="$repo_root/target/verify-keeps-$$/data"
  local worktree branch ref
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet -b main . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$image" >"$WORK/config-keeps.toml"
  start_controller "$WORK/config-keeps.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-keeps-work-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  worktree="$projects/.worktrees/$id"
  branch="agent/$id"
  ref="refs/holosmith/wip/$id"
  wait_for_idle_docker "${name}_row" "$id"

  # The agent's work, simulated — this case is about what a delete takes, not about what an agent writes:
  # one commit on the branch, one uncommitted change, and the WIP ref a previous release's snapshot would have left.
  printf 'committed\n' >"$worktree/work.txt" || fail "${name}/commit" "could not write in the worktree"
  git -C "$worktree" -c user.name=verify -c user.email=verify@example add work.txt ||
    fail "${name}/commit" "git add did not work in the worktree"
  git -C "$worktree" -c user.name=verify -c user.email=verify@example commit --quiet \
    -m "the agent's commit" || fail "${name}/commit" "git commit did not work in the worktree"
  printf 'uncommitted\n' >"$worktree/tracked.txt"
  head="$(git -C "$worktree" rev-parse HEAD)"
  git -C "$repo" update-ref "$ref" "$head" || fail "${name}/ref" "could not write the WIP ref"

  # The record's transcript half, written where pi would have put it: pi's own directory level (the container's
  # working directory, `--work--`) and, one level deeper, a second session file — so the flattening is measured
  # rather than asserted. `auth.json` beside them is what the allow-list has to refuse: it holds the session's dummy
  # key and every session's `pi-home` has one.
  pi_home="$data/sessions/$id/pi-home"
  level="$pi_home/sessions/a4f1--work--"
  mkdir -p "$level/deeper" || fail "${name}/pi_home" "could not make pi's sessions directory"
  printf '%s\n' '{"type":"session","version":3,"id":"9c1e"}' \
    '{"type":"message","role":"user"}' '{"type":"message","role":"assistant"}' \
    >"$level/9c1e.jsonl" || fail "${name}/transcript" "could not write pi's session file"
  printf '%s\n' '{"type":"session","version":3,"id":"7b2d"}' \
    >"$level/deeper/7b2d.jsonl" || fail "${name}/transcript" "could not write the second session file"
  printf '%s\n' '{"key":"sk-dummy"}' >"$pi_home/auth.json" ||
    fail "${name}/pi_home" "could not write the pi-home's auth.json"

  fetch "${name}_deleted" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_deleted/no_answer" "DELETE /api/sessions/$id did not answer"
  response="$(answer "${name}_deleted")"
  expect_status "${name}_deleted" "$response" 202
  body="$(cat "$WORK/responses/${name}_deleted.body")"
  case "$body" in
    *'"kept"'*) fail "${name}/kept" "the 202 still carries a keep-rule's answer: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  wait_for_gone "${name}_gone" "$id"

  # Every name the session had is gone: the branch with the agent's commit on it, the WIP ref, the worktree and
  # the session's own directory.
  if git -C "$repo" rev-parse --verify --quiet "refs/heads/$branch" >/dev/null; then
    fail "${name}/branch" "the branch outlived the delete: $branch"
  fi
  assertions=$((assertions + 1))
  if git -C "$repo" rev-parse --verify --quiet "$ref" >/dev/null; then
    fail "${name}/ref" "the WIP ref outlived the delete"
  fi
  assertions=$((assertions + 1))
  [ ! -e "$worktree" ] || fail "${name}/worktree" "the worktree is still there: $worktree"
  assertions=$((assertions + 1))
  [ ! -e "$data/sessions/$id" ] || fail "${name}/session_dir" "the session directory is still there"
  assertions=$((assertions + 1))

  # What is left is the record: one directory named for the session, holding `session.log` and pi's transcripts
  # flattened into a single `transcript/` level — pi's working-directory level is a name about the container and it
  # does not reach the corpus — and no file from the pi-home that carries key material.
  record="$(find "$data/archive/holosmith" -mindepth 1 -maxdepth 1 -type d -name "*-$id" 2>/dev/null | head -n 1)"
  [ -n "$record" ] || fail "${name}/archive" "the delete archived no record for the session"
  [ -f "$record/session.log" ] || fail "${name}/log" "the record holds no session.log: $record"
  assertions=$((assertions + 1))
  # The listing, exactly. A `--work--` directory left in the record would be a name from this line.
  names="$(cd "$record" && find . -mindepth 1 -maxdepth 1 | sed 's|^\./||' | sort | tr '\n' ' ')"
  [ "$names" = "session.log transcript " ] ||
    fail "${name}/record" "the record is not the log and one transcript directory: $names"
  assertions=$((assertions + 1))
  transcripts="$(cd "$record/transcript" && find . -mindepth 1 | sed 's|^\./||' | sort | tr '\n' ' ')"
  [ "$transcripts" = "7b2d.jsonl 9c1e.jsonl " ] ||
    fail "${name}/transcript" "the record's transcripts are not two flattened files: $transcripts"
  assertions=$((assertions + 1))
  for forbidden in auth.json models.json models-store.json mcp.json; do
    if [ -e "$record/$forbidden" ] || [ -e "$record/transcript/$forbidden" ]; then
      fail "${name}/key_material" "the record carries $forbidden: $record"
    fi
  done
  assertions=$((assertions + 1))
  # ...and the same names under the whole corpus, which is the tree a later reader opens.
  if find "$data/archive" \( -name 'auth.json' -o -name 'models.json' -o -name 'models-store.json' -o -name 'mcp.json' \) \
    -print 2>/dev/null | grep -q .; then
    fail "${name}/corpus_key_material" "the corpus carries a file that holds the session's key"
  fi
  assertions=$((assertions + 1))

  docker_session_id=""
  docker network rm "$(session_network_name "$id")" >/dev/null 2>&1 || true
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
  rm -rf "$root"
  # Its server is left running: `phase_controller` stops whatever is up after the last case.
}

case_reconcile() {
  local name=case_reconcile body id other
  local root="$repo_root/target/verify-reconcile-$$"
  local data="$root/data"
  # python3 is this case's whole instrument now: the `running` row is written by hand (nothing produces one any
  # more, ADR-0147), the crash's two facts are read out of the dead process's own file, and the seq half is read the
  # way `case_exit_classification` reads `expected_stop`. `tests/reconcile.rs` covers all three without it.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to plant the running row and read the database (tests/reconcile.rs covers the rows and the counter)\n' "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$root" || fail "$name/mkdir" "could not create $root"
  printf 'owner = "%s"\nmax_live_sessions = 3\nbackend = "stub"\nidle_stop_min = 0\n' \
    "$owner" >"$WORK/config-reconcile.toml"
  start_controller "$WORK/config-reconcile.toml" "$data"

  # The turn's session, provisioned the way the product provisions one.
  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-reconcile-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  wait_for_idle_id "${name}_idle" "$id"

  # A second session, killed while it is still provisioning: item 7's "any row still in `starting` is either
  # resumed or set to `error`, and never left dangling". The stub spends 200 ms a step, so the kill below lands
  # while this row is `starting` — and the assertion is made *before* the kill, so it cannot pass by luck.
  fetch_body "${name}_create2" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-reconcile-2" ||
    fail "${name}_create2/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create2" "$(answer "${name}_create2")" 202
  body="$(cat "$WORK/responses/${name}_create2.body")"
  other="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$other" ] || fail "${name}_create2/id" "the response names no id: $body"
  fetch "${name}_other" GET "/api/sessions/$other" "Host: 127.0.0.1" ||
    fail "${name}_other/no_answer" "GET /api/sessions/$other did not answer"
  case "$(cat "$WORK/responses/${name}_other.body")" in
    *'"status":"starting"'*) assertions=$((assertions + 1)) ;;
    *) fail "${name}_other/starting" "the second session was not provisioning: $(cat "$WORK/responses/${name}_other.body")" ;;
  esac

  # The `running` row. Nothing in this build moves a row there any more (the prompt route retired with the
  # transcript, ADR-0147), so the state is written by hand: it is the state an **upgraded database** carries — a row
  # a release before this one left mid-turn — and recovering it is exactly what the boot's reconcile is for.
  # `tests/reconcile.rs` plants the same row through the server's own table (`force(..., Status::Running)`).
  set_row_status "$data/app.db" "$id" running || fail "${name}_running" "the row's status was not writable"
  assertions=$((assertions + 1))

  # **The crash**: no drain, no signal handler, no last event. `kill -9` is the story's own word.
  kill -9 "$controller_pid" || fail "${name}/kill" "could not kill the server (pid $controller_pid)"
  wait "$controller_pid" 2>/dev/null || true
  controller_pid=""
  # What the kill left, read out of the dead process's own database — the same read the restart's assertions rest
  # on. Two facts: the row the boot must recover was `running`, and the one it must re-provision was `starting`. The
  # first is now the case's own write rather than a turn's, so it cannot drift; the second is a race with the stub's
  # provisioner and is named here rather than being discovered by a timeout.
  if ! python3 - "$data/app.db" "$id" "$other" >"$WORK/responses/$name.crash" 2>&1 <<'PYCRASH'
import sqlite3, sys
path, turn, provisioning = sys.argv[1:]
rows = dict(sqlite3.connect(path).execute("SELECT id, status FROM sessions").fetchall())
if rows.get(turn) != "running":
    print(f"the row this case wrote as running is {rows.get(turn)} in the file: the write did not land")
    sys.exit(1)
if rows.get(provisioning) != "starting":
    print(f"the provision had finished before the kill landed: {provisioning} was {rows.get(provisioning)}")
    sys.exit(1)
print("ok")
PYCRASH
  then
    fail "$name/crash" "$(cat "$WORK/responses/$name.crash")"
  fi
  assertions=$((assertions + 1))

  # The restart: the shipped artifact again, on the same data root.
  start_controller "$WORK/config-reconcile.toml" "$data"

  # The run is recorded as a reason, not a state: the row comes back `idle` and *says* it was interrupted.
  body=""
  for _ in $(seq 1 300); do
    fetch "${name}_back" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_back/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_back.body")"
    case "$body" in
      *'"status":"idle"'*) break ;;
    esac
    sleep 0.1
  done
  case "$body" in
    *'"status":"idle"'*) assertions=$((assertions + 1)) ;;
    *) fail "${name}_back/status" "the crashed turn's session did not come back idle: $body" ;;
  esac
  case "$body" in
    *'"status_reason":"interrupted"'*) assertions=$((assertions + 1)) ;;
    *) fail "${name}_back/reason" "the restarted row does not carry the recovery's word: $body" ;;
  esac
  case "$body" in
    *'"status":"interrupted"'*)
      fail "${name}_back/state" "interrupted became a state: $body"
      ;;
    *) assertions=$((assertions + 1)) ;;
  esac

  # The row that was `starting` was resumed, and it is idle rather than dangling.
  wait_for_idle_id "${name}_other_idle" "$other"

  # The transition is in the committed log, not only on the row: a reason on a session.status event.
  fetch_sse_until "${name}_log" "/api/sessions/$id/events" '"reason":"interrupted"' "Host: 127.0.0.1" ||
    fail "${name}_log/no_answer" "GET /api/sessions/$id/events did not answer"
  case "$(cat "$WORK/responses/${name}_log.body")" in
    *'"from":"running","to":"starting","step":null,"reason":"interrupted"'*) assertions=$((assertions + 1)) ;;
    *) fail "${name}_log/payload" "the log does not hold the crash transition: $(cat "$WORK/responses/${name}_log.body")" ;;
  esac

  # No row is left claiming a turn is running.
  fetch "${name}_list" GET /api/sessions "Host: 127.0.0.1" ||
    fail "${name}_list/no_answer" "GET /api/sessions did not answer"
  case "$(cat "$WORK/responses/${name}_list.body")" in
    *'"status":"running"'*) fail "${name}_list/running" "a row is still running after the restart" ;;
    *) assertions=$((assertions + 1)) ;;
  esac

  # **V9's seq half**: no duplicate and no missing seq, and the counter is the log's highest.
  if ! python3 - "$data/app.db" "$id" "$other" >"$WORK/responses/$name.seq" 2>&1 <<'PY'
import sqlite3, sys
path, *ids = sys.argv[1:]
db = sqlite3.connect(path)
for session in ids:
    row = db.execute("SELECT last_seq FROM sessions WHERE id = ?", (session,)).fetchone()
    if row is None:
        print(f"{session}: no row")
        sys.exit(1)
    last = row[0]
    seqs = [seq for (seq,) in db.execute(
        "SELECT seq FROM events WHERE session_id = ? ORDER BY seq", (session,)
    )]
    if not seqs:
        print(f"{session}: no committed events")
        sys.exit(1)
    if seqs != list(range(1, len(seqs) + 1)):
        print(f"{session}: the seqs are not 1..n: {seqs}")
        sys.exit(1)
    if last != seqs[-1]:
        print(f"{session}: last_seq {last} is not the highest committed seq {seqs[-1]}")
        sys.exit(1)
print("ok")
PY
  then
    fail "$name/seq" "$(cat "$WORK/responses/$name.seq")"
  fi
  assertions=$((assertions + 1))

  # Its server is left running: `phase_controller` stops whatever is up after the last case, and the next case that
  # needs its own boot stops it.
  rm -rf "$root"
}

# The health payload: exactly five keys (the fourth is the machine's name, and the fifth is whether this machine is
# draining), and the uptime is not predictable, so the assertion is the prefix and the tail (the shape
# tests/http_contract.rs uses — where the whole string is compared, because the counts are what move).
case_health() {
  local name=case_health response content_type body expected
  fetch "$name" GET /api/health "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/health did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  content_type="$(printf '%s\n' "$response" | sed '/^\r$/q' | tr -d '\r' |
    sed -n 's/^[Cc]ontent-[Tt]ype: *//p')"
  check "$name/content_type" "application/json" "$content_type"
  body="$(cat "$WORK/responses/$name.body")"
  expected="{\"name\":\"holosmith\",\"version\":\"$version\",\"uptime_s\":"
  case "$body" in
    "$expected"*',"machine_name":"local","draining":false}')
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/body" "health answered $body"
      ;;
  esac
}

# The schema the artifact reports is the one `version --json` reports, at the data root this run
# gave it. One exact line, because a wrong path means `--data-dir` was ignored and the run would
# have opened /data instead (ADR-0009).
case_schema_version() {
  local name=case_schema_version banner database
  database="$WORK/data/app.db"
  banner="$(grep -m1 '^database ' "$controller_err" || true)"
  check "$name/banner" "database $database schema $schema_version" "$banner"
  [ -f "$database" ] ||
    fail "$name/app_db" "the controller did not write $database: $(ls -A "$WORK/data" 2>/dev/null)"
  assertions=$((assertions + 1))
}

# the acceptance is "migration adds `sessions`", and nothing else proves the booted
# artifact created it: `case_schema_version` derives the number the artifact reports, which a
# migration bump alone would satisfy. The table's SQL lives in SQLite's `sqlite_master`, so the
# database's own bytes carry it and no `sqlite3` binary is needed — the same byte grep
# scripts/check-static.sh makes for `CREATE TABLE schema_version`. The glob covers the WAL
# sidecars, because while serve is running the schema may still be in `app.db-wal`.
case_sessions_table() {
  local name=case_sessions_table file
  for file in "$WORK"/data/app.db*; do
    [ -f "$file" ] || continue
    if grep -aq 'CREATE TABLE sessions' "$file" &&
      grep -aq 'sessions_status' "$file"; then
      assertions=$((assertions + 1))
      return 0
    fi
  done
  fail "$name/table" \
    "no app.db file carries CREATE TABLE sessions and the sessions_status index: $(ls -A "$WORK/data" 2>/dev/null)"
}

# the acceptance is the `events` table and the `last_seq` counter it bumps. Same byte grep as
# `case_sessions_table`, and the same glob over `app.db*`: while serve is running the schema may
# still be in `app.db-wal`, and `ALTER TABLE ... ADD COLUMN` rewrites the `sessions` entry in
# `sqlite_master` to carry `last_seq`. The index grep is `sqlite_autoindex_events` rather than a
# named index of our own: SQLite derives that name from the table name and builds it for the
# composite primary key, so it is both stable and the index the range reads actually use (S4).
case_events_table() {
  local name=case_events_table file
  for file in "$WORK"/data/app.db*; do
    [ -f "$file" ] || continue
    if grep -aq 'CREATE TABLE events' "$file" &&
      grep -aq 'sqlite_autoindex_events' "$file" &&
      grep -aq 'last_seq' "$file"; then
      assertions=$((assertions + 1))
      return 0
    fi
  done
  fail "$name/table" \
    "no app.db file carries CREATE TABLE events, the primary key's sqlite_autoindex_events index and sessions.last_seq: $(ls -A "$WORK/data" 2>/dev/null)"
}

case_app_shell() {
  local name=case_app_shell response
  fetch "$name" GET / "Host: 127.0.0.1" || fail "$name/no_answer" "GET / did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  [ -f web/dist/index.html ] ||
    fail "$name/index_html" "web/dist/index.html is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/$name.body" web/dist/index.html ||
    fail "$name/index_html" "GET / is not this tree's web/dist/index.html"
  assertions=$((assertions + 1))
}

case_api_not_found() {
  local name=case_api_not_found response
  fetch "$name" GET /api/nope "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_code "$name" "$response" not_found
}

# Box 1: the `Host` header is not one this machine answers. Only the host is wrong.
case_guard_bad_host() {
  local name=case_guard_bad_host response
  fetch "$name" GET /api/nope "Host: evil.example" ||
    fail "$name/no_answer" "GET /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 403
  expect_code "$name" "$response" bad_host
}

# Box 2: a request that changes something arrives without an `Origin`.
case_guard_bad_origin() {
  local name=case_guard_bad_origin response
  fetch "$name" POST /api/nope "Host: 127.0.0.1" "Content-Length: 0" ||
    fail "$name/no_answer" "POST /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 403
  expect_code "$name" "$response" bad_origin
}

# Box 3: the origin is the control one and the body is JSON, but there is no client header.
case_guard_bad_client() {
  local name=case_guard_bad_client response
  fetch "$name" POST /api/nope "Host: 127.0.0.1" "Content-Length: 0" \
    "Origin: $control_origin" "Content-Type: application/json" ||
    fail "$name/no_answer" "POST /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 403
  expect_code "$name" "$response" bad_client
}

# Box 5: every earlier check is correct, so the code that comes back is the owner's. Getting a
# header wrong here would assert another guard's code under this case's name.
case_guard_bad_owner() {
  local name=case_guard_bad_owner response
  fetch "$name" POST /api/nope "Host: 127.0.0.1" "Content-Length: 0" \
    "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: someone@example" ||
    fail "$name/no_answer" "POST /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 403
  expect_code "$name" "$response" bad_owner
}

# The same request with the owner's own login passes all four checks and reaches the router,
# which has no such route yet: 404 is what passing looks like today.
case_guard_passes() {
  local name=case_guard_passes response
  fetch "$name" POST /api/nope "Host: 127.0.0.1" "Content-Length: 0" \
    "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "POST /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_code "$name" "$response" not_found
}

# The same request from a page opened on the **other** loopback name: `localhost` and `127.0.0.1` are
# one listener, so the guard accepts either spelling of the configured origin. The shared boot's
# `--port 0` re-derives `control_origin` from the bound address with the host the file names, which is
# the default `localhost` — the precondition is asserted first, so the case cannot pass vacuously
# against a boot that named the IP itself. A real domain gains no alias, so a foreign origin is still
# `bad_origin` against the same boot.
case_guard_loopback_origin() {
  local name=case_guard_loopback_origin foreign="case_guard_loopback_origin_foreign" response
  check "$name/boot" "http://localhost:$port" "$control_origin"
  fetch "$name" POST /api/nope "Host: 127.0.0.1" "Content-Length: 0" \
    "Origin: http://127.0.0.1:$port" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "POST /api/nope did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_code "$name" "$response" not_found

  fetch "$foreign" POST /api/nope "Host: 127.0.0.1" "Content-Length: 0" \
    "Origin: http://evil.example:$port" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$foreign/no_answer" "POST /api/nope did not answer"
  response="$(answer "$foreign")"
  expect_status "$foreign" "$response" 403
  expect_code "$foreign" "$response" bad_origin
}

# `is_guard_exempt` is the one exemption list, so the health probe answers a foreign `Host`.
case_health_is_exempt() {
  local name=case_health_is_exempt response
  fetch "$name" GET /api/health "Host: evil.example" ||
    fail "$name/no_answer" "GET /api/health did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
}

# a create answers 202 with the row, a `Location` and the event stream's URL. The id is
# parsed out of the body for the cases below; the body is the row, so it carries the status and
# the key's row too.
case_create_session() {
  local name=case_create_session response body
  fetch_body "$name" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-create-1" ||
    fail "$name/no_answer" "POST /api/sessions did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 202
  body="$(cat "$WORK/responses/$name.body")"
  created_id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$created_id" ] ||
    fail "$name/id" "the response names no 16-character id: $body"
  assertions=$((assertions + 1))
  expect_header "$name" "$response" Location "/api/sessions/$created_id"
  case "$body" in
    *'"status":"starting"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/status" "the response is not a starting session: $body"
      ;;
  esac
  case "$body" in
    *"\"events\":\"/api/sessions/$created_id/events\""*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/events" "the response names no event stream: $body"
      ;;
  esac
}

# the same key answers the same session with a second 202, not a second row.
case_create_is_idempotent() {
  local name=case_create_is_idempotent response body id
  fetch_body "$name" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-create-1" ||
    fail "$name/no_answer" "POST /api/sessions did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 202
  body="$(cat "$WORK/responses/$name.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  check "$name/id" "$created_id" "$id"
}

# a project that is not one path segment is refused, and the code says so.
case_create_bad_project() {
  local name=case_create_bad_project response
  fetch_body "$name" POST /api/sessions \
    '{"project":"..","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-create-2" ||
    fail "$name/no_answer" "POST /api/sessions did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 422
  expect_code "$name" "$response" bad_project
}

# one live session against the boot config's cap of one, so a fresh create is refused
# with 409 `cap_reached` (nothing is evictable until).
# those stories: a create at the cap is refused when there is nothing to evict. The session whose state
# the refusal depends on is still provisioning, which is live and not evictable, so this case removes it
# at the end: a `starting` row left behind would refuse the create of every case that came after.
# The first create evicts the previous case's idle session (the cap is one), so the session that holds
# the slot is the one this case just made — one round trip old, against a first provisioning step of
# 200 ms.
case_create_at_cap_refused() {
  local name=case_create_at_cap_refused response body holder
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'

  fetch_body "${name}_holder" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-cap-1" ||
    fail "${name}_holder/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_holder")"
  expect_status "${name}_holder" "$response" 202
  body="$(cat "$WORK/responses/${name}_holder.body")"
  holder="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$holder" ] || fail "${name}_holder/id" "the response names no id: $body"

  fetch "${name}_holder_row" GET "/api/sessions/$holder" "Host: 127.0.0.1" ||
    fail "${name}_holder_row/no_answer" "GET /api/sessions/$holder did not answer"
  body="$(cat "$WORK/responses/${name}_holder_row.body")"
  case "$body" in
    *'"status":"starting"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_holder_row/status" \
        "the refusal needs a live session that is not idle, and this one is not starting: $body"
      ;;
  esac

  fetch_body "$name" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-cap-2" ||
    fail "$name/no_answer" "POST /api/sessions did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 409
  expect_code "$name" "$response" cap_reached
  # The sentence says why nothing was evicted, which is the create's own answer.
  body="$(cat "$WORK/responses/$name.body")"
  case "$body" in
    *idle*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/message" "the refusal does not say that nothing was idle: $body"
      ;;
  esac

  # The slot is given back rather than held: a `starting` session is live and not evictable, so a case that
  # came after this one would find the machine full and be refused its create.
  remove_session "${name}_cleanup" "$holder"
}

# the `events` URL a create answers with is a server-sent event stream. No producer exists
# yet, so the case proves the route and its content type rather than an event; the stream never
# sends EOF, which is why this uses `fetch_stream` and not `fetch`.
case_events_stream() {
  local name=case_events_stream response
  fetch_stream "$name" "/api/sessions/$created_id/events" "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/sessions/$created_id/events did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  expect_header "$name" "$response" content-type "text/event-stream"
  expect_header "$name" "$response" cache-control "no-cache"
}

# the backend is a machine setting, so a config file saying `backend = "stub"` is what
# this boot runs on, with no flag. The banner is what proves it took effect; the provisioning case
# below is what proves the stub is the backend that actually provisioned the session.
case_backend_from_config() {
  local name=case_backend_from_config banner
  banner="$(sed -n 's/^holosmith .* backend \([a-z]*\)$/\1/p' "$controller_err" | sed -n '1p')"
  check "$name/banner" "stub" "$banner"
}

# a create hands off to the provisioner, which reports the four steps and ends the session
# idle. The stream is read until the event that says `idle`, so the case proves the order a browser
# sees and that the last thing it is told is the state the story requires.
case_provisioning_steps() {
  local name=case_provisioning_steps response body steps
  fetch_sse_until "$name" "/api/sessions/$created_id/events" '"to":"idle"' "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/sessions/$created_id/events did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  body="$(cat "$WORK/responses/$name.body")"
  # `grep -o` rather than a sed range: the four step events carry a step and the fifth carries
  # `null`, so the words alone are the sequence the story asks for.
  steps="$(printf '%s\n' "$body" | grep -o '"step":"[a-z]*"' |
    sed 's/.*:"//; s/"$//' | tr '\n' ' ' | sed 's/ $//')"
  check "$name/steps" "worktree network container pi" "$steps"
  case "$body" in
    *'"to":"idle","step":null'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/idle" "no event reports the session idle: $body"
      ;;
  esac
}

# the state machine's `session.status` payload. The four step reports claim no state
# change (`from` and `to` are both `starting`), and the fifth reports the transition the table
# allows and the story requires: `starting` to `idle`, with no step and no reason.
case_state_transition_payload() {
  local name=case_state_transition_payload response body last
  fetch_sse_until "$name" "/api/sessions/$created_id/events" '"to":"idle"' "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/sessions/$created_id/events did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  body="$(cat "$WORK/responses/$name.body")"
  last="$(printf '%s\n' "$body" | grep -o '{"from":[a-z"{}:, -]*}' |
    sed -n '$p')"
  check "$name/last_payload" '{"from":"starting","to":"idle","step":null,"reason":null}' "$last"
  case "$body" in
    *'"from":"starting","to":"starting","step":"worktree"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/step_payload" "a step report does not claim the unchanged state: $body"
      ;;
  esac
}

# the sessions list. A `GET`, so only the host check applies, and the body carries the
# session `case_create_session` made plus the machine's network default, which is the create form's
# checkbox initial state. Read last, because it needs `$created_id`.
case_sessions_list() {
  local name=case_sessions_list response body
  fetch "$name" GET /api/sessions "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/sessions did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  expect_header "$name" "$response" content-type "application/json"
  body="$(cat "$WORK/responses/$name.body")"
  case "$body" in
    *'"sessions":[{'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/sessions" "the body carries no sessions array with a row: $body"
      ;;
  esac
  case "$body" in
    *"$created_id"*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/session" "the body does not carry $created_id: $body"
      ;;
  esac
  # The boot config does not set `network_default`, so the machine's default is off and the value is
  # pinned: a renamed or inverted field would otherwise still "appear".
  case "$body" in
    *'"network_default":false'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/network_default" "the body does not carry network_default:false: $body"
      ;;
  esac
  # The row's *state* is deliberately not pinned: the provisioner starts runs while these
  # cases run, so `starting` or `idle` are both correct by the time this answer is read.
}

# one session by id, and the screen path that opens with it. The one row is the list's
# element, so the answer is read against `$created_id` and the absent `events` key is asserted: the
# page spells the stream path itself, and a second copy on the row would be a second contract.
case_session_detail() {
  local name=case_session_detail response body
  fetch "$name" GET "/api/sessions/$created_id" "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/sessions/$created_id did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  expect_header "$name" "$response" content-type "application/json"
  body="$(cat "$WORK/responses/$name.body")"
  case "$body" in
    *"\"id\":\"$created_id\""*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/id" "the row is not $created_id: $body"
      ;;
  esac
  case "$body" in
    *'"events"'*)
      fail "$name/events" "one row carries no events key: $body"
      ;;
    *)
      assertions=$((assertions + 1))
      ;;
  esac

  # An id the table does not hold is ADR-0008's 404 envelope, code and content type included.
  name=case_session_detail_missing
  fetch "$name" GET /api/sessions/0000000000000000 "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET an unknown session did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_header "$name" "$response" content-type "application/json"
  expect_code "$name" "$response" not_found

  # A percent-encoded segment that is not UTF-8 cannot name a row, and must not become axum's
  # `text/plain` 400: it is the same envelope as any id the table does not hold (ADR-0008).
  name=case_session_detail_malformed
  fetch "$name" GET /api/sessions/%FF "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET a non-UTF-8 session id did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_header "$name" "$response" content-type "application/json"
  expect_code "$name" "$response" not_found
}

# the names a crash leaves behind that no row owns: a container, a network, a worktree directory, a session directory
# and a WIP ref with no row all go — **while the branch stays**, because a branch is the work an operator may still
# merge (ADR-0182) — and a live session that was in flight comes back under the same name.
#
# **The rule is measured here with no daemon at all, and that arm is the case's** (ADR-0188). The container and the
# network are records in the ledger `fake_docker_bookkeeping` answers from, so what the sweep is measured to have done
# is what it *asked* for, by the exact names its prefix composes — a stronger fact than "they were not there
# afterwards", because a bare ledger cannot tell a removal from an absence. The worktree directory, the session
# directory and the WIP ref are the host's own files and are measured as files. What is left of the daemon is
# `tests/reconcile.rs`'s subject and the real arm's: the crash brand-a-boot leaves behind, and a live session's
# container replaced under the same name.
#
# It boots its own server because it kills one: `kill -9` takes the attached `docker run` with it, which is the
# leftover spec item 6 names. Its scratch lives under `target/` because the daemon must be able to see the projects
# root a mount comes from (ADR-0035's measurement).
case_reconcile_orphans() {
  local name=case_reconcile_orphans image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local fake=9999999999999999
  local root="$repo_root/target/verify-reconcile-orphans-$$"
  local projects="$root/projects" repo="$root/projects/holosmith" data="$root/data"
  local bin="$root/bin" state="$root/docker" sock="$WORK/docker-reconcile-orphans.sock"
  local branch wip saved_path
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker pre-flight (tests/reconcile.rs covers the rule)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$sock" || return 0
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  # The orphans, all of them under names no row has: two records in the ledger and three things a repository owns.
  fake_docker_bookkeeping "$bin" "$state"
  fake_docker_container "$state" "$(session_container_name "$fake")" >/dev/null
  fake_docker_network "$state" "$(session_network_name "$fake")"
  fake_docker_container "$state" "$(proxy_container_name egress)" >/dev/null
  mkdir -p "$projects/.worktrees" || fail "$name/mkdir" "could not create the worktrees root"
  git -C "$repo" worktree add --quiet -b "agent/$fake" "$projects/.worktrees/$fake" HEAD ||
    fail "$name/orphan_worktree" "could not make the orphan worktree"
  git -C "$projects/.worktrees/$fake" -c user.name=verify -c user.email=verify@example commit \
    --quiet --allow-empty -m "the agent's work" ||
    fail "$name/orphan_commit" "could not commit in the orphan worktree"
  branch="$(git -C "$repo" rev-parse "agent/$fake")"
  wip="refs/holosmith/wip/$fake"
  git -C "$repo" update-ref "$wip" "$branch" || fail "$name/orphan_ref" "could not write the WIP ref"
  mkdir -p "$data/sessions/$fake/pi-home" ||
    fail "$name/orphan_session_dir" "could not make the orphan session directory"
  printf 'a session no row names\n' >"$data/sessions/$fake/session.log" ||
    fail "$name/orphan_session_dir" "the orphan session directory is not writable"
  socket_pid="$(fake_docker_ping "$sock")"
  for _ in $(seq 1 100); do
    [ -S "$sock" ] && break
    sleep 0.05
  done
  [ -S "$sock" ] || fail "$name/socket" "the fake daemon socket never appeared"
  # `HS_FAKE_DOCKER` is exported and `PATH` is this case's, so the boot's `docker` is the stand-in and its pre-flight's
  # daemon is the socket. Both are restored before the real arm, whose own question is whether the *machine's* CLI
  # answers — an inert stand-in answers no.
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$sock" "$image" >"$WORK/config-reconcile-orphans.toml"
  saved_path="$PATH"
  export PATH="$bin:$PATH" HS_FAKE_DOCKER="$state"
  start_controller "$WORK/config-reconcile-orphans.toml" "$data"

  # The sweep runs after the banner, so it is waited for: the container and the network both have to go.
  for _ in $(seq 1 240); do
    if [ ! -f "$state/containers/$(session_container_name "$fake")" ] &&
      [ ! -f "$state/networks/$(session_network_name "$fake")" ]; then
      break
    fi
    sleep 0.25
  done
  if [ -f "$state/containers/$(session_container_name "$fake")" ]; then
    fail "$name/orphan_container/gone" "the reconcile left a container no row owns"
  fi
  assertions=$((assertions + 1))
  if [ -f "$state/networks/$(session_network_name "$fake")" ]; then
    fail "$name/orphan_network/gone" "the reconcile left a network no row owns"
  fi
  assertions=$((assertions + 1))
  # ...and it is the daemon it *asked*, by the names its prefix composes and not by a name of its own: a ledger that
  # ended up empty because nothing was ever in it would pass the two assertions above.
  fake_docker_asked "$state" "rm --force $(session_container_name "$fake")" ||
    fail "$name/orphan_container/asked" "the reconcile removed no container by name: $(cat "$state/argv.log")"
  assertions=$((assertions + 1))
  fake_docker_asked "$state" "network rm $(session_network_name "$fake")" ||
    fail "$name/orphan_network/asked" "the reconcile removed no network by name: $(cat "$state/argv.log")"
  assertions=$((assertions + 1))
  [ ! -e "$projects/.worktrees/$fake" ] ||
    fail "$name/orphan_worktree/gone" "the reconcile left a worktree directory no row owns"
  assertions=$((assertions + 1))
  # **What a crash must never cost**: the branch. It is the work, so no sweep takes it.
  check "$name/branch" "$branch" "$(git -C "$repo" rev-parse --verify --quiet "agent/$fake")"
  # ...and what a delete should have reached and did not: the WIP ref and the session directory go with the rest.
  if git -C "$repo" rev-parse --verify --quiet "$wip" >/dev/null; then
    fail "$name/ref/gone" "the reconcile left a WIP ref no row owns"
  fi
  assertions=$((assertions + 1))
  [ ! -e "$data/sessions/$fake" ] ||
    fail "$name/orphan_session_dir/gone" "the reconcile left a session directory no row owns"
  assertions=$((assertions + 1))
  # Nothing of the fixed live machinery was taken: the egress proxy is not a session name, so the sweep leaves it.
  [ -f "$state/containers/$(proxy_container_name egress)" ] ||
    fail "$name/proxy" "the sweep took the fixed egress proxy"
  assertions=$((assertions + 1))

  # The machine as it was found.
  export PATH="$saved_path"
  unset HS_FAKE_DOCKER
  stop_controller
  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
  rm -rf "$root"
  start_controller

  # The real arm, an ordinary `if` and not a guard: a machine with no daemon has already measured the rule above, and
  # what only a daemon can add is a live session's container replaced under the same name (ADR-0188).
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1 &&
    docker image inspect "$image" >/dev/null 2>&1; then
    reconcile_orphans_on_a_daemon "$name" "$image"
  else
    printf 'note %s: no Docker daemon with %s answers, so a live session'"'"'s container replaced under the same name was not measured (the sweep and its names were)\n' \
      "$name" "$image"
  fi
}

# The real arm: a live session whose container the crash leaves behind, and the daemon that has to replace it under the
# same name — `case_reconcile_orphans`' subject one layer down, where the names are the daemon's and not a ledger's.
reconcile_orphans_on_a_daemon() {
  local name="$1" image="$2" body id
  local fake=9999999999999999
  local root="$repo_root/target/verify-reconcile-orphans-$$"
  local projects="$root/projects" repo="$root/projects/holosmith" data="$root/data"
  local before after branch wip
  if ! ensure_gate_proxies; then
    printf 'note %s: fixed proxy fixtures unavailable (%s), so the real arm was not measured\n' "$name" "${gate_proxy_state:-unavailable}"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$image" >"$WORK/config-reconcile-orphans.toml"
  start_controller "$WORK/config-reconcile-orphans.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-reconcile-orphans-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_idle_docker "${name}_idle" "$id"
  before="$(docker inspect --format '{{.Id}}' "$(session_container_name "$id")" 2>/dev/null)" ||
    fail "$name/container" "the running session has no container"

  # The orphans, all of them under names no row has. `docker_second_session_id` is what the EXIT trap removes,
  # so a `fail` below cannot leave them behind.
  docker_second_session_id="$fake"
  docker create --name "$(session_container_name "$fake")" "$image" true >/dev/null ||
    fail "$name/orphan_container" "could not create the orphan container"
  docker network create --internal "$(session_network_name "$fake")" >/dev/null ||
    fail "$name/orphan_network" "could not create the orphan network"
  mkdir -p "$projects/.worktrees" || fail "$name/mkdir" "could not create the worktrees root"
  git -C "$repo" worktree add --quiet -b "agent/$fake" "$projects/.worktrees/$fake" HEAD ||
    fail "$name/orphan_worktree" "could not make the orphan worktree"
  git -C "$projects/.worktrees/$fake" -c user.name=verify -c user.email=verify@example commit \
    --quiet --allow-empty -m "the agent's work" ||
    fail "$name/orphan_commit" "could not commit in the orphan worktree"
  branch="$(git -C "$repo" rev-parse "agent/$fake")"
  wip="refs/holosmith/wip/$fake"
  git -C "$repo" update-ref "$wip" "$branch" ||
    fail "$name/orphan_ref" "could not write the WIP ref"
  mkdir -p "$data/sessions/$fake/pi-home" ||
    fail "$name/orphan_session_dir" "could not make the orphan session directory"
  printf 'a session no row names\n' >"$data/sessions/$fake/session.log" ||
    fail "$name/orphan_session_dir" "the orphan session directory is not writable"

  # The crash, then the restart.
  kill -9 "$controller_pid" || fail "$name/kill" "could not kill the server (pid $controller_pid)"
  wait "$controller_pid" 2>/dev/null || true
  controller_pid=""
  start_controller "$WORK/config-reconcile-orphans.toml" "$data"

  # The sweep runs after the banner and before the first request is answered, so it is waited for: the container, the
  # network, and the worktree, WIP ref and session directory it removes after them on the daemon all have to go before
  # the assertions below read the same sweep.
  for _ in $(seq 1 240); do
    if ! docker inspect "$(session_container_name "$fake")" >/dev/null 2>&1 &&
      ! docker network ls --format '{{.Name}}' | grep -qx "$(session_network_name "$fake")" &&
      [ ! -e "$projects/.worktrees/$fake" ] &&
      ! git -C "$repo" rev-parse --verify --quiet "$wip" >/dev/null 2>&1 &&
      [ ! -e "$data/sessions/$fake" ]; then
      break
    fi
    sleep 0.25
  done
  if docker inspect "$(session_container_name "$fake")" >/dev/null 2>&1; then
    fail "$name/orphan_container/gone" "the reconcile left a container no row owns"
  fi
  assertions=$((assertions + 1))
  if docker network ls --format '{{.Name}}' | grep -qx "$(session_network_name "$fake")"; then
    fail "$name/orphan_network/gone" "the reconcile left a network no row owns"
  fi
  assertions=$((assertions + 1))
  [ ! -e "$projects/.worktrees/$fake" ] ||
    fail "$name/orphan_worktree/gone" "the reconcile left a worktree directory no row owns"
  assertions=$((assertions + 1))
  # **What a crash must never cost**: the branch. It is the work, so no sweep takes it.
  check "$name/branch" "$branch" "$(git -C "$repo" rev-parse --verify --quiet "agent/$fake")"
  # ...and what a delete should have reached and did not: the WIP ref and the session directory go with the rest.
  if git -C "$repo" rev-parse --verify --quiet "$wip" >/dev/null; then
    fail "$name/ref/gone" "the reconcile left a WIP ref no row owns"
  fi
  assertions=$((assertions + 1))
  [ ! -e "$data/sessions/$fake" ] ||
    fail "$name/orphan_session_dir/gone" "the reconcile left a session directory no row owns"
  assertions=$((assertions + 1))
  # The live session's own directory is not the sweep's to take.
  [ -d "$data/sessions/$id" ] ||
    fail "$name/live_session_dir" "the reconcile took a live session's directory"
  assertions=$((assertions + 1))

  # The session that was live came back: same name, a **new** container, and the daemon accepted the name —
  # which is what "no name conflict" means.
  wait_for_idle_docker "${name}_back" "$id"
  after="$(docker inspect --format '{{.Id}}' "$(session_container_name "$id")" 2>/dev/null)" ||
    fail "$name/back/container" "the restarted session has no container"
  [ "$after" != "$before" ] ||
    fail "$name/back/container/replaced" "the restart kept the container the crash left"
  assertions=$((assertions + 1))
  docker inspect --format '{{.State.Running}}' "$(session_container_name "$id")" 2>/dev/null | grep -qx true ||
    fail "$name/back/container/running" "the replaced container is not running"
  assertions=$((assertions + 1))
  # The boot's own egress proxy is not a session name either, so the sweep must not have taken it — and the machine's
  # `hs_egress` is a name this run never composed, which is the other half of the same fact (ADR-0186).
  docker inspect "$(proxy_container_name egress)" >/dev/null 2>&1 ||
    fail "$name/proxy" "the sweep removed the boot's egress proxy"
  assertions=$((assertions + 1))

  # Cleaning up: the session's row, container and network, and the fake pair (already gone).
  fetch "${name}_delete" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_delete/no_answer" "DELETE did not answer"
  expect_status "${name}_delete" "$(answer "${name}_delete")" 202
  wait_for_gone "${name}_gone" "$id"
  docker_session_id=""
  docker_second_session_id=""
  rm -rf "$root"
  # Its server is left running: `phase_controller` stops whatever is up after the last case.
}

# this machine's isolation, measured. The probe is `selftest`'s subject too, with a bridge
# control; what only the *shipped artifact* can add is that a real boot runs it, that the answer is in the log,
# that the machine's own `egress` network is created (not internal — the proxies attach to it) and that the
# temporary probe network does not outlive the boot. `HOLOSMITH_LOG=debug` for this boot alone: the pass is a
# `debug` line, because a startup that says nothing is the shape `tests/serve_cli.rs` pins at seven lines.
case_network_selftest() {
  # daemon-only: a probe from the base image on an internal network the daemon made
  local name=case_network_selftest image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-selftest-$$"
  # `docker::EGRESS_NETWORK`, spelled a second time here because a shell cannot read a Rust constant: the name
  # is the spec's (`egress`), and the case fails loudly if the binary ever picks another.
  local egress=egress
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (case_network_selftest is the same check)\n' "$name"
    return 0
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$image"
    return 0
  fi
  stop_controller
  rm -rf "$root" "$WORK/data-selftest-$$"
  mkdir -p "$root/projects" || fail "$name/mkdir" "could not create $root"
  if ! ensure_gate_proxies; then
    skip 'SKIP %s: fixed proxy fixtures unavailable (%s)\n' "$name" "${gate_proxy_state:-unavailable}"
    start_controller
    return 0
  fi
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$image" >"$WORK/config-selftest.toml"
  HOLOSMITH_LOG=debug
  export HOLOSMITH_LOG
  start_controller "$WORK/config-selftest.toml" "$WORK/data-selftest-$$"
  unset HOLOSMITH_LOG

  grep -q 'network self-test passed' "$controller_err" ||
    fail "$name/passed" "the boot did not report a passing self-test: $(cat "$controller_err")"
  assertions=$((assertions + 1))
  if grep -q 'self-test could not run' "$controller_err"; then
    fail "$name/ran" "the self-test did not run: $(cat "$controller_err")"
  fi
  assertions=$((assertions + 1))

  # the pair, in the boot's own words: the probe sees the proxy once it is joined — which is what makes the off
  # case's silence evidence — or the machine had no proxy to join, which the boot also says. A run that says
  # neither is a pair that was measured by nobody, and a `debug` line is why this case boots with `HOLOSMITH_LOG=debug`.
  grep -q 'the probe sees the egress proxy once it is joined' "$controller_err" ||
    grep -q 'the egress proxy is not running on this machine' "$controller_err" ||
    fail "$name/pair" "the boot neither saw the joined proxy nor said it had none: $(grep -i 'egress' "$controller_err" | tr '\n' ' ')"
  assertions=$((assertions + 1))

  # the inverse pair: the key proxy must answer on the probe's network. A boot that did not start it says
  # so, and that is a `warn` rather than a verdict — but a boot that started it and did not see the alias is a
  # key-proxy join bug, which is what this line makes visible.
  grep -q 'the key proxy answers on the probe' "$controller_err" ||
    grep -q 'the key proxy is not running' "$controller_err" ||
    fail "$name/key-pair" "the boot neither saw the key proxy's alias nor said it had none: $(grep -i 'key proxy' "$controller_err" | tr '\n' ' ')"
  assertions=$((assertions + 1))

  # The temporary probe network does not outlive the boot, whatever the outcome. It is the boot's own name, composed
  # from this run's network prefix (`selftest::Names::of`), so the assertion is about *this* run's probe network and not
  # about one another machine left (ADR-0186). The `egress` network above is the machine's and has no prefix: a boot
  # ensures it and never removes it.
  if docker network inspect "$(probe_network_name)" >/dev/null 2>&1; then
    fail "$name/left-behind" "the probe network outlived the boot"
  fi
  assertions=$((assertions + 1))
}

# the key store and the key proxy's refusal path, with no daemon and no internet. The forwarding half
# to a provider is the (a gate that needs a real key is not a gate); what this case can prove is the part
# that must never be wrong: the file is 0600, `key list` never prints a value, the CLI reads stdin, and a
# request with no dummy (or an unknown provider) is answered without a provider being contacted.
case_key_proxy() {
  local name=case_key_proxy root="$WORK/key-proxy-$$" config="$WORK/config-key-proxy.toml"
  local key='sk-ant-verify-secret' port statuses keyproxy_pid="" mode
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak HTTP to the key proxy (tests/key_proxy.rs covers the wire)\n' "$name"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$root/data" "$root/projects" || fail "$name/mkdir" "could not create $root"
  printf 'data_root = "%s/data"\nprojects_root = "%s/projects"\nbackend = "stub"\n' "$root" "$root" >"$config"

  printf '%s\n' "$key" | "$artifact" --config "$config" key set anthropic >"$WORK/responses/$name-set.out" 2>"$WORK/responses/$name-set.err" ||
    fail "$name/set" "key set failed: $(cat "$WORK/responses/$name-set.err")"
  grep -qx 'stored anthropic' "$WORK/responses/$name-set.out" ||
    fail "$name/set-output" "key set printed $(cat "$WORK/responses/$name-set.out")"
  mode="$(stat -c '%a' "$root/data/secrets/keys.toml" 2>/dev/null || true)"
  check "$name/mode" "600" "$mode"

  "$artifact" --config "$config" key list >"$WORK/responses/$name-list.out" 2>"$WORK/responses/$name-list.err" ||
    fail "$name/list" "key list failed: $(cat "$WORK/responses/$name-list.err")"
  grep -qx 'anthropic' "$WORK/responses/$name-list.out" ||
    fail "$name/list-provider" "key list did not name the provider: $(cat "$WORK/responses/$name-list.out")"
  if grep -q "$key" "$WORK/responses/$name-list.out" "$WORK/responses/$name-list.err"; then
    fail "$name/list-secret" "key list printed the key"
  fi
  assertions=$((assertions + 2))

  port="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"
  "$artifact" proxy key --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-proxy.log" 2>&1 &
  keyproxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the key proxy is listening' "$WORK/responses/$name-proxy.log" 2>/dev/null && break
    kill -0 "$keyproxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  grep -q "listen=127.0.0.1:$port" "$WORK/responses/$name-proxy.log" ||
    fail "$name/listen" "the key proxy did not report its bound address: $(cat "$WORK/responses/$name-proxy.log")"

  statuses="$(python3 - "$port" <<'PY'
import socket, sys

port = int(sys.argv[1])

def ask(head):
    with socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
        sock.sendall(head.encode())
        answer = b""
        while True:
            chunk = sock.recv(4096)
            if not chunk:
                break
            answer += chunk
    return answer.decode("utf-8", "replace")

questions = [
    ("no-key", "POST /anthropic/v1/messages HTTP/1.1\r\nHost: key-proxy:8080\r\nContent-Length: 2\r\n\r\n{}"),
    ("unknown", "POST /not-a-provider/v1/messages HTTP/1.1\r\nHost: key-proxy:8080\r\n\r\n"),
]
for label, head in questions:
    answer = ask(head)
    print(label, answer.split("\r\n", 1)[0])
PY
)" || fail "$name/driver" "the python3 driver failed"
  check "$name/no-key" "no-key HTTP/1.1 401 Unauthorized" "$(grep '^no-key ' <<<"$statuses")"
  check "$name/unknown" "unknown HTTP/1.1 403 Forbidden" "$(grep '^unknown ' <<<"$statuses")"
  grep -q 'status=no-key' "$WORK/responses/$name-proxy.log" ||
    fail "$name/log" "the key proxy did not log the refusal: $(cat "$WORK/responses/$name-proxy.log")"
  assertions=$((assertions + 1))

  kill -TERM "$keyproxy_pid" 2>/dev/null || true
  wait "$keyproxy_pid" 2>/dev/null || true

  "$artifact" --config "$config" key remove anthropic >/dev/null 2>&1 ||
    fail "$name/remove" "key remove failed"
  [ -z "$("$artifact" --config "$config" key list)" ] ||
    fail "$name/removed" "key list is not empty after remove"
  assertions=$((assertions + 1))
  rm -rf "$root"
}

#  (V3's bytes): the request the key proxy hands its TLS client — head **and** body. The TLS client is a
# process (`openssl`), so a shim on `PATH` stands in for it: it takes one bounded read of exactly what the proxy
# writes, saves it, and answers a canned 200. What the case can then assert is the thing that was wrong: the
# request carries the body, names its length once, and has the stored key swapped in. No internet, no real key
# and no daemon — a gate cannot have those, and the real forward is the recorded demo.
case_key_proxy_request() {
  local name=case_key_proxy_request root="$WORK/key-proxy-request-$$"
  local fake="$root/openssl" capture="$root/request.bin" capture_openai="$root/request-openai.bin"
  local port keyproxy_pid answered
  local body='{"model":"claude-haiku-5-5","max_tokens":8}'
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak HTTP to the key proxy (tests/key_proxy.rs covers the wire)\n' "$name"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$root/data/secrets" "$fake" || fail "$name/mkdir" "could not create $root"
  printf '[providers]\nopencode-go = "sk-opencode-go-verify"\n\n[sessions]\nverify-session = "hs-dummy-verify"\n' \
    >"$root/data/secrets/keys.toml"
  chmod 600 "$root/data/secrets/keys.toml"
  cat >"$fake/openssl" <<'SH'
#!/bin/sh
# Stand in for "openssl s_client": capture what the proxy writes, then answer one complete HTTP response. One
# bounded read rather than a read-until-EOF, because the proxy deliberately keeps our stdin open; the request is
# far below PIPE_BUF and the proxy writes it in one `write_all`, so one read returns all of it — if that ever stops
# being true, `body` fails and names this assumption rather than blaming the proxy.
dd bs=8192 count=1 of="$CAPTURE" 2>/dev/null
printf 'HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok'
SH
  chmod +x "$fake/openssl"
  port="$(python3 - <<'PYFREEPORT'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PYFREEPORT
)"
  rm -f "$capture"
  PATH="$fake:$PATH" CAPTURE="$capture" \
    "$artifact" proxy key --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-proxy.log" 2>&1 &
  keyproxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the key proxy is listening' "$WORK/responses/$name-proxy.log" 2>/dev/null && break
    kill -0 "$keyproxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  answered="$(python3 - "$port" "$body" <<'PYASK'
import socket, sys

port, body = int(sys.argv[1]), sys.argv[2].encode()
head = (b"POST /opencode-go/v1/messages HTTP/1.1\r\nHost: key-proxy:8080\r\n"
        b"Content-Type: application/json\r\nx-api-key: hs-dummy-verify\r\n"
        + b"Content-Length: %d\r\n\r\n" % len(body))
with socket.create_connection(("127.0.0.1", port), timeout=20) as sock:
    sock.sendall(head + body)
    answer = b""
    while True:
        chunk = sock.recv(4096)
        if not chunk:
            break
        answer += chunk
print(answer.decode("utf-8", "replace").replace("\r\n", " ").strip()[:120])
PYASK
)" || fail "$name/driver" "the python3 driver failed"
  case "$answered" in
    "HTTP/1.1 200 OK"*" ok") assertions=$((assertions + 1)) ;;
    *) fail "$name/answer" "the proxy did not forward the canned answer: $answered" ;;
  esac
  kill -TERM "$keyproxy_pid" 2>/dev/null || true
  wait "$keyproxy_pid" 2>/dev/null || true
  # Exactly one Content-Length, from the body's real length, and the body after the blank line.
  check "$name/content-length" "1" "$(grep -c '^Content-Length:' "$capture" 2>/dev/null || true)"
  check "$name/content-length-value" "Content-Length: ${#body}" \
    "$(grep '^Content-Length:' "$capture" 2>/dev/null | tr -d '\r' || true)"
  grep -q "^x-api-key: sk-opencode-go-verify" "$capture" 2>/dev/null ||
    fail "$name/key" "the forwarded request does not carry the stored key: $(head -c 400 "$capture")"
  if grep -q 'hs-dummy-verify' "$capture" 2>/dev/null; then
    fail "$name/dummy" "the forwarded request still carries the session's dummy key"
  fi
  assertions=$((assertions + 1))
  if [ "$(tail -c ${#body} "$capture" 2>/dev/null)" != "$body" ]; then
    fail "$name/body" "the forwarded request ends without the body: $(tail -c 200 "$capture" | tr -d '\r')"
  fi
  assertions=$((assertions + 1))

  # The second shape a single row serves: an `openai-completions` model appends `/chat/completions`, and the
  # endpoint decides both the forwarded path and the header the key goes in. Its own capture, because the shim
  # truncates the one file it is told to write, and its own proxy, so the arm above is measured exactly as it was.
  # pi's OpenAI client sends the dummy in `Authorization: Bearer`, which is the header this shape's request carries.
  rm -f "$capture_openai"
  port="$(python3 - <<'PYFREEPORT_OPENAI'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PYFREEPORT_OPENAI
)" || fail "$name/openai-port" "could not ask the kernel for a port"
  PATH="$fake:$PATH" CAPTURE="$capture_openai" \
    "$artifact" proxy key --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-openai-proxy.log" 2>&1 &
  keyproxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the key proxy is listening' "$WORK/responses/$name-openai-proxy.log" 2>/dev/null && break
    kill -0 "$keyproxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  answered="$(python3 - "$port" "$body" <<'PYASK_OPENAI'
import socket, sys

port, body = int(sys.argv[1]), sys.argv[2].encode()
head = (b"POST /opencode-go/chat/completions HTTP/1.1\r\nHost: key-proxy:8080\r\n"
        b"Content-Type: application/json\r\nAuthorization: Bearer hs-dummy-verify\r\n"
        + b"Content-Length: %d\r\n\r\n" % len(body))
with socket.create_connection(("127.0.0.1", port), timeout=20) as sock:
    sock.sendall(head + body)
    answer = b""
    while True:
        chunk = sock.recv(4096)
        if not chunk:
            break
        answer += chunk
print(answer.decode("utf-8", "replace").replace("\r\n", " ").strip()[:120])
PYASK_OPENAI
)" || fail "$name/openai-driver" "the python3 driver failed"
  case "$answered" in
    "HTTP/1.1 200 OK"*" ok") assertions=$((assertions + 1)) ;;
    *) fail "$name/openai-answer" "the proxy did not forward the canned answer: $answered" ;;
  esac
  kill -TERM "$keyproxy_pid" 2>/dev/null || true
  wait "$keyproxy_pid" 2>/dev/null || true
  check "$name/openai-request" "POST /inference/go/openai/v1/chat/completions HTTP/1.1" \
    "$(head -1 "$capture_openai" 2>/dev/null | tr -d '\r' || true)"
  check "$name/openai-body" "$(tail -c ${#body} "$capture_openai" 2>/dev/null)" "$body"
  grep -q '^Authorization: Bearer sk-opencode-go-verify' "$capture_openai" 2>/dev/null ||
    fail "$name/openai-key" "the forwarded request does not carry the stored key in Bearer: $(head -c 400 "$capture_openai")"
  assertions=$((assertions + 1))
  if grep -qE '^(x-api-key|Authorization: Bearer hs-dummy)' "$capture_openai" 2>/dev/null; then
    fail "$name/openai-dummy" "the forwarded request carries a dummy or the row's own header: $(head -c 400 "$capture_openai")"
  fi
  assertions=$((assertions + 1))
  rm -rf "$root"
}

# the MCP proxy's refusals, with no daemon, no internet and no real key. `case_key_proxy`'s pattern on the third
# proxy: a request with no dummy never reaches a tool's host, a route the tool table does not name is refused 403
# before any key is read, and a route it does name with no stored key answers 503 naming `key set`. What a gate can
# prove here is the part that must never be wrong; the forward itself is `case_mcp_proxy_request`'s, with a stand-in
# TLS client, because the real one needs the internet and a real Linear key.
case_mcp_proxy() {
  local name=case_mcp_proxy root="$WORK/mcp-proxy-$$" config="$WORK/config-mcp-proxy.toml"
  local port proxy_pid="" statuses answered
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak HTTP to the MCP proxy (tests/key_proxy.rs covers the wire)\n' "$name"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$root/data" "$root/projects" || fail "$name/mkdir" "could not create $root"
  printf 'data_root = "%s/data"\nprojects_root = "%s/projects"\nbackend = "stub"\n' "$root" "$root" >"$config"

  # A tool key stored through the CLI, so the file the proxy reads is the file `key set` writes.
  printf '%s\n' 'lin_api_verify' |
    "$artifact" --config "$config" key set linear >"$WORK/responses/$name-set.out" 2>"$WORK/responses/$name-set.err" ||
    fail "$name/set" "key set linear failed: $(cat "$WORK/responses/$name-set.err")"
  grep -qx 'stored linear' "$WORK/responses/$name-set.out" ||
    fail "$name/set-output" "key set printed $(cat "$WORK/responses/$name-set.out")"
  grep -q '^\[tools\]$' "$root/data/secrets/keys.toml" ||
    fail "$name/tools-table" "the tool key landed outside [tools]: $(cat "$root/data/secrets/keys.toml")"
  # A session's dummy, appended where the store puts `[sessions]`. A create writes one, and this case has no
  # server: the row is the same shape `Store::dummy_for` renders, which is what the proxy's check reads.
  printf '0123456789abcdef = "hs-dummy-verify"\n' >>"$root/data/secrets/keys.toml"
  chmod 600 "$root/data/secrets/keys.toml"

  port="$(free_port)" || fail "$name/port" "could not ask the kernel for a port"
  "$artifact" proxy mcp --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-proxy.log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the MCP proxy is listening' "$WORK/responses/$name-proxy.log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  grep -q "listen=127.0.0.1:$port" "$WORK/responses/$name-proxy.log" ||
    fail "$name/listen" "the MCP proxy did not report its bound address: $(cat "$WORK/responses/$name-proxy.log")"

  statuses="$(python3 - "$port" <<'PY'
import socket, sys

port = int(sys.argv[1])

def ask(head):
    with socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
        sock.sendall(head.encode())
        answer = b""
        while True:
            chunk = sock.recv(4096)
            if not chunk:
                break
            answer += chunk
    return answer.decode("utf-8", "replace")

questions = [
    ("no-key", "POST /linear/mcp HTTP/1.1\r\nHost: mcp-proxy:8090\r\nContent-Length: 2\r\n\r\n{}"),
    ("unknown-tool", "POST /not-a-tool/mcp HTTP/1.1\r\nHost: mcp-proxy:8090\r\n\r\n"),
    ("unknown-endpoint", "POST /linear/sse HTTP/1.1\r\nHost: mcp-proxy:8090\r\n\r\n"),
]
for label, head in questions:
    answer = ask(head)
    print(label, answer.split("\r\n", 1)[0])
PY
)" || fail "$name/driver" "the python3 driver failed"
  check "$name/no-key" "no-key HTTP/1.1 401 Unauthorized" "$(grep '^no-key ' <<<"$statuses")"
  check "$name/unknown-tool" "unknown-tool HTTP/1.1 403 Forbidden" "$(grep '^unknown-tool ' <<<"$statuses")"
  check "$name/unknown-endpoint" "unknown-endpoint HTTP/1.1 403 Forbidden" \
    "$(grep '^unknown-endpoint ' <<<"$statuses")"
  grep -q 'status=no-key' "$WORK/responses/$name-proxy.log" ||
    fail "$name/log" "the MCP proxy did not log the refusal: $(cat "$WORK/responses/$name-proxy.log")"
  assertions=$((assertions + 1))

  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true

  # The session's own dummy with the tool key **gone** — the state a machine with no `key set linear` is in — is a
  # 503 naming the command that stores one, and revoking the last key takes the store's `[tools]` table with it.
  "$artifact" --config "$config" key revoke linear >/dev/null 2>&1 ||
    fail "$name/revoke" "key revoke linear failed"
  "$artifact" proxy mcp --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-revoked.log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the MCP proxy is listening' "$WORK/responses/$name-revoked.log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  answered="$(python3 - "$port" <<'PY'
import socket, sys

port = int(sys.argv[1])
head = ("POST /linear/mcp HTTP/1.1\r\nHost: mcp-proxy:8090\r\n"
        "Authorization: Bearer hs-dummy-verify\r\nContent-Length: 2\r\n\r\n{}")
with socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
    sock.sendall(head.encode())
    answer = b""
    while True:
        chunk = sock.recv(4096)
        if not chunk:
            break
        answer += chunk
print(answer.decode("utf-8", "replace").replace("\r\n", " ").strip()[:400])
PY
)" || fail "$name/revoked-driver" "the python3 driver failed"
  case "$answered" in
    "HTTP/1.1 503 "*) assertions=$((assertions + 1)) ;;
    *) fail "$name/revoked" "a session with no stored tool key was not a 503: $answered" ;;
  esac
  case "$answered" in
    *"key set linear"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/revoked-sentence" "the 503 does not name the command that stores a key: $answered" ;;
  esac
  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true
  if grep -q '^\[tools\]$' "$root/data/secrets/keys.toml"; then
    fail "$name/revoked-store" "key revoke left the [tools] table behind: $(cat "$root/data/secrets/keys.toml")"
  fi
  assertions=$((assertions + 1))
  rm -rf "$root"
}

# the MCP proxy's request bytes: what it hands its TLS client. `case_key_proxy_request`'s pattern, for the third
# proxy — a stand-in `openssl` on `PATH` captures the bytes and answers a canned 200 — and the things a
# streamable-HTTP request needs that a model call does not: the **method** and the four headers MCP is made of go
# through, the dummy never does, and a `GET` invents no `Content-Length`.
case_mcp_proxy_request() {
  local name=case_mcp_proxy_request root="$WORK/mcp-proxy-request-$$"
  local fake="$root/openssl" capture="$root/request.bin" readonly_capture="$root/request-readonly.bin"
  local port proxy_pid answered
  local body='{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak HTTP to the MCP proxy (src/mcpproxy.rs covers the bytes)\n' "$name"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$root/data/secrets" "$fake" || fail "$name/mkdir" "could not create $root"
  printf '[providers]\n\n[tools]\nlinear = "lin_api_verify"\n[sessions]\n0123456789abcdef = "hs-dummy-verify"\n' \
    >"$root/data/secrets/keys.toml"
  chmod 600 "$root/data/secrets/keys.toml"
  cat >"$fake/openssl" <<'SH'
#!/bin/sh
# Stand in for "openssl s_client": capture what the proxy writes, then answer one complete HTTP response. One
# bounded read rather than a read-until-EOF, because the proxy deliberately keeps our stdin open; the request is
# far below PIPE_BUF and the proxy writes it in one `write_all`, so one read returns all of it.
dd bs=8192 count=1 of="$CAPTURE" 2>/dev/null
printf 'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok'
SH
  chmod +x "$fake/openssl"
  port="$(free_port)" || fail "$name/port" "could not ask the kernel for a port"
  rm -f "$capture"
  PATH="$fake:$PATH" CAPTURE="$capture" \
    "$artifact" proxy mcp --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-proxy.log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the MCP proxy is listening' "$WORK/responses/$name-proxy.log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  answered="$(python3 - "$port" "$body" <<'PYASK'
import socket, sys

port, body = int(sys.argv[1]), sys.argv[2].encode()
head = (b"POST /linear/mcp HTTP/1.1\r\nHost: mcp-proxy:8090\r\n"
        b"Accept: application/json, text/event-stream\r\nContent-Type: application/json\r\n"
        b"Mcp-Session-Id: 3f1c\r\nMCP-Protocol-Version: 2025-06-18\r\n"
        b"Authorization: Bearer hs-dummy-verify\r\n"
        + b"Content-Length: %d\r\n\r\n" % len(body))
with socket.create_connection(("127.0.0.1", port), timeout=20) as sock:
    sock.sendall(head + body)
    answer = b""
    while True:
        chunk = sock.recv(4096)
        if not chunk:
            break
        answer += chunk
print(answer.decode("utf-8", "replace").replace("\r\n", " ").strip()[:120])
PYASK
)" || fail "$name/driver" "the python3 driver failed"
  case "$answered" in
    "HTTP/1.1 200 OK"*" ok") assertions=$((assertions + 1)) ;;
    *) fail "$name/answer" "the proxy did not forward the canned answer: $answered" ;;
  esac
  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true
  # The request the tool's host receives: the endpoint the table names, the stored key in the row's header, the
  # method, and every header an MCP request is made of — then the body.
  check "$name/request-line" "POST /mcp HTTP/1.1" "$(head -1 "$capture" 2>/dev/null | tr -d '\r' || true)"
  check "$name/host" "Host: mcp.linear.app" \
    "$(grep -i '^Host:' "$capture" 2>/dev/null | tr -d '\r' || true)"
  grep -qi '^Accept: application/json, text/event-stream' "$capture" 2>/dev/null ||
    fail "$name/accept" "the forwarded request lost Accept: $(head -c 500 "$capture")"
  grep -qi '^Mcp-Session-Id: 3f1c' "$capture" 2>/dev/null ||
    fail "$name/session-header" "the forwarded request lost Mcp-Session-Id: $(head -c 500 "$capture")"
  grep -qi '^MCP-Protocol-Version: 2025-06-18' "$capture" 2>/dev/null ||
    fail "$name/protocol-header" "the forwarded request lost MCP-Protocol-Version: $(head -c 500 "$capture")"
  assertions=$((assertions + 3))
  grep -qi '^Authorization: Bearer lin_api_verify' "$capture" 2>/dev/null ||
    fail "$name/key" "the forwarded request does not carry the stored tool key: $(head -c 400 "$capture")"
  assertions=$((assertions + 1))
  if grep -q 'hs-dummy-verify' "$capture" 2>/dev/null; then
    fail "$name/dummy" "the forwarded request still carries the session's dummy key"
  fi
  assertions=$((assertions + 1))
  if grep -qi '^x-api-key:' "$capture" 2>/dev/null; then
    fail "$name/api-key" "a Bearer row added an x-api-key: $(head -c 400 "$capture")"
  fi
  assertions=$((assertions + 1))
  check "$name/content-length" "1" "$(grep -c '^Content-Length:' "$capture" 2>/dev/null || true)"
  check "$name/content-length-value" "Content-Length: ${#body}" \
    "$(grep '^Content-Length:' "$capture" 2>/dev/null | tr -d '\r' || true)"
  if [ "$(tail -c ${#body} "$capture" 2>/dev/null)" != "$body" ]; then
    fail "$name/body" "the forwarded request ends without the body: $(tail -c 200 "$capture" | tr -d '\r')"
  fi
  assertions=$((assertions + 1))

  # The readonly endpoint, and a method with no body: `GET` is how a streamable-HTTP server holds its event
  # stream, so the method passes through and no `Content-Length` is invented for a request that had none. Its own
  # capture, because the shim truncates the one file it is told to write.
  rm -f "$readonly_capture"
  PATH="$fake:$PATH" CAPTURE="$readonly_capture" \
    "$artifact" proxy mcp --listen "127.0.0.1:$port" --keys "$root/data/secrets/keys.toml" \
    >"$WORK/responses/$name-readonly-proxy.log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the MCP proxy is listening' "$WORK/responses/$name-readonly-proxy.log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  answered="$(python3 - "$port" <<'PYASK_READONLY'
import socket, sys

port = int(sys.argv[1])
head = (b"GET /linear/mcp/readonly HTTP/1.1\r\nHost: mcp-proxy:8090\r\n"
        b"Accept: text/event-stream\r\nx-api-key: hs-dummy-verify\r\n\r\n")
with socket.create_connection(("127.0.0.1", port), timeout=20) as sock:
    sock.sendall(head)
    answer = b""
    while True:
        chunk = sock.recv(4096)
        if not chunk:
            break
        answer += chunk
print(answer.decode("utf-8", "replace").replace("\r\n", " ").strip()[:120])
PYASK_READONLY
)" || fail "$name/readonly-driver" "the python3 driver failed"
  case "$answered" in
    "HTTP/1.1 200 OK"*" ok") assertions=$((assertions + 1)) ;;
    *) fail "$name/readonly-answer" "the proxy did not forward the canned answer: $answered" ;;
  esac
  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true
  check "$name/readonly-request" "GET /mcp/readonly HTTP/1.1" \
    "$(head -1 "$readonly_capture" 2>/dev/null | tr -d '\r' || true)"
  grep -qi '^Authorization: Bearer lin_api_verify' "$readonly_capture" 2>/dev/null ||
    fail "$name/readonly-key" "the forwarded GET does not carry the tool key: $(head -c 400 "$readonly_capture")"
  assertions=$((assertions + 1))
  if grep -qi '^Content-Length:' "$readonly_capture" 2>/dev/null; then
    fail "$name/readonly-length" "a GET with no body names a length: $(head -c 400 "$readonly_capture")"
  fi
  assertions=$((assertions + 1))
  if grep -q 'hs-dummy-verify' "$readonly_capture" 2>/dev/null; then
    fail "$name/readonly-dummy" "the forwarded GET carries the session's dummy key"
  fi
  assertions=$((assertions + 1))
  rm -rf "$root"
}

# the egress proxy, on the wire and with no daemon and no internet. What it proves is the four
# refusals spec item 2 names — anything that is not CONNECT, a port that is not 443, a host that is not on
# the allow-list, and a name that resolves inside the machine *even when it is on the list* — plus that the
# log line attributes the request to the session in the proxy username. The allow path needs a real
# allow-listed host, so it is a unit test over a local echo server (`src/egress.rs`) and the story's demo;
# a gate case that claimed to prove it would be proving nothing, or would need the internet.
case_egress_proxy() {
  local name=case_egress_proxy log="$WORK/egress.log" statuses port proxy_pid
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak HTTP to the proxy (src/egress.rs covers the wire)\n' "$name"
    return 0
  fi
  # A port the kernel gives us, then released: the proxy binds it a moment later, which is the same bet
  # `tests/` make when they ask for port 0.
  port="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"
  "$artifact" proxy egress --listen "127.0.0.1:$port" --allow crates.io --allow localhost \
    >"$log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the egress proxy is listening' "$log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  grep -q "listen=127.0.0.1:$port" "$log" ||
    fail "$name/listen" "the proxy did not report its bound address: $(cat "$log")"
  # `allow=2` is the list it was given, so a proxy that read nothing is visible.
  grep -q 'allow=2' "$log" || fail "$name/allow" "the proxy did not report its allow-list: $(cat "$log")"

  # Four questions, one driver, one line of the form `<label> status` per answer. The proxy closes each
  # connection after answering, which is why a fresh socket is opened per request.
  statuses="$(python3 - "$port" <<'PY'
import base64, socket, sys

port = int(sys.argv[1])

def ask(head):
    with socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
        sock.sendall(head.encode())
        answer = b""
        while True:
            chunk = sock.recv(4096)
            if not chunk:
                break
            answer += chunk
    return answer.decode("utf-8", "replace")

session = base64.b64encode(b"abcdef0123456789:pw").decode()
questions = [
    ("method", "GET http://crates.io/ HTTP/1.1\r\nHost: crates.io\r\n\r\n"),
    ("port", "CONNECT crates.io:80 HTTP/1.1\r\n\r\n"),
    ("listed", "CONNECT example.com:443 HTTP/1.1\r\nProxy-Authorization: Basic %s\r\n\r\n" % session),
    ("inside", "CONNECT localhost:443 HTTP/1.1\r\n\r\n"),
]
for label, head in questions:
    answer = ask(head)
    print(label, answer.split("\r\n", 1)[0])
PY
)" || fail "$name/driver" "the python3 driver failed"

  check "$name/not-connect" "method HTTP/1.1 405 Method Not Allowed" \
    "$(grep '^method ' <<<"$statuses")"
  check "$name/not-443" "port HTTP/1.1 403 Forbidden" "$(grep '^port ' <<<"$statuses")"
  check "$name/not-listed" "listed HTTP/1.1 403 Forbidden" "$(grep '^listed ' <<<"$statuses")"
  # `localhost` **is** on the allow-list and is refused anyway: the address rule wins (item 2's
  # "regardless of the allow-list"), and this is the assertion that would pass if the check were skipped
  # for a listed name.
  check "$name/inside" "inside HTTP/1.1 403 Forbidden" "$(grep '^inside ' <<<"$statuses")"

  # One line per answer, with the session id from the proxy username, the host and both byte counts: the
  # refusal is what the operator (and this case) can grep.
  grep -q 'session=abcdef0123456789 host=example.com status=not-listed' "$log" ||
    fail "$name/attribution" "the log line did not attribute the request to the session: $(cat "$log")"
  grep -q 'host=localhost status=inside' "$log" ||
    fail "$name/inside-log" "the inside refusal is not in the log: $(cat "$log")"
  grep -q 'bytes_up=0 bytes_down=0' "$log" ||
    fail "$name/bytes" "a refusal did not log its bytes: $(cat "$log")"
  assertions=$((assertions + 3))

  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true
}

# the pinned-source proxy on the wire with no daemon and no internet: its fixed allow-list comes from
# `pins/pinned-hosts.txt`, an arbitrary destination is refused 403, the port and method gates are the policy's, and
# `--allow-host` only narrows the fixed pins (an outside host is refused before the listener binds). The inside-
# resolution refusal is `tests/pinned.rs`'s fake seam, and the real-destination probe and a session's network are
# `case_images`'s and `case_internet_toggle`'s.
case_pinned_proxy() {
  local name=case_pinned_proxy log="$WORK/pinned.log" statuses port proxy_pid pinned_expected answer code
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak HTTP to the proxy (src/pinned.rs covers the wire)\n' "$name"
    return 0
  fi
  pinned_expected="$(grep -cv '^[[:space:]]*\(#\|$\)' "$repo_root/pins/pinned-hosts.txt")"
  [ "$pinned_expected" -gt 0 ] ||
    fail "$name/pins" "pins/pinned-hosts.txt names no host"
  port="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"
  "$artifact" proxy pinned --listen "127.0.0.1:$port" >"$log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the pinned proxy is listening' "$log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  grep -q "listen=127.0.0.1:$port" "$log" ||
    fail "$name/listen" "the pinned proxy did not report its bound address: $(cat "$log")"
  grep -q "allow=$pinned_expected" "$log" ||
    fail "$name/allow" "the pinned proxy did not report the fixed pin count $pinned_expected: $(cat "$log")"

  statuses="$(python3 - "$port" <<'PY'
import socket, sys

port = int(sys.argv[1])

def ask(head):
    with socket.create_connection(("127.0.0.1", port), timeout=10) as sock:
        sock.sendall(head.encode())
        answer = b""
        while True:
            chunk = sock.recv(4096)
            if not chunk:
                break
            answer += chunk
    return answer.decode("utf-8", "replace")

questions = [
    ("not-listed", "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com\r\n\r\n"),
    ("not-443", "CONNECT deb.debian.org:80 HTTP/1.1\r\n\r\n"),
    ("not-http", "GET https://deb.debian.org/ HTTP/1.1\r\n\r\n"),
    ("not-get", "POST http://deb.debian.org/ HTTP/1.1\r\nHost: deb.debian.org\r\n\r\n"),
    ("malformed", "GET /not-absolute HTTP/1.1\r\n\r\n"),
]
for label, head in questions:
    answer = ask(head)
    print(label, answer.split("\r\n", 1)[0])
PY
)" || fail "$name/driver" "the python3 driver failed"
  check "$name/not-listed" "not-listed HTTP/1.1 403 Forbidden" \
    "$(grep '^not-listed ' <<<"$statuses")"
  check "$name/not-443" "not-443 HTTP/1.1 403 Forbidden" \
    "$(grep '^not-443 ' <<<"$statuses")"
  check "$name/not-http" "not-http HTTP/1.1 403 Forbidden" \
    "$(grep '^not-http ' <<<"$statuses")"
  check "$name/not-get" "not-get HTTP/1.1 400 Bad Request" \
    "$(grep '^not-get ' <<<"$statuses")"
  check "$name/malformed" "malformed HTTP/1.1 400 Bad Request" \
    "$(grep '^malformed ' <<<"$statuses")"
  grep -q 'host=example.com status=not-listed' "$log" ||
    fail "$name/log" "the refusal was not logged with its host and reason: $(cat "$log")"
  assertions=$((assertions + 1))
  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true

  # `--allow-host` can only narrow the fixed pins: an outside host is refused before the listener binds, and a pinned
  # host narrows the logged allow-list to one.
  code=0
  answer="$("$artifact" proxy pinned --listen "127.0.0.1:0" --allow-host localhost 2>&1)" || code=$?
  check "$name/allow-host/exit" 1 "$code"
  case "$answer" in
    *'not on the fixed pinned-source allow-list'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/allow-host/refusal" "an --allow-host outside the fixed pins was not refused: $answer" ;;
  esac

  log="$WORK/pinned-narrow.log"
  port="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"
  "$artifact" proxy pinned --listen "127.0.0.1:$port" --allow-host deb.debian.org >"$log" 2>&1 &
  proxy_pid=$!
  for _ in $(seq 1 100); do
    grep -q 'the pinned proxy is listening' "$log" 2>/dev/null && break
    kill -0 "$proxy_pid" 2>/dev/null || break
    sleep 0.05
  done
  grep -q 'allow=1' "$log" ||
    fail "$name/narrow/allow" "the pinned proxy did not narrow the fixed pins to the one --allow-host: $(cat "$log")"
  assertions=$((assertions + 1))
  kill -TERM "$proxy_pid" 2>/dev/null || true
  wait "$proxy_pid" 2>/dev/null || true
}

# The TLS proxy in its sandbox shape: `holosmith proxy tls` reads the machine config, derives its one site name from
# `control_origin`, discovers the tailnet IPv4 through `ip`, renders the internal-CA Caddyfile at
# `<data_root>/tls/Caddyfile`, exposes the root certificate as a relative symlink, and execs a fake `caddy` here.
# Origin and tailnet refusals come before any state is written; no daemon or network is involved. The stand-in scripts
# and expected Caddyfile are the shared fixtures under `crates/holosmith-proxy/tests/fixtures/tls/`.
case_tls_proxy() {
  local name=case_tls_proxy root="$repo_root/target/verify-tls-proxy-$$"
  local fixtures="$repo_root/crates/holosmith-proxy/tests/fixtures/tls"
  local bin="$root/bin" data="$root/custom-data" config="$root/config.toml"
  local ip_file="$root/ip-output" capture="$root/caddy.capture" ip_capture="$root/ip.capture"
  local moved="$root/moved-data" second_capture="$root/caddy-second.capture"
  local expected_caddy caddyfile root_cert status origin i line
  rm -rf "$root"
  mkdir -p "$bin" "$root/empty-bin" || fail "$name/mkdir" "could not create $root"
  cp "$fixtures/ip" "$bin/ip" || fail "$name/fixture-ip" "could not copy the shared fake ip fixture"
  cp "$fixtures/caddy" "$bin/caddy" || fail "$name/fixture-caddy" "could not copy the shared fake caddy fixture"
  chmod 0755 "$bin/ip" "$bin/caddy"
  cp "$fixtures/ip-output" "$ip_file" || fail "$name/fixture-ip-output" "could not copy the shared ip output fixture"

  # A non-HTTPS, port-0 or invalid-port origin is refused before `ip` runs and before `<data_root>/tls` exists.
  i=0
  for origin in "http://laptop.tailnet.ts.net" "https://laptop.tailnet.ts.net:0" "https://laptop.tailnet.ts.net:abc" "https://laptop{evil}"; do
    i=$((i+1))
    printf 'control_origin = "%s"\ndata_root = "%s"\nprojects_root = "%s"\n' "$origin" "$data" "$root/projects" > "$config"
    rm -f "$capture" "$ip_capture"
    status=0
    PATH="$bin:$PATH" TLS_IP_FILE="$ip_file" TLS_IP_CAPTURE="$ip_capture" TLS_CAPTURE="$capture" TLS_CREATE_ROOT=1 \
      "$artifact" --config "$config" proxy tls >"$root/out" 2>"$root/err" || status=$?
    check "$name/origin-$i/exit" 1 "$status"
    grep -qF 'control_origin' "$root/err" || fail "$name/origin-$i/field" "the refusal does not name control_origin: $(cat "$root/err")"
    grep -qF "$origin" "$root/err" || fail "$name/origin-$i/value" "the refusal does not name the configured origin: $(cat "$root/err")"
    grep -qF 'https://<tailnet name>' "$root/err" || fail "$name/origin-$i/advice" "the refusal does not name the https:// repair: $(cat "$root/err")"
    assertions=$((assertions + 3))
    [ ! -e "$capture" ] || fail "$name/origin-$i/caddy" "caddy was invoked for a refused origin: $(cat "$capture")"
    [ ! -e "$ip_capture" ] || fail "$name/origin-$i/ip" "ip was invoked before the origin check: $(cat "$ip_capture")"
    [ ! -e "$data/tls" ] || fail "$name/origin-$i/state" "tls state was written for a refused origin"
    assertions=$((assertions + 3))
  done

  printf 'control_listen = "127.0.0.1:9443"\ncontrol_origin = "https://laptop.tailnet.ts.net:8080"\ndata_root = "%s"\nprojects_root = "%s"\n' "$data" "$root/projects" > "$config"

  # No tailnet interface: the mode fails closed and writes no state; it never falls back to another address.
  rm -f "$capture" "$ip_capture"
  status=0
  PATH="$root/empty-bin" TLS_CAPTURE="$capture" TLS_CREATE_ROOT=1 \
    "$artifact" --config "$config" proxy tls >"$root/out" 2>"$root/err" || status=$?
  check "$name/absent-ip/exit" 1 "$status"
  grep -qF 'iproute2' "$root/err" || fail "$name/absent-ip/iproute2" "the missing-ip refusal does not name iproute2: $(cat "$root/err")"
  grep -qF 'tailscale0' "$root/err" || fail "$name/absent-ip/interface" "the missing-ip refusal does not name tailscale0: $(cat "$root/err")"
  assertions=$((assertions + 2))
  [ ! -e "$capture" ] || fail "$name/absent-ip/caddy" "caddy was invoked without ip"
  [ ! -e "$data/tls" ] || fail "$name/absent-ip/state" "tls state was written without ip"
  assertions=$((assertions + 2))

  # A failing `ip` (no tailscale0 device), empty output, malformed address and multiple addresses are all refused.
  i=0
  for case_spec in 'fail|' 'empty|' 'malformed|7: tailscale0    inet 100.64.0.7/33 scope global tailscale0' 'multiple|7: tailscale0    inet 100.64.0.7/32 scope global tailscale0\n7: tailscale0    inet 100.64.0.8/32 scope global tailscale0'; do
    i=$((i+1))
    case_key="${case_spec%%|*}"
    case_text="${case_spec#*|}"
    rm -f "$capture" "$ip_capture"
    status=0
    if [ "$case_key" = fail ]; then
      PATH="$bin:$PATH" TLS_IP_CAPTURE="$ip_capture" TLS_IP_FILE="$ip_file" TLS_IP_STATUS=1 \
        TLS_IP_STDERR='Device "tailscale0" does not exist.' TLS_CAPTURE="$capture" TLS_CREATE_ROOT=1 \
        "$artifact" --config "$config" proxy tls >"$root/out" 2>"$root/err" || status=$?
    else
      printf '%b\n' "$case_text" > "$ip_file"
      PATH="$bin:$PATH" TLS_IP_CAPTURE="$ip_capture" TLS_IP_FILE="$ip_file" TLS_CAPTURE="$capture" TLS_CREATE_ROOT=1 \
        "$artifact" --config "$config" proxy tls >"$root/out" 2>"$root/err" || status=$?
    fi
    check "$name/tailnet-$i/exit" 1 "$status"
    grep -qF 'tailscale0' "$root/err" || fail "$name/tailnet-$i/interface" "the tailnet refusal does not name tailscale0: $(cat "$root/err")"
    grep -qF 'Tailscale' "$root/err" || fail "$name/tailnet-$i/tailscale" "the tailnet refusal does not name Tailscale: $(cat "$root/err")"
    grep -qF 'Headscale' "$root/err" || fail "$name/tailnet-$i/headscale" "the tailnet refusal does not name Headscale: $(cat "$root/err")"
    assertions=$((assertions + 3))
    [ ! -e "$capture" ] || fail "$name/tailnet-$i/caddy" "caddy was invoked for refused tailnet output: $(cat "$capture")"
    [ ! -e "$data/tls" ] || fail "$name/tailnet-$i/state" "tls state was written for refused tailnet output"
    assertions=$((assertions + 2))
  done

  # Restore the valid tailnet output and run the valid arm: state under a configurable data root, rendered Caddyfile,
  # exact Caddy hand-over, modes and relative root-certificate symlink. `control_listen` is a custom loopback port,
  # so the rendered upstream comes from the configured listener rather than a hardcoded default.
  cp "$fixtures/ip-output" "$ip_file"
  rm -f "$capture" "$ip_capture"
  status=0
  PATH="$bin:$PATH" TLS_IP_CAPTURE="$ip_capture" TLS_IP_FILE="$ip_file" TLS_CAPTURE="$capture" \
    TLS_CREATE_ROOT=1 TLS_ROOT_BYTES='ca-root-from-gate' \
    "$artifact" --config "$config" proxy tls >"$root/out" 2>"$root/err" || status=$?
  check "$name/valid/exit" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/valid" "proxy tls failed: $(cat "$root/err")"
  check "$name/valid/ip-call" '-4 -o addr show dev tailscale0' "$(cat "$ip_capture")"
  caddyfile="$data/tls/Caddyfile"
  for line in 'arg1=run' 'arg2=--config' "arg3=$caddyfile" 'arg4=--adapter' 'arg5=caddyfile' \
    "XDG_DATA_HOME=$data/tls" "XDG_CONFIG_HOME=$data/tls/config"; do
    grep -qxF "$line" "$capture" || fail "$name/caddy-call" "caddy capture misses '$line': $(cat "$capture")"
    assertions=$((assertions + 1))
  done
  check "$name/caddy/lines" 7 "$(wc -l < "$capture" | tr -d ' ')"
  expected_caddy="$(cat "$fixtures/Caddyfile.expected")"
  expected_caddy="$(printf '%s\n' "$expected_caddy" | sed 's#https://laptop.tailnet.ts.net#https://laptop.tailnet.ts.net:8080#; s#127.0.0.1:8080#127.0.0.1:9443#')"
  check "$name/caddyfile" "$expected_caddy" "$(cat "$caddyfile")"
  case "$(cat "$caddyfile")" in
    *0.0.0.0*) fail "$name/caddyfile/bind" "the Caddyfile names 0.0.0.0" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  case "$(cat "$caddyfile")$(cat "$capture")" in
    *deps*|*Egress*) fail "$name/caddyfile/egress" "the TLS proxy carries a deps/Egress reference" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  check "$name/mode/tls" 700 "$(stat -c '%a' "$data/tls")"
  check "$name/mode/config" 700 "$(stat -c '%a' "$data/tls/config")"
  check "$name/mode/caddyfile" 600 "$(stat -c '%a' "$caddyfile")"
  root_cert="$data/tls/root.crt"
  if [ -L "$root_cert" ]; then assertions=$((assertions + 1)); else fail "$name/root/symlink" "root.crt is not a symlink"; fi
  check "$name/root/link" 'caddy/pki/authorities/local/root.crt' "$(readlink "$root_cert")"
  check "$name/root/bytes" 'ca-root-from-gate' "$(cat "$root_cert")"
  check "$name/root/target-mode" 600 "$(stat -c '%a' "$data/tls/caddy/pki/authorities/local/root.crt")"
  case "$(cat "$capture")" in
    *'/var/lib/holosmith'*) fail "$name/custom-data" "the capture used the default data root: $(cat "$capture")" ;;
    *) assertions=$((assertions + 1)) ;;
  esac

  # Moving the whole data root keeps the relative root-certificate symlink resolving to the same bytes.
  mv "$data" "$moved" || fail "$name/move" "could not move $data to $moved"
  printf 'control_listen = "127.0.0.1:9443"\ncontrol_origin = "https://laptop.tailnet.ts.net:8080"\ndata_root = "%s"\nprojects_root = "%s"\n' "$moved" "$root/projects" > "$config"
  status=0
  PATH="$bin:$PATH" TLS_IP_CAPTURE="$ip_capture" TLS_IP_FILE="$ip_file" TLS_CAPTURE="$second_capture" \
    "$artifact" --config "$config" proxy tls >"$root/out2" 2>"$root/err2" || status=$?
  check "$name/moved/exit" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/moved" "proxy tls failed after moving the data root: $(cat "$root/err2")"
  grep -qxF "arg3=$moved/tls/Caddyfile" "$second_capture" || fail "$name/moved/caddyfile" "the moved run did not name the moved Caddyfile: $(cat "$second_capture")"
  grep -qxF "XDG_DATA_HOME=$moved/tls" "$second_capture" || fail "$name/moved/data" "the moved run did not use the moved data home: $(cat "$second_capture")"
  assertions=$((assertions + 2))
  check "$name/moved/link" 'caddy/pki/authorities/local/root.crt' "$(readlink "$moved/tls/root.crt")"
  check "$name/moved/bytes" 'ca-root-from-gate' "$(cat "$moved/tls/root.crt")"
  rm -rf "$root"
}

#  (V6): the Internet-access checkbox is **topology**, not configuration. Two real sessions, one per
# setting, both taken through the production path (a create's network step is what `apply_egress_proxy` joins the
# machine's egress proxy from), and three measurements on each session's own network.
#
# The image has no `curl` (measured), so V6's `curl --noproxy '*'` and "a non-listed host through the proxy" are
# asked by node — the same `net.connect` the self-test's probe is built on, for the same reason ADR-0044 gives.
# What the case asserts, per network:
#
#   direct  the internet, asked directly. **Unreachable in both cases**: the checkbox opens a proxy, it does not
#           give the session a route, and a case that only checked the `on` half would pass a build that had
#           stopped being internal at all.
#   proxy   the egress proxy's alias. It must not resolve in the `off` case (`EAI_AGAIN` when nothing is
#           attached — measured) and must answer `403` for a host that is not on the allow-list in the `on` one.
#   mcp     the MCP proxy's alias, which is joined by **the file rather than the checkbox**: `connected` with the
#           checkbox off *and* with it on, because this boot's `[linear] mcp` is `write` and a session whose agent is
#           configured with Linear may reach that one proxy either way (ADR-0157). The egress proxy, one line up, is
#           then the checkbox's alone — which is what the pair measures.
#
# Then the halves that no container can show: `docker inspect`'s environment (identical modulo the session id,
# which is the acceptance's "the difference is topology, not configuration"), the `mcp-proxy` facts (alias, read-only
# directory mount, `--cap-drop ALL`), each session's own `pi-home/mcp.json` (the entry named for the machine and the
# proxy's alias with the table's full endpoint, on **both** sessions, and on the off session that address is now one it
# reaches),
# the two real keys' absence from every session directory and container, and a `kill` + `resume` pair after which
# the network's endpoint count is the joins' own answers: **4** for the off session — the session, `key-proxy`, which is
# joined unconditionally, `mcp-proxy`, which is joined by the file, and `pinned-proxy`, which is joined on every session — and
# **5** for the on one, the same four plus `egress-proxy`, which is `apply_egress_proxy`'s and exists only when the row
# allows Internet access. That is the assertion a wrong flag cannot survive, and the only proof that a resume keeps the choice
# — and that `mcp-proxy` comes back for a session it was detached from. Its `[linear] mcp` is `write` for both sessions,
# because the mode is the machine's and the checkbox is the row's.
case_internet_toggle() {
  # daemon-only: two real networks, and the endpoint count that answers whether traffic moves
  local name=case_internet_toggle image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-toggle-$$"
  # Two statements, not one `local`: `local` is a command, so `projects="$root/projects"` on the same line would
  # expand `$root` before it is set, and `set -u` makes that an error rather than an empty path (case_backup's
  # lesson).
  local projects="$root/projects"
  local data="$root/data"
  local off_id="" on_id="" body label id verdicts env_off env_on got count want running why pair key_mounts
  local mcp_running
  local mcp_networks mcp_source mcp_rw mcp_mounts mcp_caps mcp_privileges mcp_text mcp_from_file
  # The probe's verdict words, spelled the way the `case` patterns below need them: a shell `$CONNECTING` would be
  # an unbound variable, because the node constants live inside the heredoc where the shell cannot see them.
  local not_listed="HTTP/1.1 403 Forbidden"
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (case_internet_toggle and case_container_mounts are the same check)\n' "$name"
    return 0
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$image"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$projects/holosmith" || fail "$name/mkdir" "could not create $projects/holosmith"
  if ! ensure_gate_proxies; then
    skip 'SKIP %s: fixed proxy fixtures unavailable (%s) (case_internet_toggle needs all four)\n' "$name" "${gate_proxy_state:-unavailable}"
    start_controller
    return 0
  fi
  git -C "$projects/holosmith" init --quiet . ||
    fail "$name/git" "git init did not work in $projects/holosmith"
  git -C "$projects/holosmith" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"
  # `allow = ["crates.io"]` on purpose: a 403 is only evidence of an allow-list if the list is not empty.
  # `[linear] mcp = "write"` on purpose too: it is what makes every start write the session's `mcp.json`, so the
  # file the assertions below read is the backend's rather than an operator's.
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n\n[egress]\nallow = ["crates.io"]\n\n[linear]\nmcp = "write"\n' \
    "$owner" "$projects" "$data" "$image" >"$WORK/config-toggle.toml"
  # Two real keys are present for this boot, so "the session never sees them" is measured rather than true by
  # absence: one provider key and one tool key. The session's own `models.json` and `mcp.json` carry the dummy; `hs_key`
  # and `hs_mcp` are the only two mounts of the store's **directory**, and a session's container mounts neither (the
  # two keyed proxies read it, and a file mount would pin the inode a rename replaces).
  printf 'sk-ant-toggle-real-do-not-leak\n' |
    "$artifact" --config "$WORK/config-toggle.toml" key set anthropic >/dev/null ||
    fail "$name/key-set" "could not seed the toggle boot's provider key"
  printf 'lin_api_toggle_real_do_not_leak\n' |
    "$artifact" --config "$WORK/config-toggle.toml" key set linear >/dev/null ||
    fail "$name/key-set-tool" "could not seed the toggle boot's tool key"
  start_controller "$WORK/config-toggle.toml" "$data"

  # `wait_for_idle_docker`, not `wait_for_idle_id`: a Docker create ends with the terminal's first bytes, which is
  # what "ready" is (ADR-0137).
  # The two creates. The only difference between them is the body's `network`, which is the point.
  for label in off on; do
    if [ "$label" = off ]; then
      body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high","network":false}'
    else
      body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high","network":true}'
    fi
    fetch_body "${name}_${label}_create" POST /api/sessions "$body" \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-toggle-$label" ||
      fail "${name}_${label}_create/no_answer" "POST /api/sessions did not answer"
    expect_status "${name}_${label}_create" "$(answer "${name}_${label}_create")" 202
    body="$(cat "$WORK/responses/${name}_${label}_create.body")"
    id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
    [ -n "$id" ] || fail "${name}_${label}_create/id" "the response names no id: $body"
    # The row carries the choice, and that is what the topology is derived from (acceptance bullet 4).
    printf '%s\n' "$body" | grep -qF "\"network\":$([ "$label" = on ] && echo true || echo false)" ||
      fail "${name}_${label}_create/network" "the row does not carry the choice it was given: $body"
    assertions=$((assertions + 1))
    # Both ids, so a `fail` between the creates and the deletes leaves neither container nor network behind.
    if [ "$label" = off ]; then
      off_id="$id"
      docker_session_id="$id"
    else
      on_id="$id"
      docker_second_session_id="$id"
    fi
    wait_for_idle_docker "${name}_${label}_idle" "$id"
    docker network inspect "$(session_network_name "$id")" >/dev/null 2>&1 ||
      fail "${name}_${label}_network" "the create left no $(session_network_name "$id") network"
    assertions=$((assertions + 1))
  done

  # The session's own MCP configuration: written on every start beside `models.json`, naming the proxy by its
  # container alias and the full endpoint the tool table holds, with the exposure a large server is reached through.
  # This file is what makes `hs_mcp`'s join useful rather than merely present, and it is present on **both** sessions
  # because which of them may reach the proxy is the row's and not the file's.
  for pair in "off:$off_id" "on:$on_id"; do
    label="${pair%%:*}"
    id="${pair##*:}"
    mcp_text="$(cat "$data/sessions/$id/pi-home/mcp.json" 2>/dev/null)" ||
      fail "${name}_${label}_mcp_file" "the session has no pi-home/mcp.json: $data/sessions/$id/pi-home"
    # The entry's key, not just its contents: the name is the machine's, because pi lets a repository replace a global
    # entry of the same name and a session's file is the global scope (ADR-0102). `case` with a quoted expansion, so
    # the pattern is the literal words the file carries rather than a regular expression reading them.
    case "$mcp_text" in
      *'"holosmith-linear"'*)
        assertions=$((assertions + 1))
        ;;
      *)
        fail "${name}_${label}_mcp_name" "mcp.json's entry is not named for the machine: $mcp_text"
        ;;
    esac
    case "$mcp_text" in
      *'"http://mcp-proxy:8090/linear/mcp"'*)
        assertions=$((assertions + 1))
        ;;
      *)
        fail "${name}_${label}_mcp_url" "mcp.json does not name the MCP proxy's full linear endpoint: $mcp_text"
        ;;
    esac
    case "$mcp_text" in
      *'"exposure": "deferred"'*)
        assertions=$((assertions + 1))
        ;;
      *)
        fail "${name}_${label}_mcp_exposure" "mcp.json does not defer the server's tools: $mcp_text"
        ;;
    esac
  done

  # The file names an address the **off** session can now reach, and this is that assertion spelled as one fact: the
  # host:port the file carries is the one the probe below answers on, read out of the file rather than assumed. It is
  # the pair ADR-0157 decided — the join follows the file — so a file naming a proxy no session resolves, or a proxy
  # joined for a session with no file, fails here.
  mcp_from_file="$(sed -n 's/.*"url": "http:\/\/\([^"]*\)".*/\1/p' \
    "$data/sessions/$off_id/pi-home/mcp.json" 2>/dev/null | head -1)"
  case "$mcp_from_file" in
    mcp-proxy:8090/*) assertions=$((assertions + 1)) ;;
    *)
      fail "${name}_off_mcp_endpoint" \
        "the off session's mcp.json names no MCP proxy endpoint: '${mcp_from_file}'"
      ;;
  esac

  # The probe, one line per question. `node -e` because this image has node and no curl.
  cat >"$WORK/toggle-probe.js" <<'PROBE'
const net = require("net");
// One line per question, and the verdicts are the shell patterns' contract: `connect` resolves `connected` or a
// code (`ENETUNREACH` on an internal network), and `ask` resolves a status line or a code. The words live here
// and nowhere else in the probe — a constant the shell cannot read is a comment that looks like a source of truth.
const direct = () =>
  new Promise((resolve) => {
    const socket = net.connect({ host: "1.1.1.1", port: 443 });
    socket.setTimeout(3000);
    socket.on("connect", () => {
      socket.destroy();
      resolve("connected");
    });
    socket.on("timeout", () => {
      socket.destroy();
      resolve("timed out");
    });
    socket.on("error", (error) => resolve(String(error.code || error.message)));
  });
const key = () =>
  new Promise((resolve) => {
    const socket = net.connect({ host: "key-proxy", port: 8080 });
    socket.setTimeout(3000);
    socket.on("connect", () => {
      socket.destroy();
      resolve("connected");
    });
    socket.on("timeout", () => {
      socket.destroy();
      resolve("timed out");
    });
    socket.on("error", (error) => resolve(String(error.code || error.message)));
  });
const mcp = () =>
  new Promise((resolve) => {
    const socket = net.connect({ host: "mcp-proxy", port: 8090 });
    socket.setTimeout(3000);
    socket.on("connect", () => {
      socket.destroy();
      resolve("connected");
    });
    socket.on("timeout", () => {
      socket.destroy();
      resolve("timed out");
    });
    socket.on("error", (error) => resolve(String(error.code || error.message)));
  });
const askOn = (host, port, head) =>
  new Promise((resolve) => {
    const socket = net.connect({ host, port });
    let answer = "";
    socket.setTimeout(5000);
    socket.on("connect", () => socket.write(head));
    socket.on("data", (chunk) => {
      answer += chunk;
    });
    socket.on("close", () => resolve(answer.split("\r\n")[0] || "closed"));
    socket.on("timeout", () => {
      socket.destroy();
      resolve("timed out");
    });
    // No auth header: the username is attribution, not a check (ADR-0045), and a probe that had to invent one
    // would be testing the wrong thing.
    socket.on("error", (error) => resolve(String(error.code || error.message)));
  });
const ask = (head) => askOn("egress-proxy", 3128, head);
const pinned = (head) => askOn("pinned-proxy", 3129, head);
(async () => {
  console.log(`direct ${await direct()}`);
  console.log(`key ${await key()}`);
  console.log(`mcp ${await mcp()}`);
  console.log(`proxy ${await ask("CONNECT example.com:443 HTTP/1.1\r\nHost: example.com\r\n\r\n")}`);
  console.log(`pinned ${await pinned("CONNECT example.com:443 HTTP/1.1\r\nHost: example.com\r\n\r\n")}`);
})();
PROBE

  for label in off on; do
    if [ "$label" = off ]; then id="$off_id"; else id="$on_id"; fi
    verdicts="$(docker run --rm --network "$(session_network_name "$id")" "$image" node -e "$(cat "$WORK/toggle-probe.js")" \
      2>"$WORK/responses/${name}_${label}_probe.err")" ||
      fail "${name}_${label}_probe" "the probe container failed: $(cat "$WORK/responses/${name}_${label}_probe.err")"
    # The pass is a *code*, spelled out rather than "anything that is not one of those two": an unrecognised word
    # from a changed probe would otherwise pass this check silently, which is the vacuous-assertion trap the gate
    # has been bitten by twice.
    case "$verdicts" in
      *"direct connected"* | *"direct refused"*)
        fail "${name}_${label}_direct" "the session reached 1.1.1.1 directly, so its network is not internal: $verdicts"
        ;;
      *"direct ENETUNREACH"* | *"direct EHOSTUNREACH"* | *"direct ENETDOWN"* | *"direct timed out"*)
        assertions=$((assertions + 1))
        ;;
      *)
        fail "${name}_${label}_direct" "the probe printed no direct verdict this case can read: $verdicts"
        ;;
    esac
    # The key proxy is the one address a session may reach in **both** cases (spec item 2): a model call
    # must work with the Internet-access checkbox off, so a missing alias is a key-proxy join bug rather than
    # a checkbox bug. The probe only proves the TCP alias resolves and accepts; the dummy-key check is
    # `case_key_proxy`'s and the provider path is that story's.
    case "$verdicts" in
      *"key connected"*)
        assertions=$((assertions + 1))
        ;;
      *)
        fail "${name}_${label}_key" "the key proxy's alias did not answer on the session network: $verdicts"
        ;;
    esac
    case "$verdicts" in
      *"pinned HTTP/1.1 403 Forbidden"*)
        assertions=$((assertions + 1))
        ;;
      *)
        fail "${name}_${label}_pinned" "the pinned-source proxy did not refuse an arbitrary host on the session network: $verdicts"
        ;;
    esac
    if [ "$label" = off ]; then
      case "$verdicts" in
        *"proxy EAI_AGAIN"* | *"proxy ENOTFOUND"*)
          assertions=$((assertions + 1))
          ;;
        *)
          fail "${name}_off_proxy" "a session that asked for no internet resolved or reached the egress proxy: $verdicts"
          ;;
      esac
      # The MCP proxy answers on the off session's network, and that is the decision rather than an oversight: the join
      # follows the file (`[linear] mcp` is `write` for this boot) and not the checkbox, so a session with no Internet
      # access still reaches Linear through the one proxy that spends the key (ADR-0157). What is *not* reachable by it
      # is anything but the tool table's one host — and the egress proxy's silence, one arm up, is the other half.
      case "$verdicts" in
        *"mcp connected"*)
          assertions=$((assertions + 1))
          ;;
        *)
          # The on arm's two causes, verbatim: a machine where `holosmith-proxy:<version>` is absent runs no `hs_mcp` (a
          # supported machine), and a proxy that runs but was never joined is the file's join not happening. A SKIP has
          # to name evidence the boot printed, or it would be a green run over the bug this case exists for.
          running="$(docker inspect "$(proxy_container_name mcp)" --format '{{.State.Running}}' 2>/dev/null | tr -d '\r')"
          if [ "$running" != "true" ]; then
            why="$(grep -i 'MCP proxy' "$controller_err" | tr '\n' ' ' || true)"
            [ -n "$why" ] ||
              fail "${name}_off_mcp" "the MCP proxy is not running and the boot said nothing about it: $verdicts"
            skip 'SKIP %s/off: the MCP proxy is not running, so the off half cannot be measured (the boot said: %s)\n' \
              "$name" "$why"
          else
            fail "${name}_off_mcp" \
              "the MCP proxy is running and was not on the off session's network, so a session with no Internet access \
               reaches no Linear tools: $verdicts"
          fi
          ;;
      esac
    else
      case "$verdicts" in
        *"mcp connected"*)
          assertions=$((assertions + 1))
          ;;
        *)
          # The egress arm's two causes, verbatim: a machine where `holosmith-proxy:<version>` is absent runs no
          # `hs_mcp` (`start_mcp` warns and the boot continues, which is a supported machine), and a proxy that runs
          # but was never joined to this session's network is the checkbox not working. `EAI_AGAIN` cannot tell them
          # apart; one `docker inspect` can, and the SKIP names evidence the boot actually printed.
          running="$(docker inspect "$(proxy_container_name mcp)" --format '{{.State.Running}}' 2>/dev/null | tr -d '\r')"
          if [ "$running" != "true" ]; then
            # `|| true` on purpose: `set -e` would take a `grep` that found nothing as the run's end, and "found
            # nothing" is the state the `[ -n "$why" ]` below refuses by name.
            why="$(grep -i 'MCP proxy' "$controller_err" | tr '\n' ' ' || true)"
            [ -n "$why" ] ||
              fail "${name}_on_mcp" "the MCP proxy is not running and the boot said nothing about it: $verdicts"
            skip 'SKIP %s/on: the MCP proxy is not running, so the on half cannot be measured (the boot said: %s)\n' \
              "$name" "$why"
          else
            fail "${name}_on_mcp" \
              "the MCP proxy is running and was not on the on session's network, so the checkbox did not change \
               reachability: $verdicts"
          fi
          ;;
      esac
      case "$verdicts" in
        *"proxy $not_listed"*)
          assertions=$((assertions + 1))
          ;;
        *)
          # The two causes of "the alias does not answer" are different facts and only one of them is this
          # story's: a machine whose proxy container is **not running** (a supported machine)
          # and a proxy that runs but was never joined to this session's network — which is the checkbox not
          # working. `EAI_AGAIN` cannot tell them apart; one `docker inspect` can. A SKIP therefore has to name
          # evidence the boot actually printed, or it would be a green run over the bug the case exists for.
          running="$(docker inspect "$(proxy_container_name egress)" --format '{{.State.Running}}' 2>/dev/null | tr -d '\r')"
          if [ "$running" != "true" ]; then
            why="$(grep -i 'egress proxy' "$controller_err" | tr '\n' ' ' || true)"
            [ -n "$why" ] ||
              fail "${name}_on_proxy" "the egress proxy is not running and the boot said nothing about it: $verdicts"
            skip 'SKIP %s/on: the egress proxy is not running, so the on half cannot be measured (the boot said: %s)\n' \
              "$name" "$why"
          else
            fail "${name}_on_proxy" \
              "the egress proxy is running and was not on the on session's network, so the checkbox did not change \
               reachability: $verdicts"
          fi
          ;;
      esac
    fi
  done

  # The real keys are in `keys.toml` and nowhere a session can reach: not in the session's directory (which is a
  # mount), not in the container's environment, and not in its mounts. `models.json` and `mcp.json` are the two files
  # the agent reads that could carry a credential, and both carry the dummy — a tool's key is a real key like a
  # provider's, so the same grep covers both tables. The third file a start writes into the pi-home is `gitconfig`,
  # and it is not one of them: it holds the commit author's two strings, which every `git log` prints anyway.
  real_key='sk-ant-toggle-real-do-not-leak'
  real_tool_key='lin_api_toggle_real_do_not_leak'
  for id in "$off_id" "$on_id"; do
    for real in "$real_key" "$real_tool_key"; do
      if grep -R -F "$real" "$data/sessions/$id" >/dev/null 2>&1; then
        fail "${name}_$( [ "$id" = "$off_id" ] && echo off || echo on )_key_leak" \
          "a real key reached $data/sessions/$id"
      fi
      if docker inspect "$(session_container_name "$id")" --format '{{json .Config.Env}} {{json .Mounts}}' 2>/dev/null | grep -F "$real" >/dev/null; then
        fail "${name}_$( [ "$id" = "$off_id" ] && echo off || echo on )_container_key" \
          "a real key reached the session container's environment or mounts"
      fi
      assertions=$((assertions + 1))
    done
  done
  # The key proxy mounts the **directory** the key file lives in, not the file: `Store` writes `keys.toml` by
  # temp-file-and-rename, and a file bind mount pins the inode, so a proxy started before the first create would
  # keep reading the store as it was at mount time and answer `bad-key` for every session.
  # The assertion names the directory, and that the file is not a source of its own.
  key_mounts="$(docker inspect "$(proxy_container_name key)" --format '{{range .Mounts}}{{.Source}} {{end}}' 2>/dev/null)"
  case "$key_mounts" in
    *secrets/keys.toml*)
      fail "$name/key_mount" "the key proxy mounts the key file itself, which a rename cannot reach: $key_mounts"
      ;;
    *"/secrets "*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/key_mount" "the key proxy does not mount the key file's directory, so it cannot read it: $key_mounts"
      ;;
  esac
  assertions=$((assertions + 1))

  # `hs_mcp` is the third proxy, and its load-bearing facts are read off the container the boot started
  # (ADR-0099): the `egress` network and the alias a session's MCP configuration names, the store's **directory**
  # mounted read-only at its own path (the key proxy's rename reason), and `--cap-drop ALL`. A proxy that could open
  # a raw socket is not a proxy, and one that mounted the file would answer `bad-key` for every session created
  # after it started.
  mcp_networks="$(docker inspect "$(proxy_container_name mcp)" --format '{{json .NetworkSettings.Networks}}' 2>/dev/null | tr -d '\r')"
  case "$mcp_networks" in
    *'"mcp-proxy"'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/mcp_alias" "the MCP proxy carries no mcp-proxy alias, so no session resolves it: $mcp_networks" ;;
  esac
  case "$mcp_networks" in
    *'"verify-gate-proxies-'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/mcp_network" "the MCP proxy is not on the gate fixture network: $mcp_networks" ;;
  esac
  mcp_source="$(docker inspect "$(proxy_container_name mcp)" --format '{{range .Mounts}}{{.Source}}{{end}}' 2>/dev/null | tr -d '\r')"
  mcp_rw="$(docker inspect "$(proxy_container_name mcp)" --format '{{range .Mounts}}{{.RW}}{{end}}' 2>/dev/null | tr -d '\r')"
  mcp_mounts="$(docker inspect "$(proxy_container_name mcp)" --format '{{range .Mounts}}{{.Source}} {{end}}' 2>/dev/null | tr -d '\r')"
  case "$mcp_source" in
    */secrets) assertions=$((assertions + 1)) ;;
    *)
      fail "$name/mcp_mount" "the MCP proxy does not mount the key file's directory, so it cannot read the store: $mcp_mounts"
      ;;
  esac
  case "$mcp_rw" in
    *true*) fail "$name/mcp_mount_readonly" "the MCP proxy mounts a writable source: $mcp_rw" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  mcp_caps="$(docker inspect "$(proxy_container_name mcp)" --format '{{json .HostConfig.CapDrop}}' 2>/dev/null | tr -d '\r')"
  check "$name/mcp_capdrop" '["ALL"]' "$mcp_caps"
  mcp_privileges="$(docker inspect "$(proxy_container_name mcp)" --format '{{json .HostConfig.SecurityOpt}}' 2>/dev/null | tr -d '\r')"
  case "$mcp_privileges" in
    *no-new-privileges*) assertions=$((assertions + 1)) ;;
    *) fail "$name/mcp_privileges" "the MCP proxy may gain privileges: $mcp_privileges" ;;
  esac

  # The environment: identical in both cases once each session's own id is normalised — the acceptance's "the
  # difference is topology, not configuration", read off the containers the daemon is really running and over
  # **every** variable rather than the one the story names, because the next story that adds an env var should not
  # have to remember this case.
  env_off="$(docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$(session_container_name "$off_id")" 2>/dev/null |
    sed "s/$off_id/SESSION/g" | sort)"
  env_on="$(docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$(session_container_name "$on_id")" 2>/dev/null |
    sed "s/$on_id/SESSION/g" | sort)"
  [ -n "$env_off" ] || fail "${name}_off_env" "the off session's container has no environment to read"
  if [ "$env_off" != "$env_on" ]; then
    fail "${name}_env_parity" "the two containers' environments differ, so the difference is configuration rather \
      than topology: off=[$(printf '%s' "$env_off" | tr '\n' ' ')] on=[$(printf '%s' "$env_on" | tr '\n' ' ')]"
  fi
  assertions=$((assertions + 1))
  # And the one variable the acceptance names, spelled out: a second spelling of the URL in shell on purpose, the
  # way `case_container_mounts` spells the mount vector again (V1 is measured independently of the binary).
  for pair in "off:$off_id" "on:$on_id"; do
    label="${pair%%:*}"
    id="${pair##*:}"
    got="$(printf '%s\n' "$(docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$(session_container_name "$id")" 2>/dev/null)" |
      sed -n 's/^HTTPS_PROXY=//p')"
    check "${name}_${label}_proxy_env" "http://$id@egress-proxy:3128" "$got"
  done

  # A resume keeps the choice: the container is killed (its exit is `unexpected_exit`, which lands the row in
  # `error` — a resumable state), resumed, and the network's endpoint count is then the joins' own answers: the
  # session, the key proxy, the pinned-source proxy and the MCP proxy when nothing may be reached, and those four plus
  # the egress proxy when something may.
  #
  # Every proxy a resume must re-join is **detached first**, and that is what makes the count evidence rather than
  # an inheritance: `resume` re-creates the network idempotently, so a network that survived the stop keeps whatever
  # the create attached to it — an `on` session would report every proxy still attached even with a re-join deleted
  # from `resume`. Detached and then re-joined is a rejoin; detached and then left off is the `off` case's whole answer
  # — the egress proxy is the checkbox's and stays off, and the MCP proxy is the file's and comes back.
  #
  # Whether the MCP proxy is running decides what the off session's count can be: a machine whose proxy image is not
  # built runs no `hs_mcp` at all, which is a supported machine the boot warns about and the probe arm above SKIPs — so
  # its off session has the session, the key proxy and the pinned-source proxy, and nothing to join.
  mcp_running=0
  if [ "$(docker inspect "$(proxy_container_name mcp)" --format '{{.State.Running}}' 2>/dev/null | tr -d '\r')" = true ]; then
    mcp_running=1
  fi
  for label in off on; do
    # `key-proxy` is joined to every session network unconditionally, and `pinned-proxy` is joined by `apply_pinned_proxy`
    # on both arms, so both are in both counts; `mcp-proxy` is `apply_mcp_proxy`'s and this boot's `[linear] mcp` is
    # `write`, so it is in both counts too, whatever the row says about Internet access (ADR-0157); `egress-proxy` is
    # `apply_egress_proxy`'s and exists only when the row allows it. So the stable count is the session + key + MCP +
    # pinned (**4**) for the off case and those plus the egress proxy (**5**) for the on one. The egress checkbox is
    # the only difference, which is what makes the assertion about it — and every proxy that could be inherited is
    # detached first, so each re-join is measured rather than inherited.
    if [ "$label" = off ]; then
      id="$off_id"
      if [ "$mcp_running" = 1 ]; then want=4; else want=3; fi
    else
      id="$on_id"
      want=5
    fi
    docker network disconnect --force "$(session_network_name "$id")" "$(proxy_container_name egress)" >/dev/null 2>&1 || true
    docker network disconnect --force "$(session_network_name "$id")" "$(proxy_container_name mcp)" >/dev/null 2>&1 || true
    docker network disconnect --force "$(session_network_name "$id")" "$(proxy_container_name pinned)" >/dev/null 2>&1 || true
    docker kill "$(session_container_name "$id")" >/dev/null 2>&1 || fail "${name}_${label}_kill" "could not kill $(session_container_name "$id")"
    body=""
    for _ in $(seq 1 200); do
      fetch "${name}_${label}_error" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
        fail "${name}_${label}_error/no_answer" "GET /api/sessions/$id did not answer"
      body="$(cat "$WORK/responses/${name}_${label}_error.body")"
      case "$body" in
        *'"status":"error"'*) break ;;
      esac
      sleep 0.1
    done
    printf '%s\n' "$body" | grep -q '"status":"error"' ||
      fail "${name}_${label}_error" "the killed container's exit did not move the row to error: $body"
    assertions=$((assertions + 1))
    fetch_body "${name}_${label}_resume" POST "/api/sessions/$id/resume" '' \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
      fail "${name}_${label}_resume/no_answer" "POST /api/sessions/$id/resume did not answer"
    expect_status "${name}_${label}_resume" "$(answer "${name}_${label}_resume")" 202
    wait_for_idle_docker "${name}_${label}_resumed" "$id"
    count=""
    for _ in $(seq 1 100); do
      count="$(docker network inspect "$(session_network_name "$id")" --format '{{len .Containers}}' 2>/dev/null | tr -d '\r')"
      [ "$count" = "$want" ] && break
      sleep 0.1
    done
    check "${name}_${label}_resumed_endpoints" "$want" "$count"
  done

  # The case leaves the machine as it found it: both sessions gone (their containers, networks and worktrees with
  # them), and only then is the trap's backstop disarmed — disarming it before the deletes would leave a failed
  # delete with nothing to clean it up.
  remove_session "${name}_off_delete" "$off_id" force
  remove_session "${name}_on_delete" "$on_id" force
  docker_session_id=""
  docker_second_session_id=""
  if docker network inspect "$(session_network_name "$off_id")" >/dev/null 2>&1 ||
    docker network inspect "$(session_network_name "$on_id")" >/dev/null 2>&1; then
    fail "${name}_left_behind" "a deleted session left its network behind"
  fi
  assertions=$((assertions + 1))
  # Its server is left running: `phase_controller` stops whatever is up after the last case, and that server's data root
  # is this case's — so the scratch tree goes now.
  rm -rf "$root"
}

# The controller needs no Docker: it boots a Docker-backed server from a release-shaped tree beside its sibling
# broker, and a containerized controller with no Docker socket and no `docker` on PATH still creates, attaches and
# deletes a real session and talks to its four proxies and terminal.
#
# Two arms. The first proves the role binaries beside each other — `holosmith`, `holosmith-controller` and
# `holosmith-broker` — boot with the explicitly started broker and take nothing down again. The second runs the controller in a
# container carrying the artifact, the data and projects roots and nothing of the daemon's: no `/var/run/docker.sock`,
# and a PATH holding only the tools the controller names and not `docker`. The broker runs on the host with the real
# daemon; the session, proxies and terminal are facts from the host's Docker and the controller's WebSocket.
case_controller_no_docker() {
  # daemon-only: a real session, four real proxies and a pty, all created while the controller has no Docker access
  local name=case_controller_no_docker base image root rootb container containerb proxy
  local projects repo data config release entry log id body
  local child cid created_proxy=0 base_user
  base="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  if ! docker image inspect "$base" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$base"
    return 0
  fi
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to read the banner and speak the pane WebSocket\n' "$name"
    return 0
  fi
  if ! command -v git >/dev/null 2>&1; then
    skip 'SKIP %s: no git to make the fixture project\n' "$name"
    return 0
  fi
  base_user="$(docker image inspect --format '{{.Config.User}}' "$base" 2>/dev/null || true)"
  [ -n "$base_user" ] || base_user=1000
  daemon_sees_mount "$name" "$WORK/boundary-see" || return 0
  stop_controller
  stop_broker_pid broker_pid
  root="$WORK/boundary-a"
  rootb="$WORK/boundary-b"
  container="verify-boundary-ctrl-$$"
  containerb="verify-boundary-ctrl-$$_b"
  docker rm --force "$container" "$containerb" >/dev/null 2>&1 || true
  rm -rf "$root" "$rootb"

  # ---- arm 1: the release-shaped tree starts its sibling broker --------------------------------
  release="$root/releases/test"
  projects="$root/projects"
  repo="$projects/holosmith"
  data="$root/data"
  config="$root/config.toml"
  mkdir -p "$release" "$repo" "$data" || fail "$name/mkdir" "could not create $root"
  install -m 0755 "$artifact" "$release/holosmith" ||
    fail "$name/release" "could not place the artifact in the role tree"
  install -m 0755 "${artifact%/*}/holosmith-controller" "$release/holosmith-controller" ||
    fail "$name/release" "could not place holosmith-controller beside the artifact"
  install -m 0755 "${artifact%/*}/holosmith-broker" "$release/holosmith-broker" ||
    fail "$name/release" "could not place holosmith-broker beside the artifact"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  printf 'owner = "%s"\nbackend = "docker"\ncontrol_listen = "127.0.0.1:0"\ncontrol_origin = "http://localhost:0"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$data" "$base" >"$config"
  chmod 0644 "$config"
  # The broker is a Compose service of its own now: start it explicitly before the controller, as the Compose
  # deployment does, and assert the controller boots against its socket without spawning a sibling child.
  controller_err="$WORK/$name.spawn.err"
  start_broker_for "$config" "$data" "$name-broker" broker_pid
  [ -S "$data/run/broker.sock" ] ||
    fail "$name/spawn/socket" "the broker did not bind $data/run/broker.sock before the controller started"
  assertions=$((assertions + 1))
  : >"$WORK/$name.spawn.out"
  : >"$controller_err"
  "$release/holosmith-controller" --config "$config" --data-dir "$data" \
    --admin-dir "$WORK/boundary-a-admin" --port 0 >"$WORK/$name.spawn.out" 2>"$controller_err" &
  controller_pid=$!
  for _ in $(seq 1 1200); do
    grep -q '^control_listen ' "$controller_err" 2>/dev/null && break
    kill -0 "$controller_pid" 2>/dev/null || break
    sleep 0.05
  done
  grep -q '^control_listen ' "$controller_err" ||
    fail "$name/spawn/banner" "the released controller did not boot: $(tail -20 "$controller_err" | tr '\n' ' ')"
  assertions=$((assertions + 1))
  child="$(cat "/proc/$controller_pid/task/$controller_pid/children" 2>/dev/null | awk '{print $1}')"
  [ -z "$child" ] ||
    fail "$name/spawn/child" "the controller spawned a child ($child) instead of using the Compose broker service"
  assertions=$((assertions + 1))
  stop_controller
  if ! ensure_gate_proxies; then
    skip 'SKIP %s: fixed proxy fixtures unavailable (%s) (arm 2 needs the four fixed proxies)\n' "$name" "${gate_proxy_state:-unavailable}"
    start_controller
    return 0
  fi

  # ---- arm 2: a controller container with only the broker socket -------------------------------
  # A stand-in pi and, when the product image is absent, a stand-in proxy image built from the base carrying this
  # artifact; the session is a real container on the daemon, and the controller never gets a route to that daemon.
  image="hs-boundary-pane:$$"
  mkdir -p "$rootb/image" "$rootb/projects/holosmith" "$rootb/data" || fail "$name/mkdir" "could not create $rootb"
  cat >"$rootb/image/pi" <<PI
#!/bin/sh
if [ "\$1" = "--version" ]; then
  printf '%s\\n' '$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)'
  exit 0
fi
printf 'boundary terminal is open\\r\\n'
while IFS= read -r line; do
  eval "\$line" 2>&1
done
PI
  chmod 0644 "$rootb/image/pi"
  printf 'FROM %s\nUSER root\nCOPY pi /usr/local/bin/pi\nRUN chmod 0755 /usr/local/bin/pi\nUSER %s\n' "$base" "$base_user" \
    >"$rootb/image/Dockerfile"
  docker build --quiet --tag "$image" "$rootb/image" >"$WORK/$name.pane-image.log" 2>&1 ||
    fail "$name/image" "could not build $image: $(tail -5 "$WORK/$name.pane-image.log")"
  scratch_image="$image"
  repo="$rootb/projects/holosmith"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  data="$rootb/data"
  mkdir -p "$data/secrets" || fail "$name/mkdir" "could not create the secrets directory"
  : >"$data/secrets/keys.toml"
  chmod 0600 "$data/secrets/keys.toml"
  config="$rootb/config.toml"
  printf 'owner = "%s"\nbackend = "docker"\ncontrol_listen = "127.0.0.1:0"\ncontrol_origin = "http://localhost:0"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\nmax_live_sessions = 1\n\n[egress]\nallow = ["crates.io"]\n\n[linear]\nmcp = "write"\n' \
    "$owner" "$rootb/projects" "$data" "$image" >"$config"
  chmod 0644 "$config"
  start_broker_for "$config" "$data" "$name-broker" broker_pid
  entry="$rootb/entry.sh"
  log="$WORK/$name.controller.log"
  : >"$log"
  cat >"$entry" <<ENTRY
#!/bin/sh
set -eu
exec >"$log" 2>&1
[ ! -e /var/run/docker.sock ] || { echo "boundary: docker socket present"; exit 9; }
mkdir -p "$rootb/bin"
for tool in git df du openssl tailscale sh; do
  p="\$(command -v "\$tool" 2>/dev/null || true)"
  [ -n "\$p" ] && ln -sf "\$p" "$rootb/bin/\$tool"
done
export PATH="$rootb/bin"
if command -v docker >/dev/null 2>&1; then echo "boundary: docker cli present"; exit 9; fi
echo "boundary: no docker socket and no docker cli"
exec "${artifact%/*}/holosmith-controller" --config "$config" --data-dir "$data" --admin-dir "$rootb/admin" --port 0
ENTRY
  chmod 0755 "$entry"
  cid="$(docker run --detach --rm --name "$containerb" --network host \
    --user "$(id -u):$(id -g)" \
    --volume "$WORK:$WORK" --volume "$artifact:$artifact:ro" \
    --volume "${artifact%/*}/holosmith-controller:${artifact%/*}/holosmith-controller:ro" \
    --entrypoint /bin/sh "$base" "$entry")" ||
    fail "$name/container" "$containerb did not start"
  [ -n "$cid" ] || fail "$name/container" "docker run printed no container id"
  aux_containers="$containerb"
  for _ in $(seq 1 1200); do
    grep -q '^control_listen ' "$log" 2>/dev/null && break
    docker inspect "$containerb" >/dev/null 2>&1 || break
    sleep 0.05
  done
  grep -q '^control_listen ' "$log" ||
    fail "$name/controller/banner" "the containerized controller did not boot: $(docker logs "$containerb" 2>&1 | tail -20 | tr '\n' ' ')"
  assertions=$((assertions + 1))
  grep -qx 'boundary: no docker socket and no docker cli' "$log" ||
    fail "$name/controller/path" "the controller container had Docker access: $(head -5 "$log" | tr '\n' ' ')"
  assertions=$((assertions + 1))
  case "$(docker inspect --format '{{json .Mounts}}' "$containerb" 2>/dev/null)" in
    *docker.sock*) fail "$name/controller/mount" "the controller container carries a Docker socket mount" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  port="$(sed -n 's/^control_listen .*:\([0-9][0-9]*\)$/\1/p' "$log" | head -1)"
  control_origin="$(sed -n 's/^control_origin //p' "$log" | head -1)"
  [ -n "$port" ] && [ -n "$control_origin" ] ||
    fail "$name/controller/banner" "no listener in the controller log: $(cat "$log" | tr '\n' ' ')"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high","network":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-boundary-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_idle_docker "${name}_idle" "$id"
  docker inspect --format '{{.State.Running}}' "$(session_container_name "$id")" 2>/dev/null |
    grep -qx true ||
    fail "$name/session/container" "the broker created no running session container"
  assertions=$((assertions + 1))
  docker network inspect "$(session_network_name "$id")" >/dev/null 2>&1 ||
    fail "$name/session/network" "the broker created no session network"
  assertions=$((assertions + 1))
  for cid in "$(proxy_container_name egress)" "$(proxy_container_name key)" "$(proxy_container_name mcp)" "$(proxy_container_name pinned)"; do
    docker inspect --format '{{.State.Running}}' "$cid" 2>/dev/null | grep -qx true ||
      fail "$name/proxy" "the broker-started proxy $cid is not running"
    assertions=$((assertions + 1))
  done
  local endpoints
  endpoints="$(docker network inspect "$(session_network_name "$id")" --format '{{json .Containers}}' 2>/dev/null)"
  for cid in "$(proxy_container_name egress)" "$(proxy_container_name key)" "$(proxy_container_name mcp)" "$(proxy_container_name pinned)"; do
    case "$endpoints" in
      *"$cid"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/proxy/join" "the proxy $cid is not attached to the session network: $endpoints" ;;
    esac
  done

  pane_client
  python3 - "$WORK" "$port" "$id" "$control_origin" >"$WORK/$name.pane.txt" 2>&1 <<'PY' ||
import sys
sys.path.insert(0, sys.argv[1])
import pane

one = pane.Pane(int(sys.argv[2]), sys.argv[3], sys.argv[4])
print("handshake " + one.status)
first, _ = one.settle()
print("banner " + ("yes" if b"boundary terminal is open" in first else "no"))
one.type("echo BOUNDARY-$((4+5))\n")
drawn, _ = one.drawn(20.0, until=b"BOUNDARY-9")
print("typed " + ("yes" if b"BOUNDARY-9" in drawn else "no"))
one.close()
PY
    fail "$name/pane" "the pane through the Docker-less controller failed: $(cat "$WORK/$name.pane.txt")"
  check "$name/pane/handshake" "HTTP/1.1 101 Switching Protocols" \
    "$(sed -n 's/^handshake //p' "$WORK/$name.pane.txt")"
  check "$name/pane/banner" yes "$(sed -n 's/^banner //p' "$WORK/$name.pane.txt")"
  check "$name/pane/typed" yes "$(sed -n 's/^typed //p' "$WORK/$name.pane.txt")"

  remove_session "${name}_delete" "$id" force
  docker_session_id=""
  docker stop -t 10 "$containerb" >/dev/null 2>&1 || true
  docker rm --force "$containerb" >/dev/null 2>&1 || true
  stop_broker_pid broker_pid
  aux_containers=""
  docker image rm -f "$image" >/dev/null 2>&1 || true
  scratch_image=""
  rm -rf "$root" "$rootb"
  # The shared boot comes back for the cases after this one.
  start_controller
}

# case_update: the updater binary over a real local git archive with a stand-in `docker` CLI (ADR-0212 D5). The
# stand-in records every docker call's argv, cwd and HOME/PWD from its own environment, captures the scratch trees it
# sees, and fails on marker files; the case covers the invocation guard, the local-master export ignoring the checkout's
# dirty state and branch, the already-current no-op, every failure arm, the fresh-controller and health gates, and
# rollback. It needs no Docker daemon: the only docker on PATH is the stand-in in the case's work dir.
case_update() {
  local name=case_update root="$WORK/update-$$"
  local updater="${artifact%/*}/holosmith-updater" bin markers home config deploy update real_update real_root
  local rc=0 master previous new missing deployment_before arm marker service message
  local update_previous="" update_new=""
  if ! command -v git >/dev/null 2>&1 || ! command -v tar >/dev/null 2>&1; then
    skip 'SKIP %s: no git/tar to build and extract a real archive\n' "$name"
    return 0
  fi
  [ -x "$updater" ] || fail "$name/binary" "missing $updater beside the artifact: run scripts/build.sh"
  rm -rf "$root"
  mkdir -p "$root/bin" "$root/markers" "$root/home" || fail "$name/mkdir" "could not create $root"
  real_root="$(cd "$root" && pwd -P)"
  bin="$root/bin"
  markers="$root/markers"
  home="$root/home"
  config="$root/config.toml"
  printf '[dictation]\ngpu = "off"\n' >"$config" || fail "$name/config" "could not write the fixture config"

  cat >"$bin/docker" <<'SHIM'
#!/bin/sh
dir="$FAKE_DOCKER_DIR"
if [ -z "$dir" ]; then
  echo "FAKE_DOCKER_DIR not set" >&2
  exit 90
fi
cwd="$(pwd -P)"
home_env="$(tr '\000' '\n' < "/proc/$$/environ" | sed -n 's/^HOME=//p')"
pwd_env="$(tr '\000' '\n' < "/proc/$$/environ" | sed -n 's/^PWD=//p')"
{
  printf 'argv='
  for arg in "$@"; do printf '[%s]' "$arg"; done
  printf ' cwd=%s home=%s pwd=%s\n' "$cwd" "$home_env" "$pwd_env"
} >> "$dir/calls.log"
{
  printf 'cwd=%s' "$cwd"
  for file in marker.txt state.txt .env compose.yaml other.txt dirty.txt untracked.txt; do
    if [ -f "$cwd/$file" ]; then
      printf ' %s=' "$file"
      tr '\n' ';' < "$cwd/$file"
    else
      printf ' %s=<absent>' "$file"
    fi
  done
  printf '\n'
} >> "$dir/captures.log"
if [ "$1" = "compose" ]; then
  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -f) shift 2 ;;
      *) break ;;
    esac
  done
  case "$1" in
    --profile)
      if [ -f "$dir/fail_updater_build" ]; then
        echo "updater image build failed" >&2
        exit 1
      fi
      if [ -f "$dir/fail_rollback_build" ] && [ -f "$dir/up_failed" ]; then
        echo "rollback image build failed" >&2
        exit 1
      fi
      echo "updater image built"
      exit 0
      ;;
    up)
      n=0
      if [ -f "$dir/up_count" ]; then
        n="$(cat "$dir/up_count")"
      fi
      n=$((n + 1))
      echo "$n" > "$dir/up_count"
      if [ "$n" -eq 1 ]; then
        if [ -f "$dir/fail_up" ]; then
          touch "$dir/up_failed"
          echo "new stack up failed" >&2
          exit 1
        fi
      elif [ -f "$dir/fail_rollback_up" ]; then
        echo "rollback stack up failed" >&2
        exit 1
      fi
      touch "$dir/up_done"
      echo "compose up completed"
      exit 0
      ;;
    logs)
      if [ -f "$dir/fail_logs" ]; then
        echo "compose logs unavailable" >&2
        exit 1
      fi
      echo "controller-log-line"
      echo "broker-log-line"
      exit 0
      ;;
    *)
      echo "fake docker: unknown compose invocation: $*" >&2
      exit 2
      ;;
  esac
fi
if [ "$1" = "inspect" ]; then
  if [ "$2" = "--format" ] && [ "$3" = "{{.Id}}" ] && [ "$4" = "controller" ]; then
    if [ ! -f "$dir/up_done" ]; then
      if [ -f "$dir/fail_old_controller_id" ]; then
        echo "No such object: controller" >&2
        exit 1
      fi
      if [ -f "$dir/empty_old_controller_id" ]; then
        exit 0
      fi
    fi
    if [ -f "$dir/missing_controller_id" ]; then
      echo "No such object: controller" >&2
      exit 1
    fi
    if [ -f "$dir/same_controller_id" ]; then
      echo "old-controller-id"
    elif [ -f "$dir/up_done" ]; then
      echo "new-controller-id"
    else
      echo "old-controller-id"
    fi
    exit 0
  fi
  if [ "$2" = "--format" ] && [ "$3" = "{{.State.Health.Status}}" ]; then
    service="$4"
    if [ -f "$dir/health_missing" ]; then
      echo "health status unavailable" >&2
      exit 1
    fi
    if [ "$service" = "controller" ] && [ -f "$dir/unhealthy_controller" ]; then
      echo "unhealthy"
      exit 0
    fi
    if [ "$service" = "broker" ] && [ -f "$dir/unhealthy_broker" ]; then
      echo "unhealthy"
      exit 0
    fi
    echo "healthy"
    exit 0
  fi
  echo "fake docker: unknown inspect invocation: $*" >&2
  exit 2
fi
echo "fake docker: unknown command: $*" >&2
exit 2
SHIM
  chmod 0755 "$bin/docker" || fail "$name/shim" "could not make the stand-in docker executable"

  reset_fake() {
    rm -rf "$markers"
    mkdir -p "$markers" || fail "$name/markers" "could not recreate $markers"
  }
  use_update() {
    update="$root/$1"
    real_update="$real_root/$1"
  }
  reset_update() {
    rm -rf "$update"
  }
  invoke_updater() {
    local deploy_dir="$1" status=0
    env PATH="$bin:$PATH" FAKE_DOCKER_DIR="$markers" HOME="$home" PWD="$deploy_dir" \
      "$updater" --apply --deploy-root "$deploy_dir" --update-dir "$update" --config "$config" \
      >"$root/run.out" 2>"$root/run.err" || status=$?
    return "$status"
  }
  update_git() {
    local dir="$1"
    shift
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 \
      git -C "$dir" "$@"
  }
  init_repo() {
    local dir="$1"
    rm -rf "$dir"
    mkdir -p "$dir" || fail "$name/git" "could not create $dir"
    update_git "$dir" init --quiet -b master || fail "$name/git" "git init failed in $dir"
    update_git "$dir" config user.name "Updater Gate" || fail "$name/git" "could not set user.name"
    update_git "$dir" config user.email "updater@example.invalid" || fail "$name/git" "could not set user.email"
    update_git "$dir" config commit.gpgsign false || fail "$name/git" "could not disable commit signing"
  }
  make_master_repo() {
    local dir="$1" marker="$2"
    init_repo "$dir"
    printf '%s\n' "$marker" >"$dir/marker.txt"
    printf 'master-state\n' >"$dir/state.txt"
    update_git "$dir" add -A || fail "$name/git" "could not stage the master fixture"
    update_git "$dir" commit --quiet -m master || fail "$name/git" "could not commit master"
    printf 'HOLOSMITH_UID=1000\nHOLOSMITH_GID=1000\n' >"$dir/.env"
  }
  make_two_commit_repo() {
    local dir="$1"
    init_repo "$dir"
    printf 'previous-marker\n' >"$dir/marker.txt"
    printf 'previous-state\n' >"$dir/state.txt"
    update_git "$dir" add -A || fail "$name/git" "could not stage the previous commit"
    update_git "$dir" commit --quiet -m previous || fail "$name/git" "could not commit previous"
    update_previous="$(update_git "$dir" rev-parse HEAD)" || fail "$name/git" "could not read the previous commit"
    printf 'new-marker\n' >"$dir/marker.txt"
    printf 'new-state\n' >"$dir/state.txt"
    update_git "$dir" add -A || fail "$name/git" "could not stage the new commit"
    update_git "$dir" commit --quiet -m new || fail "$name/git" "could not commit new"
    update_new="$(update_git "$dir" rev-parse HEAD)" || fail "$name/git" "could not read the new commit"
    printf 'HOLOSMITH_UID=42\nHOLOSMITH_GID=42\n' >"$dir/.env"
  }
  write_deployment() {
    local commit="$1"
    mkdir -p "$update" || fail "$name/deployment" "could not create $update"
    printf '{\n  "commit": "%s"\n}\n' "$commit" >"$update/deployment.json"
  }
  file_digest() {
    sha256sum "$1" 2>/dev/null | cut -d' ' -f1 || true
  }
  report_value() {
    local raw
    raw="$(sed -n "s/^  \"$1\": //p" "$update/report.json" 2>/dev/null | head -n 1 || true)"
    raw="${raw%,}"
    printf '%s' "$raw"
  }
  report_string() {
    local raw
    raw="$(report_value "$1")"
    raw="${raw#\"}"
    raw="${raw%\"}"
    printf '%s' "$raw"
  }
  deployment_commit() {
    local raw
    raw="$(sed -n 's/^  "commit": //p' "$update/deployment.json" 2>/dev/null | head -n 1 || true)"
    raw="${raw%,}"
    raw="${raw#\"}"
    raw="${raw%\"}"
    printf '%s' "$raw"
  }
  call_count() {
    if [ -f "$markers/calls.log" ]; then
      wc -l <"$markers/calls.log" | tr -d '[:space:]'
    else
      printf '0'
    fi
  }
  call_line() {
    sed -n "$1p" "$markers/calls.log" 2>/dev/null || true
  }
  expect_call() {
    local index="$1" fragment="$2" assertion="$3" line
    line="$(call_line "$index")"
    case "$line" in
      *"$fragment"*) assertions=$((assertions + 1)) ;;
      *) fail "$assertion" "call $index is '$line', missing '$fragment': $(cat "$markers/calls.log" 2>/dev/null)" ;;
    esac
  }
  check_call_environment() {
    local assertion="$1" line cwd n=0
    [ -s "$markers/calls.log" ] || fail "$assertion/absent" "the stand-in docker calls log is empty or missing"
    while IFS= read -r line; do
      n=$((n + 1))
      case "$line" in
        *" home=$home pwd=$deploy"*) ;;
        *) fail "$assertion/env/$n" "call $n did not carry HOME=$home and PWD=$deploy: $line" ;;
      esac
      cwd="${line#* cwd=}"
      cwd="${cwd%% home=*}"
      case "$cwd" in
        "$real_update"/scratch/*) ;;
        *) fail "$assertion/cwd/$n" "call $n ran outside $real_update/scratch: $line" ;;
      esac
      assertions=$((assertions + 2))
    done <"$markers/calls.log"
    [ "$n" -gt 0 ] || fail "$assertion/empty" "the stand-in docker calls log has no calls"
    assertions=$((assertions + 1))
  }
  capture_line_with() {
    local assertion="$1" needle="$2" line matched=0
    shift 2
    [ -f "$markers/captures.log" ] || fail "$assertion" "no captures.log was written"
    while IFS= read -r line; do
      case "$line" in
        *"$needle"*)
          matched=1
          while [ $# -gt 0 ]; do
            case "$line" in
              *"$1"*) ;;
              *) fail "$assertion" "capture line '$line' missing '$1'" ;;
            esac
            shift
          done
          break
          ;;
      esac
    done <"$markers/captures.log"
    [ "$matched" -eq 1 ] || fail "$assertion" "no capture line contains '$needle': $(cat "$markers/captures.log" 2>/dev/null)"
    assertions=$((assertions + 1))
  }
  log_contains() {
    local assertion="$1" snippet="$2"
    grep -qF -- "$snippet" "$update/update.log" 2>/dev/null ||
      fail "$assertion" "update.log does not contain '$snippet': $(tail -n 20 "$update/update.log" 2>/dev/null)"
    assertions=$((assertions + 1))
  }
  expect_no_scratch() {
    local assertion="$1"
    [ ! -e "$update/scratch" ] || fail "$assertion" "the updater left $update/scratch behind"
    assertions=$((assertions + 1))
  }
  expect_no_docker_calls() {
    local assertion="$1"
    [ ! -s "$markers/calls.log" ] || fail "$assertion" "the updater called docker: $(cat "$markers/calls.log")"
    assertions=$((assertions + 1))
  }

  # 1. The invocation guard: no --apply is exit 2 with usage, before the update directory or any docker call exists.
  reset_fake
  use_update guard
  reset_update
  rc=0
  env PATH="$bin:$PATH" FAKE_DOCKER_DIR="$markers" HOME="$home" PWD="$root/guard-deploy" \
    "$updater" --deploy-root "$root/guard-deploy" --update-dir "$update" \
    >"$root/run.out" 2>"$root/run.err" || rc=$?
  check "$name/guard/exit" 2 "$rc"
  grep -qF 'usage: holosmith-updater --apply' "$root/run.err" ||
    fail "$name/guard/usage" "the refusal did not print usage: $(cat "$root/run.err")"
  assertions=$((assertions + 1))
  [ ! -e "$update" ] || fail "$name/guard/update-dir" "the refusal created $update"
  assertions=$((assertions + 1))
  expect_no_docker_calls "$name/guard/docker"

  # 2. Success: local master is archived ignoring the checked-out branch and dirty working tree.
  reset_fake
  use_update success
  reset_update
  deploy="$root/success-repo"
  make_master_repo "$deploy" "master-A"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  update_git "$deploy" checkout --quiet -b other || fail "$name/git" "could not create branch other"
  printf 'other-B\n' >"$deploy/marker.txt"
  printf 'other-only\n' >"$deploy/other.txt"
  update_git "$deploy" add -A || fail "$name/git" "could not stage the other branch"
  update_git "$deploy" commit --quiet -m "other B" || fail "$name/git" "could not commit other B"
  printf 'dirty working tree\n' >"$deploy/state.txt"
  printf 'untracked\n' >"$deploy/untracked.txt"
  printf 'dirty-only\n' >"$deploy/dirty.txt"
  printf 'HOLOSMITH_UID=1234\nHOLOSMITH_GID=5678\n' >"$deploy/.env"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/success/exit" 0 "$rc"
  check "$name/success/status" succeeded "$(report_string status)"
  check "$name/success/commit" "$master" "$(report_string commit)"
  check "$name/success/previous" null "$(report_value previous_commit)"
  check "$name/success/message" "updated to ${master:0:7}" "$(report_string message)"
  case "$(report_value finished_at)" in
    '' | null | *[!0-9]*) fail "$name/success/finished" "report.json has no numeric finished_at: $(cat "$update/report.json")" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  check "$name/success/deployment" "$master" "$(deployment_commit)"
  log_contains "$name/success/log/docker" '$ docker compose --profile updater build updater'
  log_contains "$name/success/log/git" '$ git '
  log_contains "$name/success/log/tar" '$ tar '
  log_contains "$name/success/log/build" 'updater image built'
  log_contains "$name/success/log/up" 'compose up completed'
  check "$name/success/calls" 6 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/success/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/success/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/success/calls/3"
  expect_call 4 '[inspect][--format][{{.Id}}][controller]' "$name/success/calls/4"
  expect_call 5 '[inspect][--format][{{.State.Health.Status}}][controller]' "$name/success/calls/5"
  expect_call 6 '[inspect][--format][{{.State.Health.Status}}][broker]' "$name/success/calls/6"
  check_call_environment "$name/success"
  capture_line_with "$name/success/capture" "marker.txt=master-A;" \
    "state.txt=master-state;" ".env=HOLOSMITH_UID=1234;HOLOSMITH_GID=5678;" \
    "other.txt=<absent>" "dirty.txt=<absent>" "untracked.txt=<absent>"
  expect_no_scratch "$name/success/scratch"

  # 3. Already current: local master equals the recorded deployment, so no docker call runs and the state is unchanged.
  reset_fake
  printf 'stale log line\n' >"$update/update.log"
  deployment_before="$(file_digest "$update/deployment.json")"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/current/exit" 0 "$rc"
  check "$name/current/status" succeeded "$(report_string status)"
  check "$name/current/commit" "$master" "$(report_string commit)"
  check "$name/current/previous" "\"$master\"" "$(report_value previous_commit)"
  check "$name/current/message" "already at ${master:0:7}" "$(report_string message)"
  case "$(report_value finished_at)" in
    '' | null | *[!0-9]*) fail "$name/current/finished" "report.json has no numeric finished_at: $(cat "$update/report.json")" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  check "$name/current/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  expect_no_docker_calls "$name/current/docker"
  if grep -qF 'stale log line' "$update/update.log"; then
    fail "$name/current/log/stale" "the stale log line survived the run: $(cat "$update/update.log")"
  fi
  assertions=$((assertions + 1))
  log_contains "$name/current/log/message" "already at ${master:0:7}"
  expect_no_scratch "$name/current/scratch"

  # 4. No local refs/heads/master: fail before any docker call or deployment record.
  reset_fake
  use_update no-master
  reset_update
  deploy="$root/no-master-repo"
  init_repo "$deploy"
  printf 'other\n' >"$deploy/marker.txt"
  update_git "$deploy" add -A || fail "$name/git" "could not stage the no-master fixture"
  update_git "$deploy" commit --quiet -m other || fail "$name/git" "could not commit the no-master fixture"
  update_git "$deploy" branch -m master other-branch || fail "$name/git" "could not rename master away"
  printf 'HOLOSMITH_UID=1000\n' >"$deploy/.env"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/no-master/exit" 1 "$rc"
  check "$name/no-master/status" failed "$(report_string status)"
  check "$name/no-master/commit" null "$(report_value commit)"
  check "$name/no-master/previous" null "$(report_value previous_commit)"
  case "$(report_string message)" in
    *'refs/heads/master'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/no-master/message" "the failure does not name refs/heads/master: $(report_string message)" ;;
  esac
  [ ! -e "$update/deployment.json" ] || fail "$name/no-master/deployment" "a failed resolve wrote deployment.json"
  assertions=$((assertions + 1))
  expect_no_docker_calls "$name/no-master/docker"
  log_contains "$name/no-master/log" 'rev-parse'
  expect_no_scratch "$name/no-master/scratch"

  # 5. Updater image build failure: no rollback, deployment state kept, controller/broker logs appended.
  reset_fake
  use_update build-fail
  reset_update
  deploy="$root/build-fail-repo"
  make_two_commit_repo "$deploy"
  previous="$update_previous"
  new="$update_new"
  write_deployment "$previous"
  deployment_before="$(file_digest "$update/deployment.json")"
  touch "$markers/fail_updater_build"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/build-fail/exit" 1 "$rc"
  check "$name/build-fail/status" failed "$(report_string status)"
  check "$name/build-fail/commit" "$new" "$(report_string commit)"
  check "$name/build-fail/previous" "\"$previous\"" "$(report_value previous_commit)"
  check "$name/build-fail/message" "update to ${new:0:7} failed: updater image build failed" "$(report_string message)"
  check "$name/build-fail/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  check "$name/build-fail/calls" 2 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/build-fail/calls/1"
  expect_call 2 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/build-fail/calls/2"
  if grep -qF '[compose][up]' "$markers/calls.log"; then
    fail "$name/build-fail/up" "a build failure ran compose up: $(cat "$markers/calls.log")"
  fi
  assertions=$((assertions + 1))
  log_contains "$name/build-fail/log/failure" 'updater image build failed'
  log_contains "$name/build-fail/log/controller" 'controller-log-line'
  log_contains "$name/build-fail/log/broker" 'broker-log-line'
  expect_no_scratch "$name/build-fail/scratch"

  # 5b. A logs failure does not replace the update failure reason.
  reset_fake
  use_update build-fail-logs
  reset_update
  deploy="$root/build-fail-logs-repo"
  make_two_commit_repo "$deploy"
  previous="$update_previous"
  new="$update_new"
  write_deployment "$previous"
  deployment_before="$(file_digest "$update/deployment.json")"
  touch "$markers/fail_updater_build" "$markers/fail_logs"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/build-fail-logs/exit" 1 "$rc"
  check "$name/build-fail-logs/status" failed "$(report_string status)"
  check "$name/build-fail-logs/commit" "$new" "$(report_string commit)"
  check "$name/build-fail-logs/previous" "\"$previous\"" "$(report_value previous_commit)"
  check "$name/build-fail-logs/message" "update to ${new:0:7} failed: updater image build failed" "$(report_string message)"
  check "$name/build-fail-logs/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  check "$name/build-fail-logs/calls" 2 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/build-fail-logs/calls/1"
  expect_call 2 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/build-fail-logs/calls/2"
  if grep -qF '[compose][up]' "$markers/calls.log"; then
    fail "$name/build-fail-logs/up" "a build failure ran compose up: $(cat "$markers/calls.log")"
  fi
  assertions=$((assertions + 1))
  log_contains "$name/build-fail-logs/log/failure" 'updater image build failed'
  log_contains "$name/build-fail-logs/log/logs" 'could not append the controller and broker logs: compose logs unavailable'
  expect_no_scratch "$name/build-fail-logs/scratch"

  # 6. First update's compose up failure has no previous deployment state to roll back to.
  reset_fake
  use_update first-fail
  reset_update
  deploy="$root/first-fail-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  touch "$markers/fail_up"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/first-fail/exit" 1 "$rc"
  check "$name/first-fail/status" failed "$(report_string status)"
  check "$name/first-fail/commit" "$master" "$(report_string commit)"
  check "$name/first-fail/previous" null "$(report_value previous_commit)"
  check "$name/first-fail/message" \
    "update to ${master:0:7} failed: new stack up failed; there is no previous deployment state to roll back to" \
    "$(report_string message)"
  [ ! -e "$update/deployment.json" ] || fail "$name/first-fail/deployment" "a failed first update wrote deployment.json"
  assertions=$((assertions + 1))
  check "$name/first-fail/calls" 4 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/first-fail/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/first-fail/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/first-fail/calls/3"
  expect_call 4 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/first-fail/calls/4"
  check "$name/first-fail/builds" 1 "$(grep -cF '[compose][--profile][updater][build][updater]' "$markers/calls.log" || true)"
  check "$name/first-fail/ups" 1 "$(grep -cF '[compose][up]' "$markers/calls.log" || true)"
  expect_no_scratch "$name/first-fail/scratch"

  # 7. Fresh controller id gate: an unchanged id fails before any health inspect.
  reset_fake
  use_update same-id
  reset_update
  deploy="$root/same-id-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  touch "$markers/same_controller_id"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/same-id/exit" 1 "$rc"
  check "$name/same-id/status" failed "$(report_string status)"
  case "$(report_string message)" in
    *'the controller container was not replaced (id old-controller-id is unchanged)'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/same-id/message" "the failure does not name the unchanged controller id: $(report_string message)" ;;
  esac
  if grep -qF '{{.State.Health.Status}}' "$markers/calls.log"; then
    fail "$name/same-id/health" "an unchanged controller id still ran a health inspect: $(cat "$markers/calls.log")"
  fi
  assertions=$((assertions + 1))
  [ ! -e "$update/deployment.json" ] || fail "$name/same-id/deployment" "an unchanged controller id wrote deployment.json"
  assertions=$((assertions + 1))
  expect_no_scratch "$name/same-id/scratch"

  # 7b. Old controller id inspect failure is logged and the update still succeeds with the fresh id.
  reset_fake
  use_update old-id-fail
  reset_update
  deploy="$root/old-id-fail-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  touch "$markers/fail_old_controller_id"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/old-id-fail/exit" 0 "$rc"
  check "$name/old-id-fail/status" succeeded "$(report_string status)"
  check "$name/old-id-fail/commit" "$master" "$(report_string commit)"
  check "$name/old-id-fail/previous" null "$(report_value previous_commit)"
  check "$name/old-id-fail/message" "updated to ${master:0:7}" "$(report_string message)"
  check "$name/old-id-fail/deployment" "$master" "$(deployment_commit)"
  check "$name/old-id-fail/calls" 6 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/old-id-fail/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/old-id-fail/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/old-id-fail/calls/3"
  expect_call 4 '[inspect][--format][{{.Id}}][controller]' "$name/old-id-fail/calls/4"
  expect_call 5 '[inspect][--format][{{.State.Health.Status}}][controller]' "$name/old-id-fail/calls/5"
  expect_call 6 '[inspect][--format][{{.State.Health.Status}}][broker]' "$name/old-id-fail/calls/6"
  log_contains "$name/old-id-fail/log" 'could not read the old controller container id: No such object: controller'
  expect_no_scratch "$name/old-id-fail/scratch"

  # 7c. Empty old controller id is logged and the update still succeeds with the fresh id.
  reset_fake
  use_update empty-old-id
  reset_update
  deploy="$root/empty-old-id-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  touch "$markers/empty_old_controller_id"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/empty-old-id/exit" 0 "$rc"
  check "$name/empty-old-id/status" succeeded "$(report_string status)"
  check "$name/empty-old-id/commit" "$master" "$(report_string commit)"
  check "$name/empty-old-id/previous" null "$(report_value previous_commit)"
  check "$name/empty-old-id/message" "updated to ${master:0:7}" "$(report_string message)"
  check "$name/empty-old-id/deployment" "$master" "$(deployment_commit)"
  check "$name/empty-old-id/calls" 6 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/empty-old-id/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/empty-old-id/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/empty-old-id/calls/3"
  expect_call 4 '[inspect][--format][{{.Id}}][controller]' "$name/empty-old-id/calls/4"
  expect_call 5 '[inspect][--format][{{.State.Health.Status}}][controller]' "$name/empty-old-id/calls/5"
  expect_call 6 '[inspect][--format][{{.State.Health.Status}}][broker]' "$name/empty-old-id/calls/6"
  log_contains "$name/empty-old-id/log" 'the old controller container id was empty'
  expect_no_scratch "$name/empty-old-id/scratch"

  # 7d. Missing controller id: the old-id inspect failure is logged and the new-id inspect failure fails the update.
  reset_fake
  use_update missing-id
  reset_update
  deploy="$root/missing-id-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  touch "$markers/missing_controller_id"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/missing-id/exit" 1 "$rc"
  check "$name/missing-id/status" failed "$(report_string status)"
  check "$name/missing-id/commit" "$master" "$(report_string commit)"
  check "$name/missing-id/previous" null "$(report_value previous_commit)"
  check "$name/missing-id/message" \
    "update to ${master:0:7} failed: could not read the new controller container id: No such object: controller; there is no previous deployment state to roll back to" \
    "$(report_string message)"
  [ ! -e "$update/deployment.json" ] || fail "$name/missing-id/deployment" "a failed id gate wrote deployment.json"
  assertions=$((assertions + 1))
  check "$name/missing-id/calls" 5 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/missing-id/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/missing-id/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/missing-id/calls/3"
  expect_call 4 '[inspect][--format][{{.Id}}][controller]' "$name/missing-id/calls/4"
  expect_call 5 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/missing-id/calls/5"
  log_contains "$name/missing-id/log/old-id" 'could not read the old controller container id: No such object: controller'
  expect_no_scratch "$name/missing-id/scratch"

  # 8. Health gate: compose up exits 0, but an unhealthy service fails the update and never rolls back.
  deploy="$root/health-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  for arm in unhealthy_controller:controller unhealthy_broker:broker; do
    marker="${arm%%:*}"
    service="${arm#*:}"
    reset_fake
    use_update "health-$service"
    reset_update
    touch "$markers/$marker"
    rc=0
    invoke_updater "$deploy" || rc=$?
    check "$name/health/$service/exit" 1 "$rc"
    check "$name/health/$service/status" failed "$(report_string status)"
    check "$name/health/$service/commit" "$master" "$(report_string commit)"
    check "$name/health/$service/previous" null "$(report_value previous_commit)"
    check "$name/health/$service/message" \
      "update to ${master:0:7} failed: $service health check failed: health status was \`unhealthy\` instead of \`healthy\`; there is no previous deployment state to roll back to" \
      "$(report_string message)"
    [ ! -e "$update/deployment.json" ] || fail "$name/health/$service/deployment" "a failed health gate wrote deployment.json"
    assertions=$((assertions + 1))
    check "$name/health/$service/builds" 1 "$(grep -cF '[compose][--profile][updater][build][updater]' "$markers/calls.log" || true)"
    check "$name/health/$service/ups" 1 "$(grep -cF '[compose][up]' "$markers/calls.log" || true)"
    expect_no_scratch "$name/health/$service/scratch"
  done

  # 8b. A failed health inspect keeps the original health error and never rolls back.
  reset_fake
  use_update health-missing
  reset_update
  deploy="$root/health-missing-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  touch "$markers/health_missing"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/health-missing/exit" 1 "$rc"
  check "$name/health-missing/status" failed "$(report_string status)"
  check "$name/health-missing/commit" "$master" "$(report_string commit)"
  check "$name/health-missing/previous" null "$(report_value previous_commit)"
  check "$name/health-missing/message" \
    "update to ${master:0:7} failed: controller health check failed: health status unavailable; there is no previous deployment state to roll back to" \
    "$(report_string message)"
  [ ! -e "$update/deployment.json" ] || fail "$name/health-missing/deployment" "a failed health gate wrote deployment.json"
  assertions=$((assertions + 1))
  check "$name/health-missing/calls" 6 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/health-missing/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/health-missing/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/health-missing/calls/3"
  expect_call 4 '[inspect][--format][{{.Id}}][controller]' "$name/health-missing/calls/4"
  expect_call 5 '[inspect][--format][{{.State.Health.Status}}][controller]' "$name/health-missing/calls/5"
  expect_call 6 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/health-missing/calls/6"
  check "$name/health-missing/builds" 1 "$(grep -cF '[compose][--profile][updater][build][updater]' "$markers/calls.log" || true)"
  check "$name/health-missing/ups" 1 "$(grep -cF '[compose][up]' "$markers/calls.log" || true)"
  expect_no_scratch "$name/health-missing/scratch"

  # 9. Failed compose up with a recorded previous deployment rolls back to that commit and reports rolled_back.
  reset_fake
  use_update rollback
  reset_update
  deploy="$root/rollback-repo"
  make_two_commit_repo "$deploy"
  previous="$update_previous"
  new="$update_new"
  write_deployment "$previous"
  deployment_before="$(file_digest "$update/deployment.json")"
  touch "$markers/fail_up"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/rollback/exit" 1 "$rc"
  check "$name/rollback/status" rolled_back "$(report_string status)"
  check "$name/rollback/commit" "$new" "$(report_string commit)"
  check "$name/rollback/previous" "\"$previous\"" "$(report_value previous_commit)"
  check "$name/rollback/message" \
    "update to ${new:0:7} failed: new stack up failed; rolled back to ${previous:0:7}" \
    "$(report_string message)"
  check "$name/rollback/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  check "$name/rollback/calls" 8 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/rollback/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/rollback/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/rollback/calls/3"
  expect_call 4 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/rollback/calls/4"
  expect_call 5 '[compose][--profile][updater][build][updater]' "$name/rollback/calls/5"
  expect_call 6 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/rollback/calls/6"
  expect_call 7 '[inspect][--format][{{.State.Health.Status}}][controller]' "$name/rollback/calls/7"
  expect_call 8 '[inspect][--format][{{.State.Health.Status}}][broker]' "$name/rollback/calls/8"
  check "$name/rollback/builds" 2 "$(grep -cF '[compose][--profile][updater][build][updater]' "$markers/calls.log" || true)"
  check "$name/rollback/ups" 2 "$(grep -cF '[compose][up]' "$markers/calls.log" || true)"
  check_call_environment "$name/rollback"
  capture_line_with "$name/rollback/capture/new" "marker.txt=new-marker;" "state.txt=new-state;"
  capture_line_with "$name/rollback/capture/previous" "marker.txt=previous-marker;" \
    "state.txt=previous-state;" ".env=HOLOSMITH_UID=42;"
  log_contains "$name/rollback/log/failure" 'new stack up failed'
  log_contains "$name/rollback/log/controller" 'controller-log-line'
  log_contains "$name/rollback/log/broker" 'broker-log-line'
  log_contains "$name/rollback/log/build" 'updater image built'
  log_contains "$name/rollback/log/up" 'compose up completed'
  expect_no_scratch "$name/rollback/scratch"

  # 10. Rollback failure keeps both errors and the recorded deployment state.
  reset_fake
  use_update rollback-fail
  reset_update
  deploy="$root/rollback-fail-repo"
  make_two_commit_repo "$deploy"
  previous="$update_previous"
  new="$update_new"
  write_deployment "$previous"
  deployment_before="$(file_digest "$update/deployment.json")"
  touch "$markers/fail_up" "$markers/fail_rollback_up"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/rollback-fail/exit" 1 "$rc"
  check "$name/rollback-fail/status" failed "$(report_string status)"
  check "$name/rollback-fail/commit" "$new" "$(report_string commit)"
  check "$name/rollback-fail/previous" "\"$previous\"" "$(report_value previous_commit)"
  check "$name/rollback-fail/message" \
    "update to ${new:0:7} failed: new stack up failed; rollback to ${previous:0:7} failed: rollback stack up failed" \
    "$(report_string message)"
  check "$name/rollback-fail/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  check "$name/rollback-fail/calls" 7 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/rollback-fail/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/rollback-fail/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/rollback-fail/calls/3"
  expect_call 4 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/rollback-fail/calls/4"
  expect_call 5 '[compose][--profile][updater][build][updater]' "$name/rollback-fail/calls/5"
  expect_call 6 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/rollback-fail/calls/6"
  expect_call 7 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/rollback-fail/calls/7"
  check "$name/rollback-fail/builds" 2 "$(grep -cF '[compose][--profile][updater][build][updater]' "$markers/calls.log" || true)"
  check "$name/rollback-fail/ups" 2 "$(grep -cF '[compose][up]' "$markers/calls.log" || true)"
  if grep -qF '{{.State.Health.Status}}' "$markers/calls.log"; then
    fail "$name/rollback-fail/health" "a failed rollback ran a health inspect: $(cat "$markers/calls.log")"
  fi
  assertions=$((assertions + 1))
  expect_no_scratch "$name/rollback-fail/scratch"

  # 10b. Rollback image build failure keeps both errors and the recorded deployment state.
  reset_fake
  use_update rollback-build-fail
  reset_update
  deploy="$root/rollback-build-fail-repo"
  make_two_commit_repo "$deploy"
  previous="$update_previous"
  new="$update_new"
  write_deployment "$previous"
  deployment_before="$(file_digest "$update/deployment.json")"
  touch "$markers/fail_up" "$markers/fail_rollback_build"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/rollback-build-fail/exit" 1 "$rc"
  check "$name/rollback-build-fail/status" failed "$(report_string status)"
  check "$name/rollback-build-fail/commit" "$new" "$(report_string commit)"
  check "$name/rollback-build-fail/previous" "\"$previous\"" "$(report_value previous_commit)"
  check "$name/rollback-build-fail/message" \
    "update to ${new:0:7} failed: new stack up failed; rollback to ${previous:0:7} failed: rollback image build failed" \
    "$(report_string message)"
  check "$name/rollback-build-fail/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  check "$name/rollback-build-fail/calls" 6 "$(call_count)"
  expect_call 1 '[compose][--profile][updater][build][updater]' "$name/rollback-build-fail/calls/1"
  expect_call 2 '[inspect][--format][{{.Id}}][controller]' "$name/rollback-build-fail/calls/2"
  expect_call 3 '[compose][up][-d][--build][--wait][--wait-timeout][120]' "$name/rollback-build-fail/calls/3"
  expect_call 4 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/rollback-build-fail/calls/4"
  expect_call 5 '[compose][--profile][updater][build][updater]' "$name/rollback-build-fail/calls/5"
  expect_call 6 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/rollback-build-fail/calls/6"
  check "$name/rollback-build-fail/builds" 2 "$(grep -cF '[compose][--profile][updater][build][updater]' "$markers/calls.log" || true)"
  check "$name/rollback-build-fail/ups" 1 "$(grep -cF '[compose][up]' "$markers/calls.log" || true)"
  if grep -qF '{{.State.Health.Status}}' "$markers/calls.log"; then
    fail "$name/rollback-build-fail/health" "a failed rollback build ran a health inspect: $(cat "$markers/calls.log")"
  fi
  assertions=$((assertions + 1))
  log_contains "$name/rollback-build-fail/log/failure" 'new stack up failed'
  log_contains "$name/rollback-build-fail/log/rollback" 'rollback image build failed'
  expect_no_scratch "$name/rollback-build-fail/scratch"

  # 11. A previous deployment commit missing from local history refuses rollback before rebuilding anything.
  reset_fake
  use_update missing-previous
  reset_update
  deploy="$root/missing-previous-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  missing="0123456789abcdef0123456789abcdef01234567"
  write_deployment "$missing"
  deployment_before="$(file_digest "$update/deployment.json")"
  touch "$markers/fail_up"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/missing-previous/exit" 1 "$rc"
  check "$name/missing-previous/status" failed "$(report_string status)"
  check "$name/missing-previous/commit" "$master" "$(report_string commit)"
  check "$name/missing-previous/previous" "\"$missing\"" "$(report_value previous_commit)"
  check "$name/missing-previous/message" \
    "update to ${master:0:7} failed: new stack up failed; rollback to ${missing:0:7} failed: the previous commit ${missing:0:7} is missing from the local git history" \
    "$(report_string message)"
  check "$name/missing-previous/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  check "$name/missing-previous/calls" 4 "$(call_count)"
  expect_call 4 '[compose][logs][--no-color][--tail][200][controller][broker]' "$name/missing-previous/calls/4"
  expect_no_scratch "$name/missing-previous/scratch"

  # 12. Malformed deployment state fails before any docker call and is left untouched.
  reset_fake
  use_update malformed
  reset_update
  deploy="$root/malformed-repo"
  make_master_repo "$deploy" "new-marker"
  master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
  mkdir -p "$update" || fail "$name/malformed" "could not create $update"
  printf '{broken' >"$update/deployment.json"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/malformed/exit" 1 "$rc"
  check "$name/malformed/status" failed "$(report_string status)"
  check "$name/malformed/commit" "$master" "$(report_string commit)"
  check "$name/malformed/previous" null "$(report_value previous_commit)"
  case "$(report_string message)" in
    *'deployment.json'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/malformed/message" "the failure does not name deployment.json: $(report_string message)" ;;
  esac
  check "$name/malformed/deployment" '{broken' "$(cat "$update/deployment.json")"
  expect_no_docker_calls "$name/malformed/docker"
  expect_no_scratch "$name/malformed/scratch"

  # 13. A configured AMD GPU overlay adds both -f files to compose up only, never to the updater build, logs or inspect.
  for backend in vulkan rocm; do
    reset_fake
    use_update "overlay-$backend"
    reset_update
    deploy="$root/overlay-$backend-repo"
    make_master_repo "$deploy" "new-marker"
    master="$(update_git "$deploy" rev-parse HEAD)" || fail "$name/git" "could not read master's commit"
    printf '[dictation]\ngpu = "%s"\n' "$backend" >"$config"
    rc=0
    invoke_updater "$deploy" || rc=$?
    check "$name/overlay/$backend/exit" 0 "$rc"
    check "$name/overlay/$backend/status" succeeded "$(report_string status)"
    check "$name/overlay/$backend/calls" 6 "$(call_count)"
    expect_call 1 '[compose][--profile][updater][build][updater]' "$name/overlay/$backend/calls/1"
    expect_call 3 "[compose][-f][compose.yaml][-f][compose.$backend.yaml][up][-d][--build][--wait][--wait-timeout][120]" "$name/overlay/$backend/calls/3"
    expect_call 5 '[inspect][--format][{{.State.Health.Status}}][controller]' "$name/overlay/$backend/calls/5"
    expect_call 6 '[inspect][--format][{{.State.Health.Status}}][broker]' "$name/overlay/$backend/calls/6"
    if grep -qF '[compose][--profile][updater][build][updater][-f]' "$markers/calls.log"; then
      fail "$name/overlay/$backend/build" "the overlay reached the updater image build: $(cat "$markers/calls.log")"
    fi
    assertions=$((assertions + 1))
    expect_no_scratch "$name/overlay/$backend/scratch"
  done
  printf '[dictation]\ngpu = "off"\n' >"$config"

  # 14. A malformed or unknown gpu value fails closed before any docker call and keeps deployment state.
  reset_fake
  use_update bad-config
  reset_update
  deploy="$root/bad-config-repo"
  make_two_commit_repo "$deploy"
  previous="$update_previous"
  new="$update_new"
  write_deployment "$previous"
  deployment_before="$(file_digest "$update/deployment.json")"
  printf '[dictation]\ngpu = "cuda"\n' >"$config"
  rc=0
  invoke_updater "$deploy" || rc=$?
  check "$name/bad-config/exit" 1 "$rc"
  check "$name/bad-config/status" failed "$(report_string status)"
  check "$name/bad-config/commit" "$new" "$(report_string commit)"
  check "$name/bad-config/previous" "\"$previous\"" "$(report_value previous_commit)"
  message="$(report_string message)"
  case "$message" in
    *"$config"*dictation*gpu*) assertions=$((assertions + 1)) ;;
    *) fail "$name/bad-config/message" "the failure does not name the config and gpu: $message" ;;
  esac
  check "$name/bad-config/deployment" "$deployment_before" "$(file_digest "$update/deployment.json")"
  expect_no_docker_calls "$name/bad-config/docker"
  expect_no_scratch "$name/bad-config/scratch"
  printf '[dictation]\ngpu = "off"\n' >"$config"

  rm -rf "$root"
}

# case_compose_stack: build and start the real Compose stack in an isolated project. The base `compose.yaml` is the
# production definition; a generated override keeps the fixed service definitions (targets, entrypoints, healthchecks,
# hardening) while moving the host state, secrets, git credentials and Compose project/network to scratch names so a
# host stack is never touched. Then the stack's healthchecks, fixed names, users, mounts, network and proxy refusals
# are measured through the daemon.
case_compose_stack() {
  # daemon-only: builds the Compose image targets and starts the stack on the Docker daemon
  local name=case_compose_stack root="$repo_root/target/verify-compose-$$"
  local version tag pin node_major port compose_project label status out project_ip mounts bhealth health
  local tls_log tls_deadline tls_mounts
  local controller_name broker_name egress_name key_name mcp_name pinned_name tls_name dictation_name
  local dictation_port dictation_network
  local fixed_in_use=0 hs_before hs_after egress_before egress_after
  local -a proxy_names=()
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  if ! docker compose version >/dev/null 2>&1; then
    skip 'SKIP %s: Docker Compose is not available\n' "$name"
    return 0
  fi
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to pick the isolated host port\n' "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  compose_project="holosmith-gate-$$"
  label="$(gate_run_label)"
  [ -n "$label" ] || label="verify-run-$$"
  compose_root="$root"
  mkdir -p "$root/lib/data/secrets" "$root/lib/data/dictation" "$root/lib/projects" \
    "$root/home/.ssh" "$root/home/.config/git" \
    "$root/deployment/.git" || fail "$name/mkdir" "could not create $root"
  chmod 0700 "$root/lib/data/dictation" || fail "$name/mkdir" "could not set the dictation model directory mode"
  printf 'name: holosmith-gate-deployment\n' >"$root/deployment/compose.yaml"
  version="$("$artifact" version 2>/dev/null | sed -n 's/^version //p')"
  tag="$("$artifact" version 2>/dev/null | sed -n 's/^git_tag //p')"
  pin="$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)"
  [ -n "$version" ] && [ -n "$pin" ] || fail "$name/version" "the artifact's version report is incomplete"
  node_major="$(compose_build_arg "$repo_root" HOLOSMITH_NODE_IMAGE)"
  node_major="${node_major%%-*}"
  case "$node_major" in
    '' | *[!0-9]*) fail "$name/version" "compose.yaml's HOLOSMITH_NODE_IMAGE names no node major: $node_major" ;;
  esac
  port="$(free_port)" || fail "$name/port" "could not ask the kernel for a port"
  dictation_port="$(free_port)" || fail "$name/dictation/port" "could not ask the kernel for a dictation port"
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:%s"\nmin_free_gb = 1\nmachine_name = "gate"\n' \
    "$owner" "$port" >"$root/lib/config.toml"
  chmod 0644 "$root/lib/config.toml"
  printf '[providers]\n\n[sessions]\n' >"$root/lib/data/secrets/keys.toml"
  chmod 0600 "$root/lib/data/secrets/keys.toml"
  printf '[user]\n\tname = verify\n\temail = %s\n' "$owner" >"$root/home/.gitconfig"
  chmod 0644 "$root/home/.gitconfig"

  for n in controller broker egress-proxy key-proxy mcp-proxy pinned-proxy tls-proxy cli workspace dictation; do
    if docker container inspect "$n" >/dev/null 2>&1; then fixed_in_use=1; fi
  done
  if [ "$fixed_in_use" -eq 1 ]; then
    controller_name="${compose_project}-controller"
    broker_name="${compose_project}-broker"
    egress_name="${compose_project}-egress-proxy"
    key_name="${compose_project}-key-proxy"
    mcp_name="${compose_project}-mcp-proxy"
    pinned_name="${compose_project}-pinned-proxy"
    tls_name="${compose_project}-tls-proxy"
    dictation_name="${compose_project}-dictation"
  else
    controller_name=controller
    broker_name=broker
    egress_name=egress-proxy
    key_name=key-proxy
    mcp_name=mcp-proxy
    pinned_name=pinned-proxy
    tls_name=tls-proxy
    dictation_name=dictation
  fi
  proxy_names=("$egress_name" "$key_name" "$mcp_name" "$pinned_name")

  local override="$root/compose.override.yaml"
  compose_override="$override"
  service_head() {
    printf '  %s:\n    labels:\n      org.holosmith.gate.run: "%s"\n' "$1" "$label"
    if [ "$fixed_in_use" -eq 1 ]; then
      printf '    container_name: %s-%s\n' "$compose_project" "$1"
    fi
  }
  {
    cat <<EOF
name: $compose_project
networks:
  egress:
    name: ${compose_project}-egress
    labels:
      org.holosmith.gate.run: "$label"
services:
EOF
    service_head controller
    cat <<EOF
    environment:
      HOME: $root/home
    volumes: !override
      - type: bind
        source: $root/lib/config.toml
        target: /var/lib/holosmith/config.toml
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/lib
        target: /var/lib/holosmith
      - type: bind
        source: $root/home/.gitconfig
        target: $root/home/.gitconfig
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/home/.ssh
        target: $root/home/.ssh
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/home/.config/git
        target: $root/home/.config/git
        read_only: true
        bind:
          create_host_path: false
EOF
    service_head broker
    cat <<EOF
    group_add:
      - "$(stat -c '%g' /var/run/docker.sock)"
    environment:
      HOLOSMITH_DEPLOYMENT_ROOT: $root/deployment
      HOME: $root/home
    volumes: !override
      - type: bind
        source: $root/lib
        target: /var/lib/holosmith
      - type: bind
        source: $root/lib/config.toml
        target: /var/lib/holosmith/config.toml
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: /var/run/docker.sock
        target: /var/run/docker.sock
      - type: bind
        source: /dev
        target: /dev
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/deployment
        target: /deployment
        read_only: true
        bind:
          create_host_path: false
EOF
    for svc in egress-proxy key-proxy mcp-proxy pinned-proxy; do
      service_head "$svc"
      cat <<EOF
    volumes: !override
      - type: bind
        source: $root/lib/config.toml
        target: /var/lib/holosmith/config.toml
        read_only: true
        bind:
          create_host_path: false
EOF
      case "$svc" in
        key-proxy | mcp-proxy)
          cat <<EOF
      - type: bind
        source: $root/lib/data/secrets
        target: /var/lib/holosmith/data/secrets
        read_only: true
        bind:
          create_host_path: false
EOF
          ;;
      esac
    done
    service_head tls-proxy
    cat <<EOF
    volumes: !override
      - type: bind
        source: $root/lib
        target: /var/lib/holosmith
      - type: bind
        source: $root/lib/config.toml
        target: /var/lib/holosmith/config.toml
        read_only: true
        bind:
          create_host_path: false
EOF
    service_head cli
    cat <<EOF
    volumes: !override
      - type: bind
        source: $root/lib/config.toml
        target: /var/lib/holosmith/config.toml
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/lib
        target: /var/lib/holosmith
      - type: bind
        source: $root/home/.gitconfig
        target: $root/home/.gitconfig
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/home/.ssh
        target: $root/home/.ssh
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/home/.config/git
        target: $root/home/.config/git
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: /var/run/docker.sock
        target: /var/run/docker.sock
      - type: bind
        source: /dev
        target: /dev
        read_only: true
        bind:
          create_host_path: false
EOF
    service_head workspace
    cat <<EOF
    volumes: !override
      - type: bind
        source: $repo_root
        target: $PWD
      - type: bind
        source: /var/run/docker.sock
        target: /var/run/docker.sock
EOF
    service_head dictation
    cat <<EOF
    ports: !override
      - "127.0.0.1:$dictation_port:8091"
    volumes: !override
      - type: bind
        source: $root/lib/config.toml
        target: /var/lib/holosmith/config.toml
        read_only: true
        bind:
          create_host_path: false
      - type: bind
        source: $root/lib/data/dictation
        target: /var/lib/holosmith/data/dictation
        read_only: true
        bind:
          create_host_path: false
EOF
  } >"$override"

  compose_run() {
    HOLOSMITH_UID="$(id -u)" HOLOSMITH_GID="$(id -g)" HOME="$root/home" PWD="$repo_root" \
      docker compose -p "$compose_project" -f "$repo_root/compose.yaml" -f "$override" "$@"
  }
  hs_before="$(docker ps -a --format '{{.Names}}' 2>/dev/null | grep '^hs_' | sort || true)"
  egress_before="$(docker network inspect egress --format '{{.Id}} {{.Internal}} {{range .Containers}}{{.Name}},{{end}}' 2>/dev/null || true)"

  status=0
  compose_run config --quiet >"$root/config.log" 2>&1 || status=$?
  check "$name/config/exit" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/config" "docker compose config refused the isolated stack: $(tail -10 "$root/config.log")"

  # The base stack carries no GPU devices or group additions; each overlay requires both optional group ids.
  compose_run config >"$root/config.rendered.yaml" 2>"$root/config.rendered.err" ||
    fail "$name/config/render" "docker compose config failed: $(cat "$root/config.rendered.err")"
  if grep -qE '/dev/(dri|kfd)|HOLOSMITH_VIDEO_GID|HOLOSMITH_RENDER_GID' "$root/config.rendered.yaml"; then
    fail "$name/config/gpu" "the base stack carries GPU devices or group ids: $(cat "$root/config.rendered.yaml")"
  fi
  assertions=$((assertions + 1))
  for overlay in compose.vulkan.yaml compose.rocm.yaml; do
    status=0
    HOLOSMITH_UID="$(id -u)" HOLOSMITH_GID="$(id -g)" HOLOSMITH_VIDEO_GID=44 HOLOSMITH_RENDER_GID=109 \
      HOME="$root/home" PWD="$repo_root" \
      docker compose -p "$compose_project" -f "$repo_root/compose.yaml" -f "$repo_root/$overlay" \
      config --quiet >"$root/overlay-$overlay.log" 2>&1 || status=$?
    check "$name/overlay/$overlay/config" 0 "$status"
    [ "$status" -eq 0 ] || fail "$name/overlay/$overlay/config" "$overlay refused valid GIDs: $(cat "$root/overlay-$overlay.log")"
    status=0
    HOLOSMITH_VIDEO_GID= HOLOSMITH_RENDER_GID= HOLOSMITH_UID="$(id -u)" HOLOSMITH_GID="$(id -g)" \
      HOME="$root/home" PWD="$repo_root" \
      docker compose -p "$compose_project" -f "$repo_root/compose.yaml" -f "$repo_root/$overlay" \
      config --quiet >"$root/overlay-$overlay-nogid.log" 2>&1 || status=$?
    check "$name/overlay/$overlay/requires-gids" 1 "$status"
  done

  status=0
  run_build "$name" "$root/build.log" compose_run --profile cli --profile workspace --profile updater \
    build controller broker egress-proxy cli workspace updater tls-proxy dictation || status=$?
  check "$name/build/exit" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/build" "docker compose build failed: $(tail -20 "$root/build.log")"
  for image in holosmith-controller:local holosmith-broker:local holosmith-proxy:local holosmith:local holosmith-workspace:local holosmith-updater:local holosmith-tls:local holosmith-dictation:local; do
    docker image inspect "$image" >/dev/null 2>&1 ||
      fail "$name/build/image" "docker compose build left no $image"
    assertions=$((assertions + 1))
  done

  # The updater image carries only its binary and the tools it runs: git, tar, the Docker CLI with compose and buildx,
  # certificates, and no source-fetching curl. Its fixed entrypoint is the binary, which refuses to run without --apply.
  out="$(docker image inspect --format '{{json .Config.Entrypoint}}' holosmith-updater:local 2>/dev/null | tr -d '\r')"
  case "$out" in
    *'/usr/local/bin/holosmith-updater'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/updater/image/entrypoint" "updater image entrypoint is not /usr/local/bin/holosmith-updater: $out" ;;
  esac
  status=0
  docker run --rm --network none --label "org.holosmith.gate.run=$label" \
    --user "$(id -u):$(id -g)" --entrypoint /bin/sh holosmith-updater:local -c '
      command -v holosmith-updater >/dev/null &&
      command -v git >/dev/null &&
      command -v tar >/dev/null &&
      command -v docker >/dev/null &&
      docker compose version >/dev/null &&
      docker buildx version >/dev/null &&
      test -s /etc/ssl/certs/ca-certificates.crt &&
      ! command -v curl >/dev/null
    ' >"$root/updater-smoke.log" 2>&1 || status=$?
  check "$name/updater/image/smoke" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/updater/image/smoke" "updater image smoke failed: $(tail -20 "$root/updater-smoke.log")"
  status=0
  docker run --rm --network none --label "org.holosmith.gate.run=$label" \
    --user "$(id -u):$(id -g)" holosmith-updater:local >"$root/updater-apply.log" 2>&1 || status=$?
  check "$name/updater/image/apply-required" 2 "$status"
  grep -qF 'usage: holosmith-updater --apply' "$root/updater-apply.log" ||
    fail "$name/updater/image/apply-required" "the updater entrypoint without --apply did not print usage: $(cat "$root/updater-apply.log")"
  assertions=$((assertions + 1))
  compose_run config --services >"$root/services.log" 2>&1 ||
    fail "$name/updater/profile/config" "docker compose config --services failed: $(tail -10 "$root/services.log")"
  if grep -qxF updater "$root/services.log"; then
    fail "$name/updater/profile/gated" "the updater service is listed without --profile updater: $(cat "$root/services.log")"
  fi
  assertions=$((assertions + 1))
  compose_run --profile updater config --services >"$root/services-updater.log" 2>&1 ||
    fail "$name/updater/profile/config-updater" "docker compose --profile updater config --services failed: $(tail -10 "$root/services-updater.log")"
  grep -qxF updater "$root/services-updater.log" ||
    fail "$name/updater/profile/listed" "the updater service is not listed under --profile updater: $(cat "$root/services-updater.log")"
  assertions=$((assertions + 1))
  status=0
  docker run --rm --network none --label "org.holosmith.gate.run=$label" \
    --user "$(id -u):$(id -g)" --entrypoint /bin/sh holosmith-tls:local -c '
      command -v holosmith-proxy >/dev/null &&
      command -v caddy >/dev/null &&
      command -v ip >/dev/null &&
      test -s /etc/ssl/certs/ca-certificates.crt
    ' >"$root/tls-smoke.log" 2>&1 || status=$?
  check "$name/tls/image/smoke" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/tls/image/smoke" "tls image smoke failed: $(tail -20 "$root/tls-smoke.log")"

  status=0
  docker run --rm --network none --label "org.holosmith.gate.run=$label" \
    --user "$(id -u):$(id -g)" --entrypoint /bin/sh holosmith-dictation:local -c \
    'command -v holosmith-proxy >/dev/null && test -x /usr/local/bin/holosmith-dictation-worker' \
    >"$root/dictation-smoke.log" 2>&1 || status=$?
  check "$name/dictation/image/smoke" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/dictation/image/smoke" "dictation image smoke failed: $(tail -20 "$root/dictation-smoke.log")"

  status=0
  compose_run --profile workspace run --rm --no-deps -e HOME=/tmp workspace -c \
    'cargo --version && rustc --version && node --version && npm --version && x86_64-linux-musl-gcc --version && openssl version && docker compose version && python3 --version && rg --version' \
    >"$root/workspace.out" 2>&1 || status=$?
  check "$name/workspace/exit" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/workspace" "workspace toolchain smoke failed: $(tail -20 "$root/workspace.out")"
  out="$(cat "$root/workspace.out")"
  for needle in 'cargo ' 'rustc ' "v$node_major." 'x86_64-linux-musl-gcc' 'OpenSSL' 'Docker Compose version' 'Python 3' 'ripgrep'; do
    case "$out" in
      *"$needle"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/workspace/tool" "workspace smoke does not name '$needle': $out" ;;
    esac
  done
  printf '%s\n' "$out" | grep -qE '^[0-9]+\.[0-9]+' ||
    fail "$name/workspace/npm" "workspace smoke printed no npm version line: $out"
  assertions=$((assertions + 1))

  status=0
  compose_run up -d --no-build >"$root/up.log" 2>&1 || status=$?
  check "$name/up/exit" 0 "$status"
  [ "$status" -eq 0 ] || fail "$name/up" "docker compose up failed: $(tail -20 "$root/up.log")"
  compose_started=1
  # The generated smoke config deliberately leaves `control_origin` at its HTTP default, so tls-proxy refuses before
  # touching the tailnet or binding its port. This is the no-tailnet and no-collision design for the whole-stack smoke.
  tls_deadline=$((SECONDS + 30))
  tls_log=""
  while [ "$SECONDS" -lt "$tls_deadline" ]; do
    tls_log="$(docker logs "$tls_name" 2>&1 || true)"
    case "$tls_log" in
      *'control_origin "http://localhost:8080" is not an https:// origin'*) break ;;
    esac
    sleep 0.5
  done
  case "$tls_log" in
    *'control_origin "http://localhost:8080" is not an https:// origin'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/tls/refusal" "tls-proxy did not refuse the smoke config's HTTP control_origin: $tls_log" ;;
  esac
  local deadline=$((SECONDS + 90))
  health=none
  bhealth=none
  while [ "$SECONDS" -lt "$deadline" ]; do
    health="$(docker inspect --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$controller_name" 2>/dev/null || true)"
    bhealth="$(docker inspect --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$broker_name" 2>/dev/null || true)"
    [ "$health" = healthy ] && [ "$bhealth" = healthy ] && break
    sleep 0.5
  done
  check "$name/controller/healthy" healthy "$health"
  check "$name/broker/healthy" healthy "$bhealth"
  [ "$health" = healthy ] || fail "$name/controller/health" "controller health is '$health': $(docker logs "$controller_name" 2>&1 | tail -10)"
  [ "$bhealth" = healthy ] || fail "$name/broker/health" "broker health is '$bhealth': $(docker logs "$broker_name" 2>&1 | tail -10)"

  docker inspect --format '{{.HostConfig.NetworkMode}}' "$controller_name" | grep -qx host ||
    fail "$name/controller/network" "controller is not on the host network"
  check "$name/controller/user" "$(id -u):$(id -g)" "$(docker inspect --format '{{.Config.User}}' "$controller_name")"
  docker inspect --format '{{json .Config.Healthcheck.Test}}' "$controller_name" | grep -q -- '--healthcheck' ||
    fail "$name/controller/healthcheck" "controller healthcheck does not call --healthcheck"
  assertions=$((assertions + 1))
  mounts="$(docker inspect --format '{{json .Mounts}}' "$controller_name")"
  case "$mounts" in *docker.sock*) fail "$name/controller/socket" "controller mounts the Docker socket" ;; esac
  case "$mounts" in *config.toml*'"RW":false'*) assertions=$((assertions + 1)) ;; *) fail "$name/controller/config" "controller config mount is not read-only: $mounts" ;; esac
  python3 - "$port" <<'PY' >"$root/health.json"
import socket, sys
s = socket.create_connection(("127.0.0.1", int(sys.argv[1])), timeout=5)
s.sendall(b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
data = b""
while True:
    chunk = s.recv(4096)
    if not chunk: break
    data += chunk
print(data.split(b"\r\n\r\n", 1)[1].decode())
PY
  out="$(cat "$root/health.json")"
  case "$out" in
    *'"name":"holosmith"'*'"version":"'"$version"'"'*'"uptime_s":'*'"machine_name":"gate"'*'"draining":false'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/controller/health_payload" "health payload is not the five-key shape: $out" ;;
  esac
  case "$out" in *'"role"'*) fail "$name/controller/role" "health payload still carries role: $out" ;; esac

  docker inspect --format '{{.HostConfig.NetworkMode}}' "$broker_name" | grep -qx none ||
    fail "$name/broker/network" "broker is not network none"
  docker inspect --format '{{json .Config.Healthcheck.Test}}' "$broker_name" | grep -q -- '--healthcheck' ||
    fail "$name/broker/healthcheck" "broker healthcheck does not call --healthcheck"
  assertions=$((assertions + 1))
  check "$name/broker/user" "$(id -u):$(id -g)" "$(docker inspect --format '{{.Config.User}}' "$broker_name")"
  mounts="$(docker inspect --format '{{json .Mounts}}' "$broker_name")"
  case "$mounts" in *docker.sock*) assertions=$((assertions + 1)) ;; *) fail "$name/broker/socket" "broker does not mount the Docker socket: $mounts" ;; esac
  out="$(docker inspect --format '{{range .Mounts}}{{.Source}}->{{.Destination}}:{{.RW}} {{end}}' "$broker_name" 2>/dev/null || true)"
  case "$out" in
    *"/dev->/dev:false"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/broker/dev" "broker does not mount the host device tree read-only: $out" ;;
  esac

  for n in "${proxy_names[@]}"; do
    [ "$(docker inspect --format '{{.State.Running}}' "$n" 2>/dev/null | tr -d '\r')" = true ] ||
      fail "$name/proxy/run" "$n is not running"
    assertions=$((assertions + 1))
    check "$name/proxy/$n/restart" unless-stopped "$(docker inspect --format '{{.HostConfig.RestartPolicy.Name}}' "$n")"
    check "$name/proxy/$n/capdrop" '["ALL"]' "$(docker inspect --format '{{json .HostConfig.CapDrop}}' "$n" | tr -d '\r')"
    docker inspect --format '{{json .HostConfig.SecurityOpt}}' "$n" | grep -q 'no-new-privileges' ||
      fail "$name/proxy/$n/security" "$n has no no-new-privileges"
    assertions=$((assertions + 1))
    check "$name/proxy/$n/healthcheck" none "$(docker inspect --format '{{if .Config.Healthcheck}}set{{else}}none{{end}}' "$n")"
    mounts="$(docker inspect --format '{{json .Mounts}}' "$n")"
    case "$mounts" in *config.toml*) assertions=$((assertions + 1)) ;; *) fail "$name/proxy/$n/config" "$n does not mount config: $mounts" ;; esac
    case "$n" in
      "$key_name" | "$mcp_name")
        case "$mounts" in *secrets*) assertions=$((assertions + 1)) ;; *) fail "$name/proxy/$n/secrets" "$n does not mount the secrets directory: $mounts" ;; esac
        check "$name/proxy/$n/user" "$(id -u):$(id -g)" "$(docker inspect --format '{{.Config.User}}' "$n")"
        ;;
      *)
        check "$name/proxy/$n/user" "65534:65534" "$(docker inspect --format '{{.Config.User}}' "$n")"
        ;;
    esac
  done
  # The fixed dictation service: running on its own bridge network, loopback-only port, hardened, 2 CPUs,
  # strict read-only config and model-directory mounts, and no healthcheck or GPU devices in the CPU stack.
  [ "$(docker inspect --format '{{.State.Running}}' "$dictation_name" 2>/dev/null | tr -d '\r')" = true ] ||
    fail "$name/dictation/run" "$dictation_name is not running"
  assertions=$((assertions + 1))
  check "$name/dictation/restart" unless-stopped "$(docker inspect --format '{{.HostConfig.RestartPolicy.Name}}' "$dictation_name")"
  check "$name/dictation/capdrop" '["ALL"]' "$(docker inspect --format '{{json .HostConfig.CapDrop}}' "$dictation_name" | tr -d '\r')"
  docker inspect --format '{{json .HostConfig.SecurityOpt}}' "$dictation_name" | grep -q 'no-new-privileges' ||
    fail "$name/dictation/security" "$dictation_name has no no-new-privileges"
  assertions=$((assertions + 1))
  check "$name/dictation/healthcheck" none "$(docker inspect --format '{{if .Config.Healthcheck}}set{{else}}none{{end}}' "$dictation_name")"
  check "$name/dictation/user" "$(id -u):$(id -g)" "$(docker inspect --format '{{.Config.User}}' "$dictation_name")"
  check "$name/dictation/cpus" 2000000000 "$(docker inspect --format '{{.HostConfig.NanoCpus}}' "$dictation_name" | tr -d '\r')"
  check "$name/dictation/devices" null "$(docker inspect --format '{{json .HostConfig.Devices}}' "$dictation_name" | tr -d '\r')"
  check "$name/dictation/groupadd" null "$(docker inspect --format '{{json .HostConfig.GroupAdd}}' "$dictation_name" | tr -d '\r')"
  out="$(docker inspect --format '{{(index (index .NetworkSettings.Ports "8091/tcp") 0).HostIp}} {{(index (index .NetworkSettings.Ports "8091/tcp") 0).HostPort}}' "$dictation_name" 2>/dev/null | tr -d '\r')"
  check "$name/dictation/port" "127.0.0.1 $dictation_port" "$out"
  mounts="$(docker inspect --format '{{json .Mounts}}' "$dictation_name")"
  case "$mounts" in
    *docker.sock* | *secrets*) fail "$name/dictation/mount/forbidden" "$dictation_name mounts a socket or secrets: $mounts" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  out="$(docker inspect --format '{{range .Mounts}}{{.Source}}->{{.Destination}}:{{.RW}} {{end}}' "$dictation_name" 2>/dev/null || true)"
  case "$out" in
    *"$root/lib/config.toml->/var/lib/holosmith/config.toml:false"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/dictation/mount/config" "$dictation_name config mount is not strict read-only: $out" ;;
  esac
  case "$out" in
    *"$root/lib/data/dictation->/var/lib/holosmith/data/dictation:false"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/dictation/mount/model" "$dictation_name model directory mount is not strict read-only: $out" ;;
  esac
  docker network inspect "${compose_project}_dictation" --format '{{range .Containers}}{{.Name}} {{end}}' 2>/dev/null | grep -q "$dictation_name" ||
    fail "$name/dictation/network" "$dictation_name is not on ${compose_project}_dictation"
  assertions=$((assertions + 1))
  check "$name/egress/internal" false "$(docker network inspect "${compose_project}-egress" --format '{{.Internal}}' 2>/dev/null | tr -d '\r')"
  # The TLS proxy: exists under its fixed or prefixed name, host network, unprivileged uid/gid with all capabilities
  # dropped and none added, no healthcheck, scratch root rw and strict config bind, no Docker socket, and not
  # attached to the project's egress network.
  docker inspect "$tls_name" >/dev/null 2>&1 || fail "$name/tls/exists" "$tls_name does not exist"
  assertions=$((assertions + 1))
  check "$name/tls/restart" unless-stopped "$(docker inspect --format '{{.HostConfig.RestartPolicy.Name}}' "$tls_name")"
  check "$name/tls/network" host "$(docker inspect --format '{{.HostConfig.NetworkMode}}' "$tls_name")"
  check "$name/tls/user" "$(id -u):$(id -g)" "$(docker inspect --format '{{.Config.User}}' "$tls_name")"
  check "$name/tls/capdrop" '["ALL"]' "$(docker inspect --format '{{json .HostConfig.CapDrop}}' "$tls_name" | tr -d '\r')"
  check "$name/tls/capadd" null "$(docker inspect --format '{{json .HostConfig.CapAdd}}' "$tls_name" | tr -d '\r')"
  docker inspect --format '{{json .HostConfig.SecurityOpt}}' "$tls_name" | grep -q 'no-new-privileges' ||
    fail "$name/tls/security" "$tls_name has no no-new-privileges"
  assertions=$((assertions + 1))
  check "$name/tls/healthcheck" none "$(docker inspect --format '{{if .Config.Healthcheck}}set{{else}}none{{end}}' "$tls_name")"
  mounts="$(docker inspect --format '{{json .Mounts}}' "$tls_name" 2>/dev/null || true)"
  case "$mounts" in
    *docker.sock*) fail "$name/tls/socket" "$tls_name mounts the Docker socket: $mounts" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  tls_mounts="$(docker inspect --format '{{range .Mounts}}{{.Source}}->{{.Destination}}:{{.RW}} {{end}}' "$tls_name" 2>/dev/null || true)"
  case "$tls_mounts" in
    *"$root/lib->/var/lib/holosmith:true"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/tls/mount/root" "$tls_name does not mount the scratch root rw at /var/lib/holosmith: $tls_mounts" ;;
  esac
  case "$tls_mounts" in
    *"$root/lib/config.toml->/var/lib/holosmith/config.toml:false"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/tls/mount/config" "$tls_name does not mount config read-only from the scratch root: $tls_mounts" ;;
  esac
  local endpoints
  endpoints="$(docker network inspect "${compose_project}-egress" --format '{{range .Containers}}{{.Name}} {{end}}' 2>/dev/null)"
  for n in "${proxy_names[@]}"; do
    case "$endpoints" in *"$n"*) assertions=$((assertions + 1)) ;; *) fail "$name/egress/endpoint" "$n is not on ${compose_project}-egress: $endpoints" ;; esac
  done
  case "$endpoints" in
    *"$tls_name"*) fail "$name/tls/egress" "$tls_name is on ${compose_project}-egress: $endpoints" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  case "$endpoints" in
    *"$dictation_name"*) fail "$name/dictation/egress" "$dictation_name is on ${compose_project}-egress: $endpoints" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  hs_after="$(docker ps -a --format '{{.Names}}' 2>/dev/null | grep '^hs_' | sort || true)"
  check "$name/host/hs_untouched" "$hs_before" "$hs_after"
  egress_after="$(docker network inspect egress --format '{{.Id}} {{.Internal}} {{range .Containers}}{{.Name}},{{end}}' 2>/dev/null || true)"
  check "$name/host/egress_untouched" "$egress_before" "$egress_after"

  status=0
  compose_run exec -T controller /usr/local/bin/holosmith-controller --config /var/lib/holosmith/config.toml --port 1 --healthcheck >/dev/null 2>&1 || status=$?
  check "$name/healthcheck/controller/negative" 1 "$status"
  status=0
  compose_run exec -T broker /usr/local/bin/holosmith-broker --config /var/lib/holosmith/config.toml --socket /var/lib/holosmith/data/run/absent.sock --healthcheck >/dev/null 2>&1 || status=$?
  check "$name/healthcheck/broker/negative" 1 "$status"

  project_ip="$(docker inspect --format '{{(index .NetworkSettings.Networks "'"${compose_project}-egress"'").IPAddress}}' "$egress_name" 2>/dev/null)"
  [ -n "$project_ip" ] || fail "$name/proxy/ip" "could not read the egress proxy's address"
  out="$(python3 - "$project_ip" 3128 <<'PY' 2>/dev/null || true
import socket, sys
s = socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=5)
s.sendall(b"CONNECT not-listed.example:443 HTTP/1.1\r\nHost: not-listed.example\r\n\r\n")
print(s.recv(256).decode("utf-8", "replace").split("\r\n", 1)[0])
PY
)"
  check "$name/egress/refusal" "HTTP/1.1 403 Forbidden" "$out"

  dictation_network="${compose_project}_dictation"
  compose_down
  if docker network inspect "$dictation_network" >/dev/null 2>&1; then
    fail "$name/dictation/network/removed" "compose down left $dictation_network behind"
  fi
  assertions=$((assertions + 1))
  rm -rf "$root"
  compose_root=""
  start_controller
}

# case_tls_proxy_serve: the built Caddy image serving the internal-CA HTTPS TLS proxy for real, after `case_compose_stack`
# built `holosmith-tls:local`. A node upstream in its own container answers `/echo`, `/ws` and streaming `/sse` on
# loopback:8080; the tls container shares its network namespace, gets a fake `ip` on PATH returning the node
# container's bridge IPv4 as `tailscale0`, binds that IPv4:8080 with the image's Caddy and no capabilities, and
# exposes root.crt under the scratch mounted `/var/lib/holosmith`. The host proves TLS verification with that root
# CA, Host/Origin/path forwarding, WebSocket 101 and unbuffered SSE, then the TCP/UDP listening sockets and file
# modes, and finally moves the data root and shows the same CA root and trust survive.
case_tls_proxy_serve() {
  # daemon-only: a real Caddy on a real tailnet-named listener, a node upstream, and WebSocket/SSE byte streams
  local name=case_tls_proxy_serve image_tls=holosmith-tls:local image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-tls-serve-$$"
  local lib="$root/lib"
  local config="$lib/config.toml" fake_bin="$root/fake-bin"
  local node_name="verify-tls-upstream-$$" tls_name="verify-tls-proxy-$$"
  local label node_ip node_ready status result result2 first_ms gap_ms tls_deadline root_cert
  local -a tls_args=()
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  if ! docker image inspect "$image_tls" >/dev/null 2>&1; then
    skip 'SKIP %s: no %s image (case_compose_stack builds it, or docker compose build tls-proxy)\n' "$name" "$image_tls"
    return 0
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    skip 'SKIP %s: no image %s for the node upstream (HOLOSMITH_TEST_IMAGE names another)\n' "$name" "$image"
    return 0
  fi
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to speak TLS, HTTP, WebSocket and SSE to Caddy\n' "$name"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$lib/data" "$lib/projects" "$fake_bin" || fail "$name/mkdir" "could not create $root"
  chmod 0755 "$root" "$lib" "$lib/data" "$lib/projects" "$fake_bin"
  cat >"$root/node-server.js" <<'NODE'
const http = require("http");
const crypto = require("crypto");
const server = http.createServer((req, res) => {
  if (req.url === "/echo" || req.url.startsWith("/echo?")) {
    const body = JSON.stringify({
      method: req.method,
      url: req.url,
      host: req.headers.host || "",
      origin: req.headers.origin || "",
    });
    res.writeHead(200, {
      "content-type": "application/json",
      "content-length": Buffer.byteLength(body),
    });
    res.end(body);
    return;
  }
  if (req.url === "/sse") {
    res.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
      "connection": "keep-alive",
    });
    res.write("data: first\n\n");
    setTimeout(() => {
      res.write("data: second\n\n");
      res.end();
    }, 2000);
    return;
  }
  res.writeHead(404, { "content-length": 0 });
  res.end();
});
server.on("upgrade", (req, socket) => {
  if (req.url !== "/ws") {
    socket.destroy();
    return;
  }
  const key = req.headers["sec-websocket-key"] || "";
  const accept = crypto
    .createHash("sha1")
    .update(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
    .digest("base64");
  socket.write(
    "HTTP/1.1 101 Switching Protocols\r\n" +
      "Upgrade: websocket\r\n" +
      "Connection: Upgrade\r\n" +
      "Sec-WebSocket-Accept: " + accept + "\r\n\r\n"
  );
});
server.listen(8080, "127.0.0.1", () => {
  console.log("tls upstream listening on 127.0.0.1:8080");
});
NODE
  chmod 0644 "$root/node-server.js"
  cat >"$fake_bin/ip" <<'SH'
#!/bin/sh
printf '7: tailscale0    inet %s/32 scope global tailscale0\\       valid_lft forever preferred_lft forever\n' "${HOLOSMITH_TEST_TAILNET_IP:?}"
SH
  chmod 0755 "$fake_bin/ip"
  printf 'control_origin = "https://holosmith.test:8080"\nallowed_hosts = ["holosmith.test"]\ndata_root = "/var/lib/holosmith/data"\nprojects_root = "/var/lib/holosmith/projects"\n' > "$config"
  chmod 0644 "$config"
  cat >"$root/tls-driver.py" <<'PY'
import base64, hashlib, json, socket, ssl, sys, time

node_ip, root_cert = sys.argv[1], sys.argv[2]
HOST = "holosmith.test"
SITE = "holosmith.test:8080"

def connect(deadline):
    last = None
    while time.monotonic() < deadline:
        try:
            context = ssl.create_default_context(cafile=root_cert)
            raw = socket.create_connection((node_ip, 8080), timeout=5)
            tls = context.wrap_socket(raw, server_hostname=HOST)
            tls.settimeout(10)
            return tls
        except Exception as error:
            last = error
            time.sleep(0.2)
    raise RuntimeError("TLS connection did not succeed: %r" % (last,))

def read_until_headers(sock):
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = sock.recv(4096)
        if not chunk:
            break
        data += chunk
    return data

def split_http(head, body):
    lines = head.decode("iso-8859-1").split("\r\n")
    headers = {}
    for line in lines[1:]:
        if ":" in line:
            name, value = line.split(":", 1)
            headers[name.strip().lower()] = value.strip()
    if headers.get("transfer-encoding", "").lower() == "chunked":
        decoded = b""
        remaining = body
        while remaining:
            if b"\r\n" not in remaining:
                break
            size_line, remaining = remaining.split(b"\r\n", 1)
            size = int(size_line.split(b";", 1)[0], 16)
            if size == 0:
                break
            decoded += remaining[:size]
            remaining = remaining[size + 2:]
        body = decoded
    return lines[0], headers, body

def request(payload):
    sock = connect(time.monotonic() + 30)
    try:
        sock.sendall(payload)
        data = read_until_headers(sock)
        head, _, rest = data.partition(b"\r\n\r\n")
        while True:
            chunk = sock.recv(4096)
            if not chunk:
                break
            rest += chunk
    finally:
        sock.close()
    return split_http(head, rest)

# Writing a file at root.crt already proves the symlink resolved, and this context verifies both the chain and the
# site hostname against it.
status, headers, body = request(
    ("GET /echo?probe=1 HTTP/1.1\r\nHost: %s\r\nOrigin: https://%s\r\nConnection: close\r\n\r\n" % (SITE, SITE)).encode()
)
payload = json.loads(body.decode())
print("tls_verify=ok")
print("echo_status=" + status)
print("echo_method=" + payload.get("method", ""))
print("echo_url=" + payload.get("url", ""))
print("echo_host=" + payload.get("host", ""))
print("echo_origin=" + payload.get("origin", ""))

key = "dGhlIHNhbXBsZSBub25jZQ=="
expected_accept = base64.b64encode(
    hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
).decode()
ws = connect(time.monotonic() + 30)
try:
    ws.sendall((
        "GET /ws HTTP/1.1\r\nHost: %s\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
        "Sec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % (SITE, key)
    ).encode())
    ws_data = read_until_headers(ws)
finally:
    ws.close()
ws_head = ws_data.split(b"\r\n\r\n", 1)[0]
ws_status, ws_headers, _ = split_http(ws_head, b"")
print("ws_status=" + ws_status)
print("ws_accept=" + ("ok" if ws_headers.get("sec-websocket-accept") == expected_accept else "bad:" + str(ws_headers.get("sec-websocket-accept"))))

sock = connect(time.monotonic() + 30)
start = time.monotonic()
try:
    sock.sendall(("GET /sse HTTP/1.1\r\nHost: %s\r\nConnection: close\r\n\r\n" % SITE).encode())
    buffer = b""
    first_at = None
    second_at = None
    sock.settimeout(15)
    while second_at is None:
        chunk = sock.recv(4096)
        if not chunk:
            break
        now = time.monotonic()
        buffer += chunk
        if first_at is None and b"data: first" in buffer:
            first_at = now
        if second_at is None and b"data: second" in buffer:
            second_at = now
finally:
    sock.close()
if first_at is None or second_at is None:
    raise RuntimeError("SSE events missing: %r" % (buffer[-200:],))
print("sse_first_ms=%d" % int((first_at - start) * 1000))
print("sse_gap_ms=%d" % int((second_at - first_at) * 1000))
PY
  label="$(gate_run_label)"
  [ -n "$label" ] || label="verify-run-$$"
  docker rm --force "$node_name" "$tls_name" >/dev/null 2>&1 || true
  docker run --detach --name "$node_name" --label "org.holosmith.gate.run=$label" \
    --user "$(id -u):$(id -g)" \
    --mount "type=bind,source=$root,target=/tls-test,readonly" \
    "$image" node /tls-test/node-server.js >"$root/node-run.log" 2>&1 ||
    fail "$name/node/run" "node upstream container did not start: $(tail -20 "$root/node-run.log")"
  aux_containers="${aux_containers:+$aux_containers }$node_name $tls_name"
  node_ip=""
  for _ in $(seq 1 100); do
    node_ip="$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}' "$node_name" 2>/dev/null | tr -d '\r' | awk '{print $1}')"
    [ -n "$node_ip" ] && break
    docker inspect "$node_name" >/dev/null 2>&1 || break
    sleep 0.1
  done
  [ -n "$node_ip" ] || fail "$name/node/ip" "could not read the node upstream container's IPv4 address: $(docker logs "$node_name" 2>&1 | tail -10 | tr '\n' ' ')"
  assertions=$((assertions + 1))
  # The upstream serves loopback:8080 in its own namespace, so the readiness probe runs there; the host reaches
  # it only through Caddy on the shared network namespace's IPv4 address.
  node_ready=0
  for _ in $(seq 1 200); do
    if docker exec "$node_name" node -e 'const s=require("net").connect(8080,"127.0.0.1",()=>{s.end();process.exit(0)});s.setTimeout(2000,()=>process.exit(1));s.on("error",()=>process.exit(1));' >/dev/null 2>&1; then
      node_ready=1
      break
    fi
    [ "$(docker inspect --format '{{.State.Running}}' "$node_name" 2>/dev/null | tr -d '\r')" = true ] || break
    sleep 0.1
  done
  [ "$node_ready" -eq 1 ] || fail "$name/node/ready" "the node upstream did not listen on 127.0.0.1:8080: $(docker logs "$node_name" 2>&1 | tail -10 | tr '\n' ' ')"
  assertions=$((assertions + 1))
  tls_args=(
    --detach --name "$tls_name" --label "org.holosmith.gate.run=$label"
    --network "container:$node_name"
    --user "$(id -u):$(id -g)"
    --cap-drop ALL
    --security-opt no-new-privileges:true
    --mount "type=bind,source=$lib,target=/var/lib/holosmith"
    --mount "type=bind,source=$config,target=/var/lib/holosmith/config.toml,readonly"
    --mount "type=bind,source=$fake_bin,target=/opt/fake-bin,readonly"
    -e "PATH=/opt/fake-bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
    -e "HOLOSMITH_TEST_TAILNET_IP=$node_ip"
    "$image_tls"
    --config /var/lib/holosmith/config.toml tls
  )
  docker run "${tls_args[@]}" >"$root/tls-run.log" 2>&1 ||
    fail "$name/tls/run" "tls-proxy container did not start: $(tail -20 "$root/tls-run.log")"
  tls_deadline=$((SECONDS + 30))
  while [ "$SECONDS" -lt "$tls_deadline" ]; do
    [ -s "$lib/data/tls/caddy/pki/authorities/local/root.crt" ] && break
    [ "$(docker inspect --format '{{.State.Running}}' "$tls_name" 2>/dev/null | tr -d '\r')" = true ] || break
    sleep 0.1
  done
  [ -s "$lib/data/tls/caddy/pki/authorities/local/root.crt" ] ||
    fail "$name/tls/state" "tls-proxy did not create its internal root certificate: $(docker logs "$tls_name" 2>&1 | tail -20 | tr '\n' ' ')"
  assertions=$((assertions + 1))
  root_cert="$lib/data/tls/root.crt"
  result="$root/tls-result.txt"
  python3 "$root/tls-driver.py" "$node_ip" "$root_cert" >"$result" 2>"$root/tls-driver.err" ||
    fail "$name/driver" "TLS driver failed: $(cat "$root/tls-driver.err")"
  check "$name/tls/verify" ok "$(sed -n 's/^tls_verify=//p' "$result")"
  check "$name/echo/status" "HTTP/1.1 200 OK" "$(sed -n 's/^echo_status=//p' "$result")"
  check "$name/echo/method" GET "$(sed -n 's/^echo_method=//p' "$result")"
  check "$name/echo/url" "/echo?probe=1" "$(sed -n 's/^echo_url=//p' "$result")"
  check "$name/echo/host" "holosmith.test:8080" "$(sed -n 's/^echo_host=//p' "$result")"
  check "$name/echo/origin" "https://holosmith.test:8080" "$(sed -n 's/^echo_origin=//p' "$result")"
  check "$name/ws/status" "HTTP/1.1 101 Switching Protocols" "$(sed -n 's/^ws_status=//p' "$result")"
  check "$name/ws/accept" ok "$(sed -n 's/^ws_accept=//p' "$result")"
  first_ms="$(sed -n 's/^sse_first_ms=//p' "$result")"
  gap_ms="$(sed -n 's/^sse_gap_ms=//p' "$result")"
  case "$first_ms" in
    ''|*[!0-9]*) fail "$name/sse/first" "the driver reported no SSE first-event time: $(cat "$result")" ;;
  esac
  [ "$first_ms" -lt 1500 ] || fail "$name/sse/first" "SSE first event took ${first_ms}ms (buffered, not streamed): $(cat "$result")"
  assertions=$((assertions + 1))
  case "$gap_ms" in
    ''|*[!0-9]*) fail "$name/sse/gap" "the driver reported no SSE gap: $(cat "$result")" ;;
  esac
  [ "$gap_ms" -ge 1500 ] || fail "$name/sse/gap" "SSE events arrived ${gap_ms}ms apart; the 2000ms server pause did not separate a streamed first chunk from the second: $(cat "$result")"
  assertions=$((assertions + 1))
  docker exec "$tls_name" cat /proc/net/tcp >"$root/proc-tcp" 2>"$root/proc.err" ||
    fail "$name/sockets" "could not read /proc/net/tcp in tls-proxy: $(cat "$root/proc.err")"
  docker exec "$tls_name" cat /proc/net/tcp6 >"$root/proc-tcp6" 2>/dev/null || : >"$root/proc-tcp6"
  docker exec "$tls_name" cat /proc/net/udp >"$root/proc-udp" 2>/dev/null || : >"$root/proc-udp"
  docker exec "$tls_name" cat /proc/net/udp6 >"$root/proc-udp6" 2>/dev/null || : >"$root/proc-udp6"
  python3 - "$node_ip" "$root/proc-tcp" "$root/proc-tcp6" "$root/proc-udp" "$root/proc-udp6" >"$root/sockets.txt" 2>"$root/sockets.err" <<'PY' ||
import ipaddress, socket, struct, sys
expected = sys.argv[1]

def v4(hexaddr):
    return socket.inet_ntoa(struct.pack("<I", int(hexaddr, 16)))

def v6(hexaddr):
    raw = bytes.fromhex(hexaddr)
    words = [raw[i:i+4][::-1] for i in range(0, 16, 4)]
    return str(ipaddress.IPv6Address(b"".join(words)))

def entries(path):
    try:
        with open(path) as handle:
            lines = handle.read().splitlines()
    except OSError:
        return []
    return [line.split() for line in lines[1:] if line.split()]

listeners = []
for fields in entries(sys.argv[2]):
    if fields[3] != "0A":
        continue
    addr_hex, port_hex = fields[1].split(":")
    if int(port_hex, 16) == 8080:
        listeners.append(v4(addr_hex))
if set(listeners) != {expected, "127.0.0.1"}:
    raise SystemExit("TCP/IPv4 listeners on 8080 are %r, expected only %s and 127.0.0.1" % (sorted(set(listeners)), expected))
for fields in entries(sys.argv[3]):
    if fields[3] == "0A":
        addr_hex, port_hex = fields[1].split(":")
        if int(port_hex, 16) == 8080:
            raise SystemExit("unexpected IPv6 TCP listener on 8080: %s" % v6(addr_hex))
for label, path in (("UDP/IPv4", sys.argv[4]), ("UDP/IPv6", sys.argv[5])):
    for fields in entries(path):
        addr_hex, port_hex = fields[1].split(":")
        if int(port_hex, 16) == 8080:
            raise SystemExit("unexpected %s socket on 8080: %s" % (label, addr_hex))
print("ok")
PY
    fail "$name/sockets" "listening sockets are not tailnet IPv4:8080 and loopback upstream:8080: $(cat "$root/sockets.err")"
  check "$name/sockets" ok "$(cat "$root/sockets.txt")"
  check "$name/mode/tls" 700 "$(stat -c '%a' "$lib/data/tls")"
  check "$name/mode/config" 700 "$(stat -c '%a' "$lib/data/tls/config")"
  check "$name/mode/caddy" 700 "$(stat -c '%a' "$lib/data/tls/caddy")"
  check "$name/mode/local" 700 "$(stat -c '%a' "$lib/data/tls/caddy/pki/authorities/local")"
  check "$name/mode/caddyfile" 600 "$(stat -c '%a' "$lib/data/tls/Caddyfile")"
  if [ -L "$root_cert" ]; then assertions=$((assertions + 1)); else fail "$name/root/symlink" "root.crt is not a symlink"; fi
  check "$name/root/link" 'caddy/pki/authorities/local/root.crt' "$(readlink "$root_cert")"
  check "$name/root/cert-mode" 600 "$(stat -c '%a' "$lib/data/tls/caddy/pki/authorities/local/root.crt")"
  check "$name/root/key-mode" 600 "$(stat -c '%a' "$lib/data/tls/caddy/pki/authorities/local/root.key")"
  cp "$lib/data/tls/caddy/pki/authorities/local/root.crt" "$root/root-before.crt" ||
    fail "$name/root/copy" "could not save the internal CA root bytes"
  cmp -s "$root_cert" "$root/root-before.crt" || fail "$name/root/bytes" "root.crt does not resolve to the exported CA bytes"
  assertions=$((assertions + 1))
  [ -s "$root/root-before.crt" ] || fail "$name/root/empty" "the internal CA root certificate is empty"
  assertions=$((assertions + 1))

  # Moving the whole data root and updating the config keeps the internal CA root and its trust: the symlink is
  # relative to the TLS directory, and Caddy reloads the moved PKI state.
  docker rm --force "$tls_name" >/dev/null 2>&1 || true
  mv "$lib/data" "$lib/data-moved" || fail "$name/move" "could not move $lib/data to $lib/data-moved"
  printf 'control_origin = "https://holosmith.test:8080"\nallowed_hosts = ["holosmith.test"]\ndata_root = "/var/lib/holosmith/data-moved"\nprojects_root = "/var/lib/holosmith/projects"\n' > "$config"
  chmod 0644 "$config"
  docker run "${tls_args[@]}" >"$root/tls-run2.log" 2>&1 ||
    fail "$name/tls/run-moved" "tls-proxy container did not start after moving the data root: $(tail -20 "$root/tls-run2.log")"
  result2="$root/tls-result-moved.txt"
  python3 "$root/tls-driver.py" "$node_ip" "$lib/data-moved/tls/root.crt" >"$result2" 2>"$root/tls-driver-moved.err" ||
    fail "$name/driver-moved" "TLS driver failed after moving the data root: $(cat "$root/tls-driver-moved.err") $(docker logs "$tls_name" 2>&1 | tail -10 | tr '\n' ' ')"
  check "$name/moved/tls-verify" ok "$(sed -n 's/^tls_verify=//p' "$result2")"
  check "$name/moved/echo-host" "holosmith.test:8080" "$(sed -n 's/^echo_host=//p' "$result2")"
  check "$name/moved/root-link" 'caddy/pki/authorities/local/root.crt' "$(readlink "$lib/data-moved/tls/root.crt")"
  cmp -s "$root/root-before.crt" "$lib/data-moved/tls/caddy/pki/authorities/local/root.crt" ||
    fail "$name/moved/root-bytes" "the internal CA root changed when the data root moved"
  assertions=$((assertions + 1))
  cmp -s "$root/root-before.crt" "$lib/data-moved/tls/root.crt" ||
    fail "$name/moved/root-link-bytes" "the moved root.crt symlink does not resolve to the same CA bytes"
  assertions=$((assertions + 1))
  docker rm --force "$tls_name" "$node_name" >/dev/null 2>&1 || true
  aux_containers=""
  rm -rf "$root"
}

# case_schema_mismatch: the database is created from one schema and a recorded version that differs is refused
# before any write (ADR-0202). A fresh database carries the current tables; both an older and a newer recorded version
# refuse the controller with the same sentence naming the database, the recorded and current versions and the data
# directory, leave the database untouched, and `doctor --quick` reports the same sentence as its `database: fail:`.
case_schema_mismatch() {
  local name=case_schema_mismatch root="$repo_root/target/verify-schema-mismatch-$$"
  local config="$root/config.toml" data="$root/data" db="$root/data/app.db"
  local controller="${artifact%/*}/holosmith-controller" status json line expected recorded
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to seed a mismatched schema_version (Rust schema tests cover the verdict)\n' "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/projects"
  json="$("$artifact" version --json)" || fail "$name/version" "version --json failed"
  schema_version="$(sed -n 's/.*"schema_version":\([0-9][0-9]*\).*/\1/p' <<<"$json")"
  check "$name/schema" 12 "$schema_version"
  printf 'owner = "%s"\nbackend = "stub"\ndata_root = "%s"\nprojects_root = "%s"\ncontrol_listen = "127.0.0.1:0"\nmin_free_gb = 1\n' \
    "$owner" "$data" "$root/projects" >"$config"
  chmod 0644 "$config"
  # Fresh boot creates the database and records the current schema; then stop it.
  local boot_out="$root/fresh.out" boot_err="$root/fresh.err"
  : >"$boot_out"
  : >"$boot_err"
  "$controller" --config "$config" --port 0 --data-dir "$data" --admin-dir "$root/admin" >"$boot_out" 2>"$boot_err" &
  controller_pid=$!
  wait_for_banner "$controller_pid" "$boot_err" "$name/fresh" "$controller"
  stop_controller
  [ -f "$db" ] || fail "$name/db" "the fresh controller boot created no $db"
  python3 - "$db" <<'SQL' || fail "$name/tables" "the fresh database lacks the current tables"
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
tables = {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
for want in ("events", "schema_version", "sessions", "terminal_chunks"):
    assert want in tables, f"missing table {want}"
for removed in ("hosts", "push_subscriptions"):
    assert removed not in tables, f"removed table {removed} is present"
rows = db.execute("SELECT version FROM schema_version").fetchall()
assert rows == [(12,)], f"schema_version rows: {rows}"
SQL
  assertions=$((assertions + 1))
  for arm in older newer; do
    if [ "$arm" = older ]; then recorded=$((schema_version - 1)); else recorded=$((schema_version + 1)); fi
    python3 - "$db" "$recorded" <<'SQL' || fail "$name/$arm/seed" "could not seed schema_version $recorded"
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("DELETE FROM schema_version")
db.execute("INSERT INTO schema_version (version, applied_at) VALUES (?, 0)", (int(sys.argv[2]),))
db.commit()
SQL
    status=0
    "$controller" --config "$config" --port 0 --data-dir "$data" --admin-dir "$root/admin" \
      >"$root/$arm.out" 2>"$root/$arm.err" || status=$?
    check "$name/$arm/exit" 1 "$status"
    if grep -q '^control_listen ' "$root/$arm.err"; then
      fail "$name/$arm/banner" "a mismatched database still printed a listener banner: $(cat "$root/$arm.err")"
    fi
    assertions=$((assertions + 1))
    line="$(cat "$root/$arm.err")"
    case "$line" in
      *"the database at $db records schema $recorded, and this build uses schema $schema_version: this build does not migrate old databases — delete and recreate the data directory $data"*) ;;
      *) fail "$name/$arm/sentence" "the refusal did not carry the mismatch sentence: $line" ;;
    esac
    assertions=$((assertions + 1))
    # The database survives unchanged and is never deleted or rewritten automatically.
    python3 - "$db" "$recorded" <<'SQL' || fail "$name/$arm/untouched" "the refused start changed the database"
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
rows = db.execute("SELECT version FROM schema_version").fetchall()
assert rows == [(int(sys.argv[2]),)], f"schema_version changed to {rows}"
SQL
    assertions=$((assertions + 1))
    # Doctor reports the identical sentence as its database failure.
    status=0
    "$artifact" doctor --quick --config "$config" >"$root/$arm.doctor" 2>&1 || status=$?
    check "$name/$arm/doctor/exit" 1 "$status"
    grep -qF "database: fail: the database at $db records schema $recorded, and this build uses schema $schema_version: this build does not migrate old databases — delete and recreate the data directory $data" \
      "$root/$arm.doctor" ||
      fail "$name/$arm/doctor/sentence" "doctor did not print the same refusal: $(cat "$root/$arm.doctor")"
    check "$name/$arm/doctor/lines" 1 "$(grep -c '^database: ' "$root/$arm.doctor" || true)"
  done
  rm -rf "$root"
  start_controller
}

# the session screen is a path, not a route. `/sessions/<id>` is not a file the app ships,
# so the fallback answers the app shell (ADR-0007) — byte-for-byte the page `case_app_shell` reads,
# which is what makes a reload of one session's screen work with no router installed.
case_session_screen() {
  local name=case_session_screen response
  fetch "$name" GET "/sessions/$created_id" "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /sessions/$created_id did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  [ -f web/dist/index.html ] ||
    fail "$name/index_html" "web/dist/index.html is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/$name.body" web/dist/index.html ||
    fail "$name/index_html" "the screen path is not this tree's web/dist/index.html"
  assertions=$((assertions + 1))
}

# wait_for_idle <label>: poll `created_id`'s row until it says idle, bounded and counted once.
wait_for_idle() {
  wait_for_idle_id "$1" "$created_id"
}

# DOCKER_CREATE_WAIT: how long a polling wait for a Docker create gets, in whole seconds of wall time.
#
# The broker bounds the base build at 2400s and a project build at 3600s. Its machine lock wait is
# `LOCK_WAIT = 2400 + 3600 + 60 = 6060s`, and after taking that lock the same call can still run both builds (a
# further 6000s), so the broker's worst-case create is 12060s; the controller's create request timeout is
# `BUILD_TIMEOUT = 3600s`, which ends the create well before that. 6300s is the gate's polling bound: longer than
# both the controller's 3600s timeout and the broker's 6060s lock wait, and not the broker's 12060s worst case. A
# count of 900 fetches was about 108 seconds on a quiet machine and less than one cold base rebuild in a Sysbox
# session through the pinned proxy, so a create that finished was reported as a hang. The clock is `SECONDS` for
# `BANNER_WAIT`'s reason: a count of fetches is the machine's own latency times the count.
DOCKER_CREATE_WAIT=6300

# wait_for_idle_docker <label> <id>: the same question with a Docker create's patience.
#
# Longer than `wait_for_idle_id`'s ten seconds because a Docker create runs four steps, may build images, and ends
# with the terminal's first bytes. Top-level rather than nested inside its one caller, so the name exists on a
# machine where that case SKIPs at its guard.
wait_for_idle_docker() {
  local label="$1" id="$2" body="" deadline=$((SECONDS + DOCKER_CREATE_WAIT))
  while [ "$SECONDS" -lt "$deadline" ]; do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/$label.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF '"status":"idle"' ||
    fail "$label/status" "the session did not reach idle: $body"
  assertions=$((assertions + 1))
}

# wait_for_create_settled <label> <id>: poll one session's row until its provisioning is over — `idle`, or the `error` a
# step that failed ends in — bounded and counted once.
#
# A create is answered before its steps run, so a build's outcome is a row and never a status: the body it lands on,
# left in `$WORK/responses/<label>.body` by `fetch` like every other wait's, is the one the caller reads next.
wait_for_create_settled() {
  local label="$1" id="$2" body="" deadline=$((SECONDS + DOCKER_CREATE_WAIT))
  while [ "$SECONDS" -lt "$deadline" ]; do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/$label.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  case "$body" in
    *'"status":"idle"'* | *'"status":"error"'*) ;;
    *) fail "$label/status" "the create neither settled idle nor failed: $body" ;;
  esac
  assertions=$((assertions + 1))
}

# wait_for_failed_id <label> <id>: the same wait for a create that **must** have failed, which is what a stand-in's
# build leaves. Its own function because the assertion is different: a create that settled `idle` under a build the
# stand-in refused is a stand-in that measured nothing.
wait_for_failed_id() {
  local label="$1" id="$2" body="" deadline=$((SECONDS + DOCKER_CREATE_WAIT))
  while [ "$SECONDS" -lt "$deadline" ]; do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/$label.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "$label/status" "the session did not end error: $body"
  assertions=$((assertions + 1))
}

# create_failed_ending <assertion> <body>: the ending one failed create earns, from the row it left.
#
# **One fact, one spelling, both halves of the case.** A create's image build is behind a request answered `202`, so its
# classification has no exit status to travel on: it is the row's `status_fetch` beside the sentence, and this is what
# turns that into the ending a case can act on. A build that named a pinned download did not answer is a **host fact**
# — nothing about the tree was judged — so the run ends 4 through `unreachable`, the marker `run_build` already prints
# for a verb's build; one that named none is the tree's, and the case fails about it. A row that says neither is a row
# that lost the failure, which is a defect of its own.
create_failed_ending() {
  local assertion="$1" body="$2" reason
  # The reason travels into the marker as the detail. Two sed expressions and not one: a row's reason quotes the
  # failing instruction, so its JSON carries `\"` inside the string — the first pass turns those into single quotes so
  # the second one can run to the end of the value, which is where the host and what it serves are named. The bound is
  # the brevity `run_build` gets from `tail -2`: the whole reason is the row's, and the tail of it is a log's path.
  reason="$(printf '%s\n' "$body" | sed 's/\\"/'"'"'/g' | sed -n 's/.*"status_reason":"\([^"]*\)".*/\1/p')"
  reason="${reason:0:480}"
  case "$body" in
    *'"status_fetch":null'*)
      fail "$assertion" \
        "the create's image build did not finish and nothing classified it as a pinned fetch that did not answer: $reason"
      ;;
    *'"status_fetch":'*)
      unreachable "$assertion" "$reason"
      ;;
    *)
      fail "$assertion" "the row names neither a reason nor a class for the build that failed: $body"
      ;;
  esac
}

# wait_for_idle_id <label> <id>: the same for any session, which the eviction case needs because
# it makes its own pair rather than using `created_id`. A case that needs a session idle before it
# acts cannot use a stream needle: every turn's settle carries the same payload, and the replay would
# answer with an earlier turn's.
wait_for_idle_id() {
  local label="$1" id="$2" body
  for _ in $(seq 1 100); do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/$label.body")"
    case "$body" in
      *'"status":"idle"'*)
        assertions=$((assertions + 1))
        return 0
        ;;
    esac
    sleep 0.1
  done
  fail "$label/status" "the session never reached idle: $body"
}

# a resume with nothing to bring back is `409 session_idle`. The happy path cannot be driven
# from this harness: nothing in the API produces `stopped` yet — the policies that do belong to later changes — so `tests/resume.rs` proves the round trip against a row the table stopped.
case_resume_on_an_idle_session() {
  local name=case_resume_on_an_idle_session response
  fetch "$name" POST "/api/sessions/$created_id/resume" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "POST an idle session's resume did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 409
  expect_header "$name" "$response" content-type "application/json"
  expect_code "$name" "$response" session_idle
}

# a resume for a session the table does not hold is ADR-0008's 404 `not_found`.
case_resume_unknown_session() {
  local name=case_resume_unknown_session response
  fetch "$name" POST "/api/sessions/0000000000000000/resume" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "POST an unknown session's resume did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_header "$name" "$response" content-type "application/json"
  expect_code "$name" "$response" not_found
}

# wait_for_gone <label> <id>: poll one session's row until it answers `404 not_found`, bounded.
#
# The removal is a background task's, so the 202 is not the proof that it happened: the row
# is. Counted once, like every other wait here, so a passing case adds one assertion rather than one
# per poll.
wait_for_gone() {
  local label="$1" id="$2" response
  for _ in $(seq 1 100); do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    response="$(answer "$label")"
    if printf '%s\n' "$response" | sed -n '1s/^HTTP\/1\.[01] 404.*/found/p' | grep -q found; then
      assertions=$((assertions + 1))
      return 0
    fi
    sleep 0.1
  done
  fail "$label/status" "the session was never removed: $response"
}

# wait_for_reason_id <label> <id> <reason>: poll one session's row until it is `idle` *and* carries
# that reason, bounded and counted once.
#
# The writer commits every 25 ms, so "the row answered" and "the log can be read" are different
# moments; this waits on the pair the case goes on to assert, so a passing case cannot have read a
# body it did not mean. The reason is a word, not a sentence: no test pins a message (`http/error.rs`).
wait_for_reason_id() {
  local label="$1" id="$2" reason="$3" body
  for _ in $(seq 1 100); do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/$label.body")"
    if printf '%s\n' "$body" | grep -q '"status":"idle"' &&
      printf '%s\n' "$body" | grep -q "\"status_reason\":\"$reason\""; then
      assertions=$((assertions + 1))
      return 0
    fi
    sleep 0.1
  done
  fail "$label/reason" "the session never reached idle with reason $reason: $body"
}

# wait_for_stopped_id <label> <id>: poll one session's row until it says stopped, bounded and counted
# once. The idle stop is a timer's, not a request's, so its budget is the config's bound plus
# one tick rather than a fraction of a second: 100 seconds for the gate's one-minute `idle_stop_min`.
wait_for_stopped_id() {
  local label="$1" id="$2" body
  for _ in $(seq 1 100); do
    fetch "$label" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/$label.body")"
    case "$body" in
      *'"status":"stopped"'*)
        assertions=$((assertions + 1))
        return 0
        ;;
    esac
    sleep 1
  done
  fail "$label/status" "the session never reached stopped: $body"
}

# remove_session <label> <id>: delete a session and wait for its row to be gone, so a case
# that made one of its own leaves the machine as it found it. There is no flag: a delete is never refused.
remove_session() {
  local label="$1" id="$2" response path
  path="/api/sessions/$id"
  fetch "$label" DELETE "$path" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$label/no_answer" "DELETE $path did not answer"
  response="$(answer "$label")"
  expect_status "$label" "$response" 202
  wait_for_gone "${label}_gone" "$id"
}

# the delete flow's happy path, against the stub backend whose snapshot and delete both
# succeed. The 202 promises a `deleting` row and the removal happens off the request, so the proof is
# two answers: the 202 itself, and the 404 that follows it. This case runs last among the cases that
# name `created_id`, because it is the one that removes it.
case_delete_session() {
  local name=case_delete_session response body
  fetch "$name" DELETE "/api/sessions/$created_id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "DELETE /api/sessions/$created_id did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 202
  expect_header "$name" "$response" content-type "application/json"
  body="$(cat "$WORK/responses/$name.body")"
  case "$body" in
    *'"status":"deleting"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/status" "the answer is not the deleting row a 202 promises: $body"
      ;;
  esac

  wait_for_gone "${name}_gone" "$created_id"

  # Nothing a client can read names the session any more: not one row, and not the list.
  fetch "$name" GET /api/sessions "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /api/sessions did not answer"
  expect_status "$name" "$(answer "$name")" 200
  body="$(cat "$WORK/responses/$name.body")"
  case "$body" in
    *"$created_id"*)
      fail "$name/listed" "the removed session is still listed: $body"
      ;;
    *'"sessions":[]'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/listed" "the list is not the empty collection: $body"
      ;;
  esac
}

# the delete's own answer, and the page that asks for it. Two facts are worth asserting on every machine and
# neither needs a repository: the 202 is the row and **carries no keep-rule's answer** (a delete keeps only its
# record, ADR-0182), and the page the artifact embeds carries the affordance and the two dialogs' words — the
# commits' title and button, and the sentence that says the record and nothing else is kept. What the delete removes
# against a real repository is `case_delete_takes_everything` (daemon and image) and `tests/delete.rs` (no daemon).
#
# It makes its own session, because `case_delete_session` removed the shared one, and it removes it again:
# `case_idle_stop` (next) assumes an empty table and the cap is one. The name is the question it asks rather than the
# answer: what a delete keeps is the session's record, and what this case asserts is that the 202 carries no
# keep-rule's answer and that the page asks both of its questions.
case_delete_keeps() {
  local name=case_delete_keeps body id response needle
  fetch_body "${name}_created" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-keeps-1" ||
    fail "${name}_created/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_created")"
  expect_status "${name}_created" "$response" 202
  body="$(cat "$WORK/responses/${name}_created.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_created/id" "the response names no id: $body"
  wait_for_idle_id "${name}_created" "$id"

  fetch "${name}_deleted" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_deleted/no_answer" "DELETE /api/sessions/$id did not answer"
  response="$(answer "${name}_deleted")"
  expect_status "${name}_deleted" "$response" 202
  expect_header "${name}_deleted" "$response" content-type "application/json"
  body="$(cat "$WORK/responses/${name}_deleted.body")"
  case "$body" in
    *'"kept"'*) fail "${name}/kept" "the 202 still carries a keep-rule's answer: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  wait_for_gone "${name}_gone" "$id"

  # The page in bytes. `case_app_shell` proves the served page is `web/dist`; these are the two dialogs' words and
  # the sentence the row keeps afterwards: the affordance, the cancel button, the second dialog's title and button,
  # the notice that says only the record was kept, and the first sentence's promise that the worktree goes.
  for needle in "Delete session" "Keep session" "Delete this session's commits?" "Delete commits too" \
    "only the session's record was kept" "along with any uncommitted work in it"; do
    grep -qF -- "$needle" web/dist/assets/*.js ||
      fail "${name}/page" "the shipped page does not carry \"$needle\" in web/dist/assets/*.js"
    assertions=$((assertions + 1))
  done
}

# the stopped-session expiry. A session stopped longer than `stopped_ttl_days` is removed by the
# artifact's own daily job, through the delete flow — so this case measures the *removal* and, because an expiry is a
# delete (ADR-0182), what that removal takes: the branch with the agent's commit on it, the WIP ref a previous release
# left, the worktree and the session directory. What it leaves is the session's record under the archive, exactly as
# a manual delete's does.
#
# It boots its own server over a real repository and the daemon, for `case_disk_quota`'s reason: the worktree
# and the branch have to be real for "using the delete flow" to mean anything, and a stub session has neither.
# The staleness is written, not waited for — `stopped_at` into the past with `python3`'s `sqlite3` — because a
# seven-day wall clock is not something a gate can run, and the column *is* the clock. That is also how the
# second half is possible: an `error` row with a stale `stopped_at` is a row no writer of this build can make,
# so only the candidate query's `status = 'stopped'` predicate can keep it — the isolation `tests/expiry.rs`
# cannot construct.
#
# **The rule is measured here with no daemon at all, and that arm is the case's** (ADR-0188). What the case is about
# is that an expiry *is* a delete: the row, the branch, the WIP ref, the worktree directory, the session directory and
# the archive's record. Every one of those is the host's — git and files — and the container and the network are
# records in the gate's stand-in, planted for the row so the teardown is measured to have **asked** the daemon for
# them by name. What only a daemon can add is the live session the row used to be, which is the real arm's.
case_stopped_expiry() {
  local name=case_stopped_expiry
  local image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-expiry-$$"
  local repo="$root/projects/holosmith"
  local data="$root/data"
  local database="$root/data/app.db"
  local bin="$root/bin" state="$root/docker" sock="$WORK/docker-expiry.sock"
  local response body id other head branch ref wt stale needle record saved_path
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker pre-flight and backdate the row (tests/expiry.rs covers the policy)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$sock" || return 0
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet -b main . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"
  socket_pid="$(fake_docker_ping "$sock")"
  for _ in $(seq 1 100); do
    [ -S "$sock" ] && break
    sleep 0.05
  done
  [ -S "$sock" ] || fail "$name/socket" "the fake daemon socket never appeared"
  fake_docker_bookkeeping "$bin" "$state"
  fake_docker_image "$state" "$image"
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$sock" "$image" >"$WORK/config-expiry.toml"
  saved_path="$PATH"
  export PATH="$bin:$PATH" HS_FAKE_DOCKER="$state"
  start_controller "$WORK/config-expiry.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-expiry-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wt="$root/projects/.worktrees/$id"
  branch="agent/$id"
  ref="refs/holosmith/wip/$id"
  # The row ends `error`: the stand-in runs no container, so the container step is where a create under it stops. The
  # row is what this case needs and the *worktree* is what the expiry takes, so the work the provisioner's undo took
  # back is put where a live session's would be (ADR-0029 is the undo, ADR-0188 the instrument).
  wait_for_failed_id "${name}_create" "$id"
  git -C "$repo" worktree add --quiet -b "$branch" "$wt" HEAD ||
    fail "${name}/worktree" "could not make the worktree $wt"

  # The agent's work, simulated — this case is about what the *expiry* takes, not about what an agent writes:
  # one commit on the branch (ahead of its base and in no target, so a manual delete would ask the second question)
  # and one uncommitted change, and the WIP ref a previous release's snapshot would have left.
  printf 'committed\n' >"$wt/work.txt" || fail "${name}/commit" "could not write in the worktree"
  git -C "$wt" -c user.name=verify -c user.email=verify@example add work.txt ||
    fail "${name}/commit" "git add did not work in the worktree"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet \
    -m "the agent's commit" || fail "${name}/commit" "git commit did not work in the worktree"
  head="$(git -C "$wt" rev-parse HEAD)"
  printf 'uncommitted\n' >"$wt/notes.txt"
  git -C "$repo" update-ref "$ref" "$head" || fail "${name}/ref" "could not write the WIP ref"
  # The two names the teardown has to ask the daemon for, and the record a delete keeps: `session.log` is written here
  # for `case_delete_takes_everything`'s reason — the launch line a real container writes is the real arm's.
  fake_docker_container "$state" "$(session_container_name "$id")" >/dev/null
  fake_docker_network "$state" "$(session_network_name "$id")"
  printf 'launch: holosmith pty --protocol 1 -- pi --continue\nexit 0\n' \
    >"$data/sessions/$id/session.log" || fail "${name}/log" "could not write the session's log"

  # A second session, which the case then writes into a shape no writer of this build produces: `error` with a
  # stale `stopped_at`. Item 15 says an `error` session is never auto-deleted, and the candidate query's status
  # predicate is the only thing standing between this row and the job.
  fetch_body "${name}_other" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-expiry-2" ||
    fail "${name}_other/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_other" "$(answer "${name}_other")" 202
  body="$(cat "$WORK/responses/${name}_other.body")"
  other="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$other" ] || fail "${name}_other/id" "the response names no id: $body"
  # Eight days ago on the default seven-day window: past it. The restart is the story's own demo — the job's
  # first pass is immediate at boot, which is what makes a daily policy observable in a gate.
  stale=$(( $(date +%s) - 8 * 86400 ))
  python3 - "$database" "$id" "$other" "$stale" <<'PY'
import sqlite3, sys
connection = sqlite3.connect(sys.argv[1])
connection.execute(
    "UPDATE sessions SET status = 'stopped', status_reason = NULL, stopped_at = ? WHERE id = ?",
    (int(sys.argv[4]), sys.argv[2]))
# A row the build cannot write: `error` with a stop clock. Only the candidate query's status predicate can
# keep this out of the job's hands.
connection.execute(
    "UPDATE sessions SET status = 'error', status_reason = 'provisioning_failed', stopped_at = ? WHERE id = ?",
    (int(sys.argv[4]), sys.argv[3]))
connection.commit()
connection.close()
PY
  stop_controller
  start_controller "$WORK/config-expiry.toml" "$data"

  # 1. The removal, and that it is the *delete flow's*: the row is gone from the API and from the table.
  wait_for_gone "${name}_gone" "$id"
  fetch "${name}_list" GET /api/sessions "Host: 127.0.0.1" ||
    fail "${name}_list/no_answer" "GET /api/sessions did not answer"
  body="$(cat "$WORK/responses/${name}_list.body")"
  case "$body" in
    *"\"id\":\"$id\"") fail "${name}/listed" "the expired session is still on the list: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  # The machine's window rides the list's answer (item 15's "days remaining" needs the number, not the row).
  printf '%s\n' "$body" | grep -qF '"stopped_ttl_days":7' ||
    fail "${name}/ttl" "the list does not carry the machine's retention window: $body"
  assertions=$((assertions + 1))

  # 2. What the delete flow took: the branch with the agent's commit on it, and the WIP ref. An expiry is a delete
  #    (ADR-0182), and a delete keeps nothing a repository holds.
  if git -C "$repo" rev-parse --verify --quiet "refs/heads/$branch" >/dev/null; then
    fail "${name}/branch" "the expired session's branch survived it: $branch at $head"
  fi
  assertions=$((assertions + 1))
  if git -C "$repo" rev-parse --verify --quiet "$ref" >/dev/null; then
    fail "${name}/ref" "the expired session's WIP ref survived it"
  fi
  assertions=$((assertions + 1))
  # ...and what it kept is the record, under the archive, exactly as a manual delete's is.
  record="$(find "$data/archive/holosmith" -mindepth 1 -maxdepth 1 -type d -name "*-$id" 2>/dev/null | head -n 1)"
  [ -n "$record" ] || fail "${name}/archive" "the expiry archived no record for the session"
  [ -f "$record/session.log" ] || fail "${name}/log" "the record holds no session.log: $record"
  assertions=$((assertions + 1))

  # 3. What it left behind: nothing. The worktree, the session's directory and the two names the delete flow asked the
  #    daemon for — the container and the network — are all gone. The names are the **calls**, which is the half a
  #    bookkeeping daemon can be held to: `backend.delete` is the only thing that removes a session's network, so the
  #    flow's own teardown is what is measured.
  [ ! -e "$wt" ] || fail "${name}/worktree" "the worktree is still there: $wt"
  assertions=$((assertions + 1))
  [ ! -e "$data/sessions/$id" ] || fail "${name}/session_dir" "the session directory is still there"
  assertions=$((assertions + 1))
  fake_docker_asked "$state" "rm --force $(session_container_name "$id")" ||
    fail "${name}/container/asked" "the flow asked the daemon for no container: $(cat "$state/argv.log")"
  assertions=$((assertions + 1))
  if [ -f "$state/containers/$(session_container_name "$id")" ]; then
    fail "${name}/container" "the session's container outlived the expiry"
  fi
  assertions=$((assertions + 1))
  fake_docker_asked "$state" "network rm $(session_network_name "$id")" ||
    fail "${name}/network/asked" "the flow asked the daemon for no network: $(cat "$state/argv.log")"
  assertions=$((assertions + 1))
  if [ -f "$state/networks/$(session_network_name "$id")" ]; then
    fail "${name}/network" "the session's network outlived the expiry"
  fi
  assertions=$((assertions + 1))

  # ...and the job's own line, which is the only trace a removal leaves once the row is gone (`case_disk_quota`
  # asserts its policy's line the same way). A daily policy that fails silently is the failure mode the story's
  # "skip and retry" wording is about, so the line is part of the contract.
  grep -q 'holosmith::expiry' "$controller_err" ||
    fail "${name}/log" "the job logged nothing about the pass: $(tail -5 "$controller_err")"
  assertions=$((assertions + 1))

  # 4. An `error` row is never auto-deleted, however stale its clock.
  fetch "${name}_error" GET "/api/sessions/$other" "Host: 127.0.0.1" ||
    fail "${name}_error/no_answer" "GET /api/sessions/$other did not answer"
  response="$(answer "${name}_error")"
  expect_status "${name}_error" "$response" 200
  body="$(cat "$WORK/responses/${name}_error.body")"
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "${name}/error_row" "the error row was not left as it was: $body"
  assertions=$((assertions + 1))

  # The machine as it was found: this case's row, its records and its scratch root go, and the shared boot comes back
  # (`case_disk_quota`'s idiom — a case that stopped it and left `controller_pid` empty fails the *next* `stop_controller`).
  remove_session "${name}_cleanup" "$other" force
  docker_session_id=""
  export PATH="$saved_path"
  unset HS_FAKE_DOCKER
  stop_controller
  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
  rm -rf "$root"
  start_controller

  # The real arm: the same expiry over sessions that reached `idle`, where the container and the network the flow
  # removes are the daemon's own and a `--rm` run's exit is what a stopped server leaves behind.
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1 &&
    docker image inspect "$image" >/dev/null 2>&1; then
    stopped_expiry_on_a_daemon "$name" "$image"
  else
    printf 'note %s: no Docker daemon with %s answers, so the expiry of a *live* session was not measured (the row, the branch, the ref, the worktree, the record and the calls were)\n' \
      "$name" "$image"
  fi
}

# The real arm: the same removal over sessions that were provisioned for real, which is where the container and the
# network are the daemon's to remove and a session's `--rm` run leaves a container behind that the flow has to take.
stopped_expiry_on_a_daemon() {
  local name="$1" image="$2"
  local root="$repo_root/target/verify-expiry-$$"
  local repo="$root/projects/holosmith"
  local data="$root/data"
  local database="$root/data/app.db"
  local response body id other head branch ref wt stale needle record
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet -b main . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$image" >"$WORK/config-expiry.toml"
  start_controller "$WORK/config-expiry.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-expiry-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wt="$root/projects/.worktrees/$id"
  branch="agent/$id"
  ref="refs/holosmith/wip/$id"
  wait_for_idle_docker "${name}_create" "$id"

  # The agent's work, simulated — this case is about what the *expiry* takes, not about what an agent writes:
  # one commit on the branch (ahead of its base and in no target, so a manual delete would ask the second question)
  # and one uncommitted change, and the WIP ref a previous release's snapshot would have left.
  printf 'committed\n' >"$wt/work.txt" || fail "${name}/commit" "could not write in the worktree"
  git -C "$wt" -c user.name=verify -c user.email=verify@example add work.txt ||
    fail "${name}/commit" "git add did not work in the worktree"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet \
    -m "the agent's commit" || fail "${name}/commit" "git commit did not work in the worktree"
  head="$(git -C "$wt" rev-parse HEAD)"
  printf 'uncommitted\n' >"$wt/notes.txt"
  git -C "$repo" update-ref "$ref" "$head" || fail "${name}/ref" "could not write the WIP ref"

  # A second session, which the case then writes into a shape no writer of this build produces: `error` with a
  # stale `stopped_at`. Item 15 says an `error` session is never auto-deleted, and the candidate query's status
  # predicate is the only thing standing between this row and the job.
  fetch_body "${name}_other" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-expiry-2" ||
    fail "${name}_other/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_other" "$(answer "${name}_other")" 202
  body="$(cat "$WORK/responses/${name}_other.body")"
  other="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$other" ] || fail "${name}_other/id" "the response names no id: $body"
  wait_for_idle_docker "${name}_other" "$other"

  # Eight days ago on the default seven-day window: past it. The restart is the story's own demo — the job's
  # first pass is immediate at boot, which is what makes a daily policy observable in a gate.
  stale=$(( $(date +%s) - 8 * 86400 ))
  python3 - "$database" "$id" "$other" "$stale" <<'PY'
import sqlite3, sys
connection = sqlite3.connect(sys.argv[1])
connection.execute(
    "UPDATE sessions SET status = 'stopped', status_reason = NULL, stopped_at = ? WHERE id = ?",
    (int(sys.argv[4]), sys.argv[2]))
# A row the build cannot write: `error` with a stop clock. Only the candidate query's status predicate can
# keep this out of the job's hands.
connection.execute(
    "UPDATE sessions SET status = 'error', status_reason = 'provisioning_failed', stopped_at = ? WHERE id = ?",
    (int(sys.argv[4]), sys.argv[3]))
connection.commit()
connection.close()
PY
  stop_controller
  start_controller "$WORK/config-expiry.toml" "$data"

  # 1. The removal, and that it is the *delete flow's*: the row is gone from the API and from the table.
  wait_for_gone "${name}_gone" "$id"
  fetch "${name}_list" GET /api/sessions "Host: 127.0.0.1" ||
    fail "${name}_list/no_answer" "GET /api/sessions did not answer"
  body="$(cat "$WORK/responses/${name}_list.body")"
  case "$body" in
    *"\"id\":\"$id\"") fail "${name}/listed" "the expired session is still on the list: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  # The machine's window rides the list's answer (item 15's "days remaining" needs the number, not the row).
  printf '%s\n' "$body" | grep -qF '"stopped_ttl_days":7' ||
    fail "${name}/ttl" "the list does not carry the machine's retention window: $body"
  assertions=$((assertions + 1))

  # 2. What the delete flow took: the branch with the agent's commit on it, and the WIP ref. An expiry is a delete
  #    (ADR-0182), and a delete keeps nothing a repository holds.
  if git -C "$repo" rev-parse --verify --quiet "refs/heads/$branch" >/dev/null; then
    fail "${name}/branch" "the expired session's branch survived it: $branch at $head"
  fi
  assertions=$((assertions + 1))
  if git -C "$repo" rev-parse --verify --quiet "$ref" >/dev/null; then
    fail "${name}/ref" "the expired session's WIP ref survived it"
  fi
  assertions=$((assertions + 1))
  # ...and what it kept is the record, under the archive, exactly as a manual delete's is.
  record="$(find "$data/archive/holosmith" -mindepth 1 -maxdepth 1 -type d -name "*-$id" 2>/dev/null | head -n 1)"
  [ -n "$record" ] || fail "${name}/archive" "the expiry archived no record for the session"
  [ -f "$record/session.log" ] || fail "${name}/log" "the record holds no session.log: $record"
  assertions=$((assertions + 1))

  # 3. What it left behind: nothing. The worktree, the session's directory, the container and the network are all
  #    gone. Which of them the delete flow took and which a `--rm` run took when the server it was attached to was
  #    stopped is deliberately not asserted — this is the acceptance's claim ("its container and network gone"),
  #    and it is an outcome. The network is the one only `backend.delete` removes, so the flow's teardown is
  #    measured there.
  [ ! -e "$wt" ] || fail "${name}/worktree" "the worktree is still there: $wt"
  assertions=$((assertions + 1))
  [ ! -e "$data/sessions/$id" ] || fail "${name}/session_dir" "the session directory is still there"
  assertions=$((assertions + 1))
  if docker inspect "$(session_container_name "$id")" >/dev/null 2>&1; then
    fail "${name}/container" "the session's container is still there: $(session_container_name "$id")"
  fi
  assertions=$((assertions + 1))
  if docker network inspect "$(session_network_name "$id")" >/dev/null 2>&1; then
    fail "${name}/network" "the session's network is still there: $(session_network_name "$id")"
  fi
  assertions=$((assertions + 1))

  # ...and the job's own line, which is the only trace a removal leaves once the row is gone (`case_disk_quota`
  # asserts its policy's line the same way). A daily policy that fails silently is the failure mode the story's
  # "skip and retry" wording is about, so the line is part of the contract.
  grep -q 'holosmith::expiry' "$controller_err" ||
    fail "${name}/log" "the job logged nothing about the pass: $(tail -5 "$controller_err")"
  assertions=$((assertions + 1))

  # 4. An `error` row is never auto-deleted, however stale its clock.
  fetch "${name}_error" GET "/api/sessions/$other" "Host: 127.0.0.1" ||
    fail "${name}_error/no_answer" "GET /api/sessions/$other did not answer"
  response="$(answer "${name}_error")"
  expect_status "${name}_error" "$response" 200
  body="$(cat "$WORK/responses/${name}_error.body")"
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "${name}/error_row" "the error row was not left as it was: $body"
  assertions=$((assertions + 1))

  # Nothing about the window is claimed by the page any more: the redesigned session row is one line — the machine,
  # the state and the age — and the countdown went with the four-line row (ADR-0160). The rule that removes the row is
  # this case's own four sections, and it is not a sentence a screen prints, so there is nothing here to grep.

  # The machine as it was found: this case's sessions, container, network and scratch root go, and the shared
  # boot comes back (`case_disk_quota`'s idiom — a case that stopped it and left `controller_pid` empty fails the
  # *next* `stop_controller`).
  remove_session "${name}_cleanup" "$other" force
  docker rm --force "$(session_container_name "$other")" >/dev/null 2>&1 || true
  docker network rm "$(session_network_name "$other")" >/dev/null 2>&1 || true
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
  docker network rm "$(session_network_name "$id")" >/dev/null 2>&1 || true
  docker_session_id=""
  rm -rf "$root"
  stop_controller
  start_controller
}

# the installable app. "Installable" is a browser's judgement and **no gate may have one** (ADR-0046), so
# this case measures the five things a browser would otherwise be the only witness of, as bytes:
#
#   1. the shell names the manifest and iOS's own PNG link, and is answered under a `Cache-Control` a browser has to
#      revalidate — the shell is the version this binary carries (ADR-0181);
#   2. `/manifest.webmanifest` is this tree's file, served as a manifest, and carries the fields an install needs;
#   3. `/sw.js` is this tree's worker, served as JavaScript rather than the shell, with the `fetch` listener the check
#      reads;
#   4. every icon the manifest names is the PNG this tree built;
#   5. the shell's script is this tree's bundle — carrying every element the screen is made of and the page's
#      registration of the worker — and is the one thing served with a year and `immutable`, because Vite put the hash
#      of its bytes in its name (ADR-0181).
#
# The notification channel is still gone with the turn it existed for (ADR-0147). The worker that came back is the
# install's rather than a push's: it caches nothing and answers no request, and what makes it worth a case is that a
# browser refuses a page without one and makes a bookmark shortcut whose tile the launcher draws itself (ADR-0163).
case_pwa() {
  local name=case_pwa root data config response asset
  local icon
  # Two statements, not one, because every right-hand side of a single `local` expands before either assignment
  # (`case_changes`'s note).
  root="$repo_root/target/verify-pwa-$$"
  data="$root/data"
  config="$root/config.toml"

  stop_controller
  rm -rf "$root"
  mkdir -p "$root/projects" "$data/secrets" || fail "$name/mkdir" "could not create $root"
  chmod 0700 "$data/secrets"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "stub"\nprojects_root = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" >"$config"
  start_controller "$config" "$data"

  # 1. The shell: this tree's index.html, and it names the manifest and iOS's icon.
  fetch "$name" GET / "Host: 127.0.0.1" || fail "$name/no_answer" "GET / did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  [ -f web/dist/index.html ] ||
    fail "$name/index_html" "web/dist/index.html is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/$name.body" web/dist/index.html ||
    fail "$name/index_html" "GET / is not this tree's web/dist/index.html"
  assertions=$((assertions + 1))
  # The shell is the version this binary carries, so a browser keeps no copy it may use without asking again. A press
  # that stays in the page never reads it at all, and a load has to take the one this machine is running (ADR-0181).
  expect_header "$name" "$response" "Cache-Control" "no-cache"
  for needle in \
    '<link rel="manifest" href="/manifest.webmanifest"' \
    '<link rel="apple-touch-icon" href="/icons/apple-touch-icon-180.png"' \
    'name="apple-mobile-web-app-capable" content="yes"'; do
    grep -qF -- "$needle" "$WORK/responses/$name.body" ||
      fail "$name/shell" "the shell does not carry $needle"
    assertions=$((assertions + 1))
  done

  # 2. The manifest: this tree's file, served as one, with the fields an install reads.
  fetch "${name}_manifest" GET /manifest.webmanifest "Host: 127.0.0.1" ||
    fail "${name}_manifest/no_answer" "GET /manifest.webmanifest did not answer"
  response="$(answer "${name}_manifest")"
  expect_status "${name}_manifest" "$response" 200
  # A manifest served as `application/octet-stream` is a manifest Chrome does not install from, and nothing else
  # in this build would notice.
  expect_header "${name}_manifest" "$response" "Content-Type" "application/manifest+json"
  [ -f web/dist/manifest.webmanifest ] ||
    fail "${name}_manifest/dist" "web/dist/manifest.webmanifest is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/${name}_manifest.body" web/dist/manifest.webmanifest ||
    fail "${name}_manifest/bytes" "the served manifest is not this tree's web/dist/manifest.webmanifest"
  assertions=$((assertions + 1))
  for needle in '"display": "standalone"' '"start_url": "/"' '"scope": "/"' '"sizes": "192x192"' \
    '"sizes": "512x512"' '"purpose": "maskable"' '"type": "image/png"'; do
    grep -qF -- "$needle" "$WORK/responses/${name}_manifest.body" ||
      fail "${name}_manifest/fields" "the manifest does not carry $needle"
    assertions=$((assertions + 1))
  done

  # 3. The worker: this tree's `sw.js`, JavaScript, and **not** the shell. The `cmp` against index.html comes first on
  # purpose: a `/sw.js` answered by the fallback is a 200 with `text/html` — the shell, which no browser will register
  # as a worker — and a case that only grepped for a sentence would pass over a page (ADR-0163).
  fetch "${name}_worker" GET /sw.js "Host: 127.0.0.1" ||
    fail "${name}_worker/no_answer" "GET /sw.js did not answer"
  response="$(answer "${name}_worker")"
  expect_status "${name}_worker" "$response" 200
  expect_header "${name}_worker" "$response" "Content-Type" "text/javascript; charset=utf-8"
  [ -f web/dist/sw.js ] || fail "${name}_worker/dist" "web/dist/sw.js is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/${name}_worker.body" web/dist/sw.js ||
    fail "${name}_worker/bytes" "the served worker is not this tree's web/dist/sw.js"
  assertions=$((assertions + 1))
  if cmp -s "$WORK/responses/${name}_worker.body" web/dist/index.html; then
    fail "${name}_worker/shell" "/sw.js is the app shell, which no browser will register as a worker"
  fi
  assertions=$((assertions + 1))
  # The listener the installability check reads. A worker without one registers and makes no app, which is the defect
  # this section exists for.
  grep -qF -- 'addEventListener("fetch"' "$WORK/responses/${name}_worker.body" ||
    fail "${name}_worker/fetch" "the served worker has no fetch listener"
  assertions=$((assertions + 1))

  # 4. The icons: the manifest's three and iOS's own, each the PNG this tree built.
  for icon in icon-192.png icon-512.png icon-512-maskable.png apple-touch-icon-180.png; do
    fetch "${name}_$icon" GET "/icons/$icon" "Host: 127.0.0.1" ||
      fail "${name}_$icon/no_answer" "GET /icons/$icon did not answer"
    response="$(answer_headers "${name}_$icon")"
    expect_status "${name}_$icon" "$response" 200
    expect_header "${name}_$icon" "$response" "Content-Type" "image/png"
    [ -f "web/dist/icons/$icon" ] ||
      fail "${name}_$icon/dist" "web/dist/icons/$icon is missing: run scripts/build.sh"
    cmp -s "$WORK/responses/${name}_$icon.body" "web/dist/icons/$icon" ||
      fail "${name}_$icon/bytes" "the served $icon is not this tree's web/dist/icons/$icon"
    assertions=$((assertions + 1))
  done

  # 5. The screen itself, as far as a served bundle can be read: the **bundle** (the `<script src>` the shell
  # names, fetched from the artifact and compared with the file) carries every element the screen is made of and
  # the iOS sentence item 11 asks for. A needle is the assignment's own quotes, so deleting the container element
  # cannot leave a sibling's id matching (`case_changes_screen`'s lesson), and every needle is counted.
  asset="$(sed -n 's/.*src="\([^"]*\.js\)".*/\1/p' web/dist/index.html | head -1)"
  [ -n "$asset" ] || fail "$name/asset" "the shell names no script to fetch"
  fetch "${name}_asset" GET "$asset" "Host: 127.0.0.1" ||
    fail "${name}_asset/no_answer" "GET $asset did not answer"
  response="$(answer "${name}_asset")"
  expect_status "${name}_asset" "$response" 200
  cmp -s "$WORK/responses/${name}_asset.body" "web/dist$asset" ||
    fail "${name}_asset/bytes" "the served bundle is not this tree's web/dist$asset"
  assertions=$((assertions + 1))
  # And the bundle is the one thing the app serves that a browser may keep without asking again: Vite put the hash of
  # its bytes in its name, so a changed bundle is a different name. This header is what stops the ~100 kB gzipped of JS
  # being downloaded again on the way back from a session (ADR-0181).
  expect_header "${name}_asset" "$response" "Cache-Control" "public, max-age=31536000, immutable"
  # These needles spell `id="…"` while the source spells `element.id = "…"`: they match because Vite minifies the app
  # bundle by default, which strips the spaces. `app-bar` is a **class** and not an id: the bar is drawn by the
  # sessions and update screens alike, and an id two screens share is not an id.
  #
  # `serviceWorker.register("/sw.js")` is the page's half of an install: a manifest a phone can install and nothing
  # registering a worker is a home-screen tile the launcher drew itself (ADR-0163). `serviceWorker` is a property and
  # `/sw.js` a string, so minification leaves both spellings the source wrote.
  for needle in 'id="session-list"' 'app-bar' 'id="new-session"' 'id="new-project"' 'id="delete-dialog"' \
    'id="terminal"' 'id="box-screen"' 'serviceWorker.register("/sw.js")'; do
    grep -qF -- "$needle" "$WORK/responses/${name}_asset.body" ||
      fail "${name}_asset/needles" "the served bundle does not carry $needle"
    assertions=$((assertions + 1))
  done

  # The whole tree is this case's: it gives the shared boot back, so the next case's `stop_controller` finds a pid.
  rm -rf "$root"
  stop_controller
  start_controller
}

# The Retrospective API on the shipped controller: the status JSON's exact shape and newest-first report listing,
# archived and non-stamp files excluded, a current report's markdown bytes and content type, the fixed 404 envelope
# for absent/invalid/archived stamps, and boot removing leftover run staging while leaving reports and archive.
#
# It boots its own isolated data root because the listing and boot cleanup are the subject: the shared boot's reports
# directory is not the fixture's, and cleanup_at_boot deletes staging before the listener answers. No daemon, no
# network and no python3 are needed — the stub backend never reaches the trigger.
case_retrospect_api() {
  local name=case_retrospect_api response root data config excluded
  stop_controller
  root="$WORK/retrospect-api-$$"
  data="$root/data"
  config="$WORK/config-retrospect-api.toml"
  rm -rf "$root"
  mkdir -p "$root/projects" "$data/retrospect/archive" "$data/retrospect/run/out" ||
    fail "$name/mkdir" "could not create $root"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "stub"\ndata_root = "%s"\nprojects_root = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$data" "$root/projects" >"$config"
  {
    printf '# Faster turns\n\n## Findings\n\nbody — with unicode\n' >"$data/retrospect/20260102T030405Z.md"
    printf '# Older report\n' >"$data/retrospect/20260101T000000Z.md"
    printf '# Archived report\n' >"$data/retrospect/archive/20250101T000000Z.md"
    printf '# Ignored\n' >"$data/retrospect/not-a-stamp.md"
    printf 'junk\n' >"$data/retrospect/run/out/leftover"
  } || fail "$name/seed" "could not seed $data/retrospect"
  start_controller "$config" "$data"

  # 1. Status: running false, no error, newest-first current reports only, and the staging directory boot removed.
  fetch "${name}_status" GET /api/retrospect "Host: 127.0.0.1" ||
    fail "${name}_status/no_answer" "GET /api/retrospect did not answer"
  response="$(answer "${name}_status")"
  expect_status "${name}_status" "$response" 200
  expect_header "${name}_status" "$response" "Content-Type" "application/json"
  check "${name}_status/body" \
    '{"running":false,"error":null,"reports":[{"stamp":"20260102T030405Z","title":"Faster turns"},{"stamp":"20260101T000000Z","title":"Older report"}]}' \
    "$(cat "$WORK/responses/${name}_status.body")"
  for excluded in 20250101T000000Z 'Archived report' not-a-stamp Ignored; do
    if grep -qF -- "$excluded" "$WORK/responses/${name}_status.body"; then
      fail "${name}_status/excluded" "the status listing carries excluded '$excluded'"
    fi
    assertions=$((assertions + 1))
  done
  [ ! -e "$data/retrospect/run" ] ||
    fail "$name/staging" "boot left Retrospective staging at $data/retrospect/run"
  assertions=$((assertions + 1))
  if ! { [ -f "$data/retrospect/20260102T030405Z.md" ] &&
    [ -f "$data/retrospect/20260101T000000Z.md" ] &&
    [ -f "$data/retrospect/archive/20250101T000000Z.md" ]; }; then
    fail "$name/reports" "boot cleanup removed report files instead of only staging"
  fi
  assertions=$((assertions + 1))

  # 2. One current report: exact bytes and the markdown content type.
  fetch "${name}_report" GET /api/retrospect/reports/20260102T030405Z "Host: 127.0.0.1" ||
    fail "${name}_report/no_answer" "GET /api/retrospect/reports/20260102T030405Z did not answer"
  response="$(answer "${name}_report")"
  expect_status "${name}_report" "$response" 200
  expect_header "${name}_report" "$response" "Content-Type" "text/markdown; charset=utf-8"
  cmp -s "$WORK/responses/${name}_report.body" "$data/retrospect/20260102T030405Z.md" ||
    fail "${name}_report/bytes" "the served report is not the seeded markdown byte for byte"
  assertions=$((assertions + 1))

  # 3. A valid stamp with no current report: the fixed 404 envelope and sentence.
  fetch "${name}_absent" GET /api/retrospect/reports/20260103T000000Z "Host: 127.0.0.1" ||
    fail "${name}_absent/no_answer" "GET /api/retrospect/reports/20260103T000000Z did not answer"
  response="$(answer "${name}_absent")"
  expect_status "${name}_absent" "$response" 404
  expect_header "${name}_absent" "$response" "Content-Type" "application/json"
  expect_code "${name}_absent" "$response" not_found
  grep -qF -- '"message":"there is no retrospective report with that stamp"' \
    "$WORK/responses/${name}_absent.body" ||
    fail "${name}_absent/message" "the unknown-report envelope has the wrong sentence: $(cat "$WORK/responses/${name}_absent.body")"
  assertions=$((assertions + 1))

  # 4. An invalid stamp is the same envelope and leaks no path segment back.
  fetch "${name}_invalid" GET /api/retrospect/reports/not-a-stamp "Host: 127.0.0.1" ||
    fail "${name}_invalid/no_answer" "GET /api/retrospect/reports/not-a-stamp did not answer"
  response="$(answer "${name}_invalid")"
  expect_status "${name}_invalid" "$response" 404
  expect_header "${name}_invalid" "$response" "Content-Type" "application/json"
  expect_code "${name}_invalid" "$response" not_found
  grep -qF -- '"message":"there is no retrospective report with that stamp"' \
    "$WORK/responses/${name}_invalid.body" ||
    fail "${name}_invalid/message" "the invalid-stamp envelope has the wrong sentence: $(cat "$WORK/responses/${name}_invalid.body")"
  assertions=$((assertions + 1))
  if grep -qF -- 'not-a-stamp' "$WORK/responses/${name}_invalid.body"; then
    fail "${name}_invalid/leak" "the invalid-stamp envelope echoed the requested stamp"
  fi
  assertions=$((assertions + 1))

  # 5. An archived report is not a current report, even though the file is on disk.
  fetch "${name}_archived" GET /api/retrospect/reports/20250101T000000Z "Host: 127.0.0.1" ||
    fail "${name}_archived/no_answer" "GET /api/retrospect/reports/20250101T000000Z did not answer"
  response="$(answer "${name}_archived")"
  expect_status "${name}_archived" "$response" 404
  expect_header "${name}_archived" "$response" "Content-Type" "application/json"
  expect_code "${name}_archived" "$response" not_found
  grep -qF -- '"message":"there is no retrospective report with that stamp"' \
    "$WORK/responses/${name}_archived.body" ||
    fail "${name}_archived/message" "the archived-report envelope has the wrong sentence: $(cat "$WORK/responses/${name}_archived.body")"
  assertions=$((assertions + 1))

  rm -rf "$root"
  rm -f "$config"
  stop_controller
  start_controller
}

# The trigger route on the shipped controller: the mutating guards apply to it and its first precondition (the
# broker-backed backend) answers 409 retrospect_unavailable with the fixed sentence, rolling running back to false
# and leaving no files under <data>/retrospect. The stub backend's broker_client() is None, so the refusal is
# deterministic with no Docker, broker, checkout, archive or key.
case_retrospect_trigger() {
  local name=case_retrospect_trigger response root data config
  stop_controller
  root="$WORK/retrospect-trigger-$$"
  data="$root/data"
  config="$WORK/config-retrospect-trigger.toml"
  rm -rf "$root"
  mkdir -p "$root/projects" || fail "$name/mkdir" "could not create $root"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "stub"\ndata_root = "%s"\nprojects_root = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$data" "$root/projects" >"$config"
  start_controller "$config" "$data"

  # 1. The trigger's first precondition refuses before touching checkout, archive, key, ledger or scan.
  fetch_body "${name}_trigger" POST /api/retrospect "" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_trigger/no_answer" "POST /api/retrospect did not answer"
  response="$(answer "${name}_trigger")"
  expect_status "${name}_trigger" "$response" 409
  expect_header "${name}_trigger" "$response" "Content-Type" "application/json"
  expect_code "${name}_trigger" "$response" retrospect_unavailable
  grep -qF -- '"message":"this run has no broker-backed backend, so a Retrospective cannot start a container: run the controller with the Docker backend and the broker service up"' \
    "$WORK/responses/${name}_trigger.body" ||
    fail "${name}_trigger/message" "the unavailable sentence is not the contract's: $(cat "$WORK/responses/${name}_trigger.body")"
  assertions=$((assertions + 1))

  # 2. The refusal rolled the in-memory run back and wrote no report.
  fetch "${name}_status" GET /api/retrospect "Host: 127.0.0.1" ||
    fail "${name}_status/no_answer" "GET /api/retrospect did not answer"
  response="$(answer "${name}_status")"
  expect_status "${name}_status" "$response" 200
  check "${name}_status/body" '{"running":false,"error":null,"reports":[]}' \
    "$(cat "$WORK/responses/${name}_status.body")"

  # 3. The route is behind the same four guards as every other mutating API call.
  fetch_body "${name}_no_origin" POST /api/retrospect "" \
    "Host: 127.0.0.1" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_no_origin/no_answer" "POST /api/retrospect did not answer"
  response="$(answer "${name}_no_origin")"
  expect_status "${name}_no_origin" "$response" 403
  expect_code "${name}_no_origin" "$response" bad_origin

  fetch_body "${name}_no_client" POST /api/retrospect "" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "Tailscale-User-Login: $owner" ||
    fail "${name}_no_client/no_answer" "POST /api/retrospect did not answer"
  response="$(answer "${name}_no_client")"
  expect_status "${name}_no_client" "$response" 403
  expect_code "${name}_no_client" "$response" bad_client

  # 4. The refused trigger left no Retrospective directory behind: no ledger and no staging were written.
  [ ! -e "$data/retrospect" ] ||
    fail "$name/leftovers" "the refused trigger left state under $data/retrospect"
  assertions=$((assertions + 1))

  rm -rf "$root"
  rm -f "$config"
  stop_controller
  start_controller
}

# The shipped app shell and built bundle for the restored menu and Retrospective screens: `/retrospective` and a
# report's own address are the shell byte for byte with no-cache, the hashed asset is immutable, and the bundle
# carries the menu, screen labels and structural ids of ADR-0211's screen. It uses the shared stub boot like
# `case_session_screen`: no browser, and the markdown renderer's rules stay in `web/test/` under `npm test`.
case_retrospect_screen() {
  local name=case_retrospect_screen response asset needle
  fetch "$name" GET /retrospective "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /retrospective did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  expect_header "$name" "$response" "Content-Type" "text/html; charset=utf-8"
  expect_header "$name" "$response" "Cache-Control" "no-cache"
  [ -f web/dist/index.html ] ||
    fail "$name/index_html" "web/dist/index.html is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/$name.body" web/dist/index.html ||
    fail "$name/index_html" "GET /retrospective is not this tree's web/dist/index.html"
  assertions=$((assertions + 1))

  fetch "${name}_report" GET /retrospective/20260102T030405Z "Host: 127.0.0.1" ||
    fail "${name}_report/no_answer" "GET /retrospective/20260102T030405Z did not answer"
  response="$(answer "${name}_report")"
  expect_status "${name}_report" "$response" 200
  cmp -s "$WORK/responses/${name}_report.body" web/dist/index.html ||
    fail "${name}_report/index_html" "the report address is not this tree's web/dist/index.html"
  assertions=$((assertions + 1))

  asset="$(sed -n 's/.*src="\([^"]*\.js\)".*/\1/p' web/dist/index.html | head -1)"
  [ -n "$asset" ] || fail "$name/asset" "the shell names no script to fetch"
  fetch "${name}_asset" GET "$asset" "Host: 127.0.0.1" ||
    fail "${name}_asset/no_answer" "GET $asset did not answer"
  response="$(answer "${name}_asset")"
  expect_status "${name}_asset" "$response" 200
  cmp -s "$WORK/responses/${name}_asset.body" "web/dist$asset" ||
    fail "${name}_asset/bytes" "the served bundle is not this tree's web/dist$asset"
  assertions=$((assertions + 1))
  expect_header "${name}_asset" "$response" "Cache-Control" "public, max-age=31536000, immutable"

  for needle in \
    'retrospective running...' \
    'Run retrospective' \
    'nothing new to analyze' \
    'No retrospectives yet.' \
    'Copy ticket' \
    'Retrospective' \
    'Menu' \
    '/retrospective' \
    'id="app-menu"' \
    '"retro-running"' \
    '"retro-run-row"' \
    '"retro-list"' \
    '"retro-item"' \
    'error retro-copy-error' \
    'copy-ticket'; do
    grep -qF -- "$needle" "$WORK/responses/${name}_asset.body" ||
      fail "${name}_asset/needles" "the served bundle does not carry $needle"
    assertions=$((assertions + 1))
  done
}

# the idle stop. A session left alone stops costing money, and it is the artifact's *own*
# timer that does it — no request asks for this — so the case creates one session, waits out the
# one-minute `idle_stop_min` the config sets, and asserts four things: the row is `stopped` with the
# reason, the transition is in the log a client replays, the sweeper wrote its one log line, and
# the slot the session held is free.
#
# "Frees a slot" is asserted *without* a second policy in the way: a `stopped` row holds no slot, so the
# next create at the cap of one simply inserts. If the sweep had not run, that row would still be `idle`,
# the create would evict it with reason `evicted`, and the re-read below would say so — which is why the
# re-read is the assertion.
#
# `idle_stop_min = 1` is the *process's* setting, so every case in this run has a sweeper behind it: no
# case may leave a session idle for a minute (ADR-0025). This one waits a minute on purpose, which is
# why it runs where the table is otherwise empty.
#
# What it leaves alone is the other half of the rule, and this session is the right subject for it: the
# sweep stops a session whose *terminal* has been quiet for the bound and that nobody is reading
# (ADR-0141), so an `idle` row with recent recorded output survives, and so does one with a terminal pane
# attached. This case prompts nothing and attaches no pane, so the minute it waits out is spent on a
# terminal that never printed.
#
# It costs about a minute: `idle_stop_min` is whole minutes and there is deliberately no shorter lever
# (ADR-0025). It runs right after `case_delete_session`, which is the first moment the table is empty,
# because the cap is one; it removes what it made, so the cap cases that follow still find the free
# slot they assume.
case_idle_stop() {
  local name=case_idle_stop response body idle fresh
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'

  fetch_body "${name}_created" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-idle-1" ||
    fail "${name}_created/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_created")"
  expect_status "${name}_created" "$response" 202
  body="$(cat "$WORK/responses/${name}_created.body")"
  idle="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$idle" ] || fail "${name}_created/id" "the response names no id: $body"
  wait_for_idle_id "${name}_created" "$idle"

  wait_for_stopped_id "${name}_stopped" "$idle"
  body="$(cat "$WORK/responses/${name}_stopped.body")"
  case "$body" in
    *'"status_reason":"idle_stop"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stopped/reason" "the stopped row does not say why: $body"
      ;;
  esac

  # The fourth bullet's first half: the transition, in the stream, with the reason.
  fetch_sse_until "${name}_stream" "/api/sessions/$idle/events" '"reason":"idle_stop"' \
    "Host: 127.0.0.1" ||
    fail "${name}_stream/no_answer" "GET /api/sessions/$idle/events did not answer"
  response="$(answer "${name}_stream")"
  expect_status "${name}_stream" "$response" 200
  expect_header "${name}_stream" "$response" content-type "text/event-stream"
  body="$(cat "$WORK/responses/${name}_stream.body")"
  case "$body" in
    *'"from":"idle","to":"stopped","step":null,"reason":"idle_stop"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stream/transition" \
        "the idle stop's transition is not in the session's stream: $body"
      ;;
  esac

  # And the second half: one log line per stop, naming the session, for an operator reading journald.
  if grep -q "holosmith::sweeper: the session sat idle for too long and was stopped session=$idle" \
    "$controller_err"; then
    assertions=$((assertions + 1))
  else
    fail "${name}/log" \
      "the sweeper wrote no line for $idle: $(grep 'holosmith::sweeper' "$controller_err" | sed -n '1,5p')"
  fi

  # The slot is free: a create at the cap of one is accepted, and the session it did not have to evict
  # still says `idle_stop` rather than `evicted`.
  fetch_body "${name}_fresh" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-idle-2" ||
    fail "${name}_fresh/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_fresh")"
  expect_status "${name}_fresh" "$response" 202
  body="$(cat "$WORK/responses/${name}_fresh.body")"
  fresh="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$fresh" ] || fail "${name}_fresh/id" "the response names no id: $body"
  [ "$fresh" != "$idle" ] ||
    fail "${name}_fresh/id" "the create answered the session the sweep had stopped: $body"

  fetch "${name}_stopped_row" GET "/api/sessions/$idle" "Host: 127.0.0.1" ||
    fail "${name}_stopped_row/no_answer" "GET /api/sessions/$idle did not answer"
  body="$(cat "$WORK/responses/${name}_stopped_row.body")"
  case "$body" in
    *'"status":"stopped"'*'"status_reason":"idle_stop"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stopped_row/status" \
        "the create evicted the session the sweep had already stopped: $body"
      ;;
  esac

  # Nothing left behind: the cap is one, and the cases after this one assume a free slot.
  remove_session "${name}_removed_idle" "$idle"
  remove_session "${name}_removed_fresh" "$fresh"
}

# run_drain <label> <admin dir> [flags...]: the artifact's own `drain`, its output under $WORK, and its exit
# status on stdout so a caller can `check` it.
#
# The command is the client under test — the acceptance is about what an operator types, not about the
# protocol — so the gate never hand-writes a drain line to the socket. The socket's own protocol is
# `tests/drain.rs`'s, where a malformed line can be sent without a shell.
run_drain() {
  local label="$1" admin="$2"
  shift 2
  local status=0
  "$artifact" drain --admin-dir "$admin" "$@" >"$WORK/$label.out" 2>"$WORK/$label.err" || status=$?
  printf '%s\n' "$status"
}

# drain_row <database> <id>: `<status> <reason> <expected_stop>` for one row, which is the two facts no client
# is sent. `mode=ro` like `terminal_record_of`, and `none` for a row that is gone.
drain_row() {
  python3 - "$1" "$2" <<'PY'
import sqlite3, sys
connection = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
row = connection.execute(
    "select status, status_reason, expected_stop from sessions where id = ?", (sys.argv[2],)
).fetchone()
print("none" if row is None else " ".join(str(field) for field in row))
PY
}

# the drain, over the machine's admin socket and only there.
#
# It owns its boot, for two reasons: the drain stops **every** idle session, which would take `$created_id` with
# it, and the shared config's cap of one live session cannot hold the two this case needs (one to turn, one to
# leave idle). It needs `python3` for the row facts the API does not carry — `status_reason` is on the row and
# `expected_stop` is a column no client is sent (ADR-0038) — and prints one SKIP line without it.
#
# What it can measure on a machine with a stub turn of ~2 s (ten 200 ms frames):
#
# 1. the socket exists at `<admin dir>/drain.sock` and the admin directory is the run's (`--admin-dir`);
# 2. `POST /api/drain` is the fallback's 404 — the API table's "not reachable over HTTP" — and a raw drain line
#    written to the **control port** is answered as a malformed HTTP request, not as a drain;
# 3. a `--wait` shorter than the turn exits 1 and says the drain was left on;
# 4. in that window the create and the prompt answer `503 draining` while both reads answer 200 and
#    `/api/health` says `true`;
# 5. a `--wait` longer than the turn waits for it and then stops the idle sessions with `server_restart`, as a
#    transition in the log, a row fact and one log line;
# 6. a second drain says `already draining` and finds nothing left to stop;
# 7. a resume is refused while draining and a delete still works.
case_drain() {
  local name=case_drain response body first second status stopped_line admin
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'
  admin="$WORK/data/run"

  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to read the rows back (tests/drain.rs covers the rows)\n' "$name"
    return 0
  fi
  if [ -n "$controller_pid" ] && kill -0 "$controller_pid" 2>/dev/null; then
    stop_controller
  fi
  # Three live slots and no `idle_stop_min`: this case watches two sessions of its own and no second policy may
  # take one of them.
  printf 'owner = "%s"\nmax_live_sessions = 3\nbackend = "stub"\n' "$owner" \
    >"$WORK/config-drain.toml"
  start_controller "$WORK/config-drain.toml" "$WORK/data-drain"

  # 1. The socket. `-S` is the kernel's own answer to "is this a socket", which is the fact step 2's directory
  #    exists for.
  if [ -S "$admin/drain.sock" ]; then
    assertions=$((assertions + 1))
  else
    fail "$name/socket" "no admin socket at $admin/drain.sock: $(find "$WORK" -name 'drain.sock' 2>/dev/null)"
  fi

  # 2a. Not a route. The guards pass, so the answer is the fallback's own envelope rather than a refusal.
  fetch_body "${name}_route" POST /api/drain '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_route/no_answer" "POST /api/drain did not answer"
  response="$(answer "${name}_route")"
  expect_status "${name}_route" "$response" 404
  expect_code "${name}_route" "$response" not_found

  # 2b. A drain line written to the **control** port is not a drain: the listener speaks HTTP and answers this
  #     as a malformed request. The answer's status is the measurement — a 400 is a refusal by the HTTP parser,
  #     and nothing about the drain happened.
  if printf 'drain 600000\r\n' | timeout 10 python3 -c '
import socket, sys
connection = socket.create_connection(("127.0.0.1", int(sys.argv[1])), timeout=10)
connection.sendall(sys.stdin.buffer.read())
answer = b""
while b"\r\n" not in answer:
    chunk = connection.recv(4096)
    if not chunk:
        break
    answer += chunk
print(answer.split(b"\r\n")[0].decode(errors="replace"))
' "$port" >"$WORK/responses/$name.control" 2>&1; then
    case "$(cat "$WORK/responses/$name.control")" in
      *" 400 "*) assertions=$((assertions + 1)) ;;
      *)
        fail "$name/control_port" \
          "the control listener did not refuse a drain line as a malformed request: $(cat "$WORK/responses/$name.control")"
        ;;
    esac
  else
    fail "$name/control_port" "the raw drain line on the control port could not be asked"
  fi

  # 3. Two sessions: `first` is left idle, `second` is turned so the drain has something to wait for.
  fetch_body "${name}_create" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-drain-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  first="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$first" ] || fail "${name}_create/id" "the response names no id: $body"
  wait_for_idle_id "${name}_idle" "$first"

  fetch_body "${name}_create2" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-drain-2" ||
    fail "${name}_create2/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create2" "$(answer "${name}_create2")" 202
  body="$(cat "$WORK/responses/${name}_create2.body")"
  second="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$second" ] || fail "${name}_create2/id" "the response names no id: $body"
  wait_for_idle_id "${name}_create2_idle" "$second"

  # A row held `running` by hand, which is the state an upgraded database carries: nothing in this build produces
  # one any more (the prompt route retired with the transcript, ADR-0147), and the drain's wait is a question about
  # the row. `tests/drain.rs` seeds the same row through the server's own table.
  set_row_status "$WORK/data-drain/app.db" "$second" running ||
    fail "${name}_running" "the row's status was not writable"

  # 4. A wait shorter than the row it is waiting for: the command must be honest about it. `--wait 200ms` is spent
  #    long before the next boot, and nothing will settle this row, so the deadline cannot be met by luck on any
  #    machine that runs this case at all.
  status="$(run_drain "${name}_expired" "$admin" --wait 200ms)"
  check "${name}_expired/exit" 1 "$status"
  grep -qx 'drain: state: draining' "$WORK/${name}_expired.out" ||
    fail "${name}_expired/state" "the drain did not report its state: $(cat "$WORK/${name}_expired.out")"
  grep -q '^drain: waiting: 1 turn still running$' "$WORK/${name}_expired.out" ||
    fail "${name}_expired/waiting" "the drain did not report what it was waiting for: $(cat "$WORK/${name}_expired.out")"
  grep -qx 'drain: result: expired' "$WORK/${name}_expired.out" ||
    fail "${name}_expired/result" "the wait's expiry is not the result: $(cat "$WORK/${name}_expired.out")"
  grep -q 'still draining' "$WORK/${name}_expired.out" ||
    fail "${name}_expired/left_on" "the report does not say the drain was left on: $(cat "$WORK/${name}_expired.out")"

  # 5. In that window: the create and the resume are refused, with the envelope and the new code, and the reads
  #    still answer. This is the acceptance's second bullet, measured in one moment rather than hoped for. A resume
  #    is the surviving work route — it provisions a container, which is the thing a drain exists to prevent.
  fetch_body "${name}_refused_create" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-drain-3" ||
    fail "${name}_refused_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_refused_create")"
  expect_status "${name}_refused_create" "$response" 503
  expect_code "${name}_refused_create" "$response" draining
  expect_header "${name}_refused_create" "$response" content-type "application/json"
  grep -q 'holosmith drain --wait' "$WORK/responses/${name}_refused_create.body" ||
    fail "${name}_refused_create/sentence" \
      "the refusal does not name the drain and its wait: $(cat "$WORK/responses/${name}_refused_create.body")"

  fetch_body "${name}_refused_resume" POST "/api/sessions/$first/resume" '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_refused_resume/no_answer" "POST /api/sessions/$first/resume did not answer"
  response="$(answer "${name}_refused_resume")"
  expect_status "${name}_refused_resume" "$response" 503
  expect_code "${name}_refused_resume" "$response" draining

  fetch "${name}_read_list" GET /api/sessions "Host: 127.0.0.1" ||
    fail "${name}_read_list/no_answer" "GET /api/sessions did not answer"
  expect_status "${name}_read_list" "$(answer "${name}_read_list")" 200
  fetch "${name}_read_one" GET "/api/sessions/$second" "Host: 127.0.0.1" ||
    fail "${name}_read_one/no_answer" "GET /api/sessions/$second did not answer"
  response="$(answer "${name}_read_one")"
  expect_status "${name}_read_one" "$response" 200
  case "$(cat "$WORK/responses/${name}_read_one.body")" in
    *'"status":"running"'*) assertions=$((assertions + 1)) ;;
    *)
      fail "${name}_read_one/running" \
        "the read did not answer the live row while draining: $(cat "$WORK/responses/${name}_read_one.body")"
      ;;
  esac

  #    And the payload says so on the artifact too, with no refused request needed to learn it: the shipped half
  #    of a fact measured in-process only (health.rs's unit test, tests/http_contract.rs's wire test), so a boot
  #    that handed the handler a `Control` of its own rather than the drainer's clone fails here and nowhere else.
  fetch "${name}_health" GET /api/health "Host: 127.0.0.1" ||
    fail "${name}_health/no_answer" "GET /api/health did not answer while draining"
  expect_status "${name}_health" "$(answer "${name}_health")" 200
  case "$(cat "$WORK/responses/${name}_health.body")" in
    *',"draining":true}')
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_health/draining" \
        "the draining machine's payload does not say so: $(cat "$WORK/responses/${name}_health.body")"
      ;;
  esac

  # 6. A drain that waits: the held row settles while the command is waiting, and the idle sessions are stopped
  #    after it — the acceptance's third bullet, which is a sequence and not two independent facts. The settle is
  #    this case's own write, so the sequence is the drain's rather than a turn's: nothing else will move the row.
  # `extra_pid` rather than a name of its own: a `fail` between the fork and the wait would otherwise leave a drain
  # holding the admin socket, and the trap is what knows about that slot.
  "$artifact" drain --admin-dir "$admin" --wait 30s \
    >"$WORK/${name}_drained.out" 2>"$WORK/${name}_drained.err" &
  extra_pid=$!
  sleep 0.3
  set_row_status "$WORK/data-drain/app.db" "$second" idle ||
    fail "${name}_drained/settle" "the row's status was not writable"
  status=0
  wait "$extra_pid" || status=$?
  extra_pid=""
  check "${name}_drained/exit" 0 "$status"
  grep -qx 'drain: result: drained' "$WORK/${name}_drained.out" ||
    fail "${name}_drained/result" "the drain did not finish: $(cat "$WORK/${name}_drained.out")"
  stopped_line="$(sed -n 's/^drain: stopped: \(.*\)$/\1/p' "$WORK/${name}_drained.out")"
  check "${name}_drained/stopped" "2 sessions with reason server_restart" "$stopped_line"

  #    The rows. The container's stop is a task of its own (ADR-0024's shape), so `expected_stop`
  #    is polled rather than read once: a `stopped` row is not a promise that the spawned stop has run.
  local session row
  for session in "$first" "$second"; do
    row="none"
    for _ in $(seq 1 50); do
      row="$(drain_row "$WORK/data-drain/app.db" "$session")"
      [ "$row" = "stopped server_restart 1" ] && break
      sleep 0.1
    done
    check "${name}_row_${session}" "stopped server_restart 1" "$row"
  done

  #    And the transition reached the stream, which is the client's copy of why a row stopped.
  fetch_sse_until "${name}_stream" "/api/sessions/$first/events" '"reason":"server_restart"' \
    "Host: 127.0.0.1" ||
    fail "${name}_stream/no_answer" "GET /api/sessions/$first/events did not answer"
  expect_status "${name}_stream" "$(answer "${name}_stream")" 200
  grep -q '"from":"idle","to":"stopped","step":null,"reason":"server_restart"' \
    "$WORK/responses/${name}_stream.body" ||
    fail "${name}_stream/transition" \
      "the drain's transition is not in the session's stream: $(cat "$WORK/responses/${name}_stream.body")"

  #    One line per stop, for an operator reading journald.
  grep -q "holosmith::drain: the session was stopped for a restart session=$first" "$controller_err" ||
    fail "${name}/log" \
      "the drain wrote no line for $first: $(grep 'holosmith::drain' "$controller_err" | sed -n '1,5p')"

  # 7. A second drain joins rather than starting again, and finds nothing left to stop.
  status="$(run_drain "${name}_again" "$admin" --wait 5s)"
  check "${name}_again/exit" 0 "$status"
  grep -qx 'drain: state: already draining' "$WORK/${name}_again.out" ||
    fail "${name}_again/state" "a second drain did not say the machine was already draining: $(cat "$WORK/${name}_again.out")"
  grep -qx 'drain: stopped: 0 sessions with reason server_restart' "$WORK/${name}_again.out" ||
    fail "${name}_again/stopped" "the second drain claims to have stopped something: $(cat "$WORK/${name}_again.out")"
  grep -qx 'drain: result: drained' "$WORK/${name}_again.out" ||
    fail "${name}_again/result" "the second drain did not finish: $(cat "$WORK/${name}_again.out")"

  # 8. What stays open while draining: a resume provisions a container and is refused, a delete removes a
  #    session and is not.
  fetch_body "${name}_resume" POST "/api/sessions/$first/resume" '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$first/resume did not answer"
  response="$(answer "${name}_resume")"
  expect_status "${name}_resume" "$response" 503
  expect_code "${name}_resume" "$response" draining

  fetch_body "${name}_delete" DELETE "/api/sessions/$second" '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_delete/no_answer" "DELETE /api/sessions/$second did not answer"
  expect_status "${name}_delete" "$(answer "${name}_delete")" 202

  # The shared boot comes back: the cases after this one talk to `$port` and to `$created_id`.
  stop_controller
  start_controller
}

# the fifth acceptance bullet: a session that was **live** at drain time is `idle` again on the next
# startup.
#
# A completed drain leaves nothing live — it waits for the turns and stops the idle sessions — so the only state
# that exercises this bullet is the drain that could not finish: an expired wait leaves the row `running`, and the
# `kill -9` then leaves it to the startup reconcile (ADR-0053), which is the mechanism item 10 step 6 names. The
# other half is that the new process is **not** draining: the flag is the process's, and a restart is exactly what
# it exists to precede.
case_drain_restart() {
  local name=case_drain_restart response body first status admin
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'
  admin="$WORK/data/run"

  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to read the crashed row back (tests/drain.rs covers the sequence)\n' "$name"
    return 0
  fi
  if [ -n "$controller_pid" ] && kill -0 "$controller_pid" 2>/dev/null; then
    stop_controller
  fi
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "stub"\n' "$owner" \
    >"$WORK/config-drain-restart.toml"
  start_controller "$WORK/config-drain-restart.toml" "$WORK/data-drain-restart"

  fetch_body "${name}_create" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-drain-restart-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  first="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$first" ] || fail "${name}_create/id" "the response names no id: $body"
  wait_for_idle_id "${name}_idle" "$first"

  # A `running` row written by hand: the state an upgraded database carries, and the state this case's crash must
  # recover. Nothing in this build produces one any more (ADR-0147); `tests/drain.rs` seeds the same row through the
  # server's own table.
  set_row_status "$WORK/data-drain-restart/app.db" "$first" running ||
    fail "${name}_running" "the row's status was not writable"

  # The drain that cannot finish, and the bullet's other half: it exits 1, and the state it was asked for is on.
  # Nothing will settle the row, so the expiry is the machine's rather than a race.
  status="$(run_drain "${name}_expired" "$admin" --wait 200ms)"
  check "${name}_expired/exit" 1 "$status"
  grep -qx 'drain: result: expired' "$WORK/${name}_expired.out" ||
    fail "${name}_expired/result" "the wait's expiry is not the result: $(cat "$WORK/${name}_expired.out")"
  fetch_body "${name}_still" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-drain-restart-2" ||
    fail "${name}_still/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_still")"
  expect_status "${name}_still" "$response" 503
  expect_code "${name}_still" "$response" draining

  # **The crash**, while the row stands `running` and the drain is on: `kill -9`, the story's own word, so nothing
  # shuts anything down gracefully and the reconcile is the only thing left that can bring the row back.
  kill -9 "$controller_pid" || fail "${name}/kill" "could not kill the server (pid $controller_pid)"
  wait "$controller_pid" 2>/dev/null || true
  controller_pid=""
  start_controller "$WORK/config-drain-restart.toml" "$WORK/data-drain-restart"

  # Bullet 5: the row the crash left `running` is `idle` again, with the reconcile's own reason.
  wait_for_idle_id "${name}_recovered" "$first"
  case "$(cat "$WORK/responses/${name}_recovered.body")" in
    *'"status":"idle"'*'"status_reason":"interrupted"'*) assertions=$((assertions + 1)) ;;
    *)
      fail "${name}_recovered/reason" \
        "the row came back without the reconcile's reason: $(cat "$WORK/responses/${name}_recovered.body")"
      ;;
  esac

  # And the new process is not draining: the flag belonged to the process that had it. A create is accepted,
  # which is the only way a client can ask.
  fetch_body "${name}_accepted" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-drain-restart-3" ||
    fail "${name}_accepted/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_accepted" "$(answer "${name}_accepted")" 202
  body="$(cat "$WORK/responses/${name}_accepted.body")"
  local second
  second="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$second" ] || fail "${name}_accepted/id" "the response names no id: $body"

  remove_session "${name}_removed_first" "$first"
  remove_session "${name}_removed_second" "$second"
  stop_controller
  start_controller
}

# a delete for a session the table does not hold is ADR-0008's 404 `not_found` — the
# deterministic half of "a second call returns 202/404": while the row exists a repeat is a 202, and
# once it is gone it is this.
case_delete_unknown_session() {
  local name=case_delete_unknown_session response
  fetch "$name" DELETE /api/sessions/0000000000000000 \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "DELETE an unknown session did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 404
  expect_header "$name" "$response" content-type "application/json"
  expect_code "$name" "$response" not_found
}

# the first `DELETE` route in this crate passes the guards like every other request that
# changes something. The origin is right and the client header is missing, because the guards check
# the origin first and a request missing both would prove `bad_origin` instead.
case_delete_without_the_client_header() {
  local name=case_delete_without_the_client_header response
  fetch "$name" DELETE /api/sessions/0000000000000000 \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" ||
    fail "$name/no_answer" "DELETE without the client header did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 403
  expect_header "$name" "$response" content-type "application/json"
  expect_code "$name" "$response" bad_client
}

# at the cap, a create stops the least recently active idle session and takes its slot. The
# case makes its own pair — by the time it runs, the session the earlier cases used has been deleted,
# so the slot is free — and it settles the session it made, because the next two cases evict it.
#
# "Nothing is deleted by the cap" is asserted twice: the row is still there and `stopped`, and its
# stream still replays the log, whose last event is the eviction itself.
case_create_at_cap_evicts() {
  local name=case_create_at_cap_evicts response body victim fresh
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'

  fetch_body "${name}_victim" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-evict-1" ||
    fail "${name}_victim/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_victim")"
  expect_status "${name}_victim" "$response" 202
  body="$(cat "$WORK/responses/${name}_victim.body")"
  victim="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$victim" ] || fail "${name}_victim/id" "the response names no id: $body"
  wait_for_idle_id "${name}_victim" "$victim"

  # The cap is one, so this create finds the machine full — and the session holding the slot is idle,
  # which is exactly the case that evicts instead of refusing.
  fetch_body "${name}_fresh" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-evict-2" ||
    fail "${name}_fresh/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_fresh")"
  expect_status "${name}_fresh" "$response" 202
  body="$(cat "$WORK/responses/${name}_fresh.body")"
  fresh="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$fresh" ] || fail "${name}_fresh/id" "the response names no id: $body"
  [ "$fresh" != "$victim" ] ||
    fail "${name}_fresh/id" "the create answered the session it had to replace: $body"
  assertions=$((assertions + 1))

  fetch "${name}_victim_row" GET "/api/sessions/$victim" "Host: 127.0.0.1" ||
    fail "${name}_victim_row/no_answer" "GET /api/sessions/$victim did not answer"
  response="$(answer "${name}_victim_row")"
  expect_status "${name}_victim_row" "$response" 200
  body="$(cat "$WORK/responses/${name}_victim_row.body")"
  case "$body" in
    *'"status":"stopped"'*'"status_reason":"evicted"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_victim_row/status" \
        "the evicted session is not stopped with its reason: $body"
      ;;
  esac

  fetch_sse_until "${name}_victim_stream" "/api/sessions/$victim/events" '"reason":"evicted"' \
    "Host: 127.0.0.1" ||
    fail "${name}_victim_stream/no_answer" "GET /api/sessions/$victim/events did not answer"
  response="$(answer "${name}_victim_stream")"
  expect_status "${name}_victim_stream" "$response" 200
  expect_header "${name}_victim_stream" "$response" content-type "text/event-stream"
  body="$(cat "$WORK/responses/${name}_victim_stream.body")"
  case "$body" in
    *'"from":"idle","to":"stopped","step":null,"reason":"evicted"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_victim_stream/transition" \
        "the eviction's transition is not in the session's stream: $body"
      ;;
  esac

  # Settle the session that took the victim's slot: the cap is one, so whatever runs next finds a live
  # `idle` session it may evict rather than a `starting` one it may not (`case_resume_at_cap_evicts` takes
  # that slot and settles it again, and `case_exit_classification` then takes it and gives it back, which is
  # what leaves `case_create_at_cap_refused` free to make its own `starting` holder).
  wait_for_idle_id "${name}_fresh" "$fresh"
}

# a resume on a full machine stops the idle session holding the slot and brings the stopped one back: the
# create's policy, one request over (ADR-0154). It makes its own pair and leaves the slot holding a settled
# `idle` session, which is the shape `case_exit_classification` expects to evict.
#
# Nothing in the API stops a session on its own account any more except the eviction, and there is no stop
# route — so this case stops one by making room the way a create does: A is created, B's create evicts A, and A
# is the `stopped · evicted` row the resume asks for. What the resume answers is the other half of the same
# policy: B goes `stopped · evicted` and A holds the slot again.
case_resume_at_cap_evicts() {
  local name=case_resume_at_cap_evicts response body stopped fresh
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'

  fetch_body "${name}_stopped" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-resume-evict-1" ||
    fail "${name}_stopped/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_stopped")"
  expect_status "${name}_stopped" "$response" 202
  body="$(cat "$WORK/responses/${name}_stopped.body")"
  stopped="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$stopped" ] || fail "${name}_stopped/id" "the response names no id: $body"
  wait_for_idle_id "${name}_stopped" "$stopped"

  # The cap is one, so this create finds the machine full and evicts the session above: that eviction is this
  # case's producer of a `stopped` row, and the reason on it is what the resume below has to accept.
  fetch_body "${name}_fresh" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-resume-evict-2" ||
    fail "${name}_fresh/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_fresh")"
  expect_status "${name}_fresh" "$response" 202
  body="$(cat "$WORK/responses/${name}_fresh.body")"
  fresh="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$fresh" ] || fail "${name}_fresh/id" "the response names no id: $body"
  [ "$fresh" != "$stopped" ] ||
    fail "${name}_fresh/id" "the create answered the session it had to replace: $body"
  wait_for_idle_id "${name}_fresh" "$fresh"

  fetch "${name}_stopped_row" GET "/api/sessions/$stopped" "Host: 127.0.0.1" ||
    fail "${name}_stopped_row/no_answer" "GET /api/sessions/$stopped did not answer"
  response="$(answer "${name}_stopped_row")"
  expect_status "${name}_stopped_row" "$response" 200
  body="$(cat "$WORK/responses/${name}_stopped_row.body")"
  case "$body" in
    *'"status":"stopped"'*'"status_reason":"evicted"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stopped_row/status" \
        "the row the resume is about is not the one the create evicted: $body"
      ;;
  esac

  # The resume itself: the machine is full, so it stops the idle session holding the slot rather than refusing.
  fetch "${name}_resume" POST "/api/sessions/$stopped/resume" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$stopped/resume did not answer"
  response="$(answer "${name}_resume")"
  expect_status "${name}_resume" "$response" 202
  body="$(cat "$WORK/responses/${name}_resume.body")"
  case "$body" in
    *'"status":"starting"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_resume/status" "the resume did not answer a `starting` row: $body"
      ;;
  esac

  # And the price of the slot, on the session that held it: `stopped` with the eviction's own reason.
  fetch "${name}_victim_row" GET "/api/sessions/$fresh" "Host: 127.0.0.1" ||
    fail "${name}_victim_row/no_answer" "GET /api/sessions/$fresh did not answer"
  response="$(answer "${name}_victim_row")"
  expect_status "${name}_victim_row" "$response" 200
  body="$(cat "$WORK/responses/${name}_victim_row.body")"
  case "$body" in
    *'"status":"stopped"'*'"status_reason":"evicted"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_victim_row/status" \
        "the resume did not stop the session holding the slot: $body"
      ;;
  esac

  # The victim's own stream carries the transition, which is how a client watching that session learns that
  # somebody else's entry stopped it.
  fetch_sse_until "${name}_victim_stream" "/api/sessions/$fresh/events" '"reason":"evicted"' \
    "Host: 127.0.0.1" ||
    fail "${name}_victim_stream/no_answer" "GET /api/sessions/$fresh/events did not answer"
  response="$(answer "${name}_victim_stream")"
  expect_status "${name}_victim_stream" "$response" 200
  expect_header "${name}_victim_stream" "$response" content-type "text/event-stream"
  body="$(cat "$WORK/responses/${name}_victim_stream.body")"
  case "$body" in
    *'"from":"idle","to":"stopped","step":null,"reason":"evicted"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_victim_stream/transition" \
        "the resume's eviction is not in the victim's stream: $body"
      ;;
  esac

  # The slot is the resumed session's now, settled `idle`: the shape the next case expects to find it in.
  wait_for_idle_id "${name}_resumed" "$stopped"
}

# the proof from the shipped artifact: the stop the server performs records that it was its own, and
# a new container starts without the last one's flag.
#
# The artifact cannot show the story's other half — a container's *exit* — because this build has no process
# whose exit anybody observes: the container runs detached on `sleep infinity` until attaches pi's
# stdio, and `--rm` takes it away a moment after it stops (ADR-0038). What it can show is the flag that
# makes the classification possible, and the two things that set and clear it, read out of `app.db` because
# no client is sent it.
#
# It makes its own victim and its own replacement and removes both, and it runs *before*
# `case_create_at_cap_refused` on purpose: the slot holds `case_resume_at_cap_evicts`' settled session,
# which a create may evict, and this case leaves the cap free for the refusal's own holder.
case_exit_classification() {
  local name=case_exit_classification response body victim fresh flag file found
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'
  local database="$WORK/data/app.db"

  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to read the flag back (tests/exit.rs covers this)\n' "$name"
    return 0
  fi

  # Schema 4's column. `ALTER TABLE ... ADD COLUMN` appends the column to the table's own text in
  # `sqlite_master`, which is how `case_events_table` reads `last_seq`; while serve is running that text may
  # still be in app.db-wal, so the glob covers the sidecars.
  found=""
  for file in "$WORK"/data/app.db*; do
    [ -f "$file" ] || continue
    if grep -aq 'expected_stop' "$file"; then
      found=yes
      break
    fi
  done
  check "$name/column" "yes" "$found"

  fetch_body "${name}_victim" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-exit-1" ||
    fail "${name}_victim/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_victim")"
  expect_status "${name}_victim" "$response" 202
  body="$(cat "$WORK/responses/${name}_victim.body")"
  victim="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$victim" ] || fail "${name}_victim/id" "the response names no id: $body"
  wait_for_idle_id "${name}_victim_idle" "$victim"

  # The stop a request can make happen: with the cap at one and the victim idle, this create evicts it, and
  # an eviction goes through the same stop routine the sweeper and the ladder's forced rung use.
  fetch_body "${name}_fresh" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-exit-2" ||
    fail "${name}_fresh/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_fresh")"
  expect_status "${name}_fresh" "$response" 202
  body="$(cat "$WORK/responses/${name}_fresh.body")"
  fresh="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$fresh" ] || fail "${name}_fresh/id" "the response names no id: $body"
  [ "$fresh" != "$victim" ] ||
    fail "${name}_fresh/id" "the create answered the session it had to evict: $body"
  wait_for_stopped_id "${name}_victim_stopped" "$victim"
  # The row moves before the container does, and the stop — and so the flag's write — is a task of its own
  # that runs after it (ADR-0024's ordering, ADR-0038's flag). So the flag is *polled*, not read once: a
  # status that says `stopped` is not a promise that the spawned stop has run yet.
  flag=""
  for _ in $(seq 1 50); do
    flag="$(expected_stop_of "$database" "$victim")"
    [ "$flag" = 1 ] && break
    sleep 0.1
  done
  check "$name/evicted_flag" "1" "$flag"

  # And a new container does not inherit it: a resume frees no slot, so the session that took the victim's
  # is removed first, then the victim is resumed through the real endpoint and its provisioning's container
  # step clears the flag.
  remove_session "${name}_removed_fresh" "$fresh"
  fetch_body "${name}_resume" POST "/api/sessions/$victim/resume" '' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$victim/resume did not answer"
  expect_status "${name}_resume" "$(answer "${name}_resume")" 202
  wait_for_idle_id "${name}_resumed_idle" "$victim"
  flag="$(expected_stop_of "$database" "$victim")"
  check "$name/resumed_flag" "0" "$flag"

  remove_session "${name}_removed_victim" "$victim"
}

# expected_stop_of <database> <session>: print one row's expected-stop flag, or `none` when the row is
# gone.
#
# The flag is a row fact no client sees (ADR-0038: `Session` is the API's body, its key set pinned, and phase 1b may
# not change the API), so the database is the only place it can be read from — the same `python3` reader
# `terminal_record_of` uses, and the same reason the case SKIPs without one.
expected_stop_of() {
  python3 - "$1" "$2" <<'PY'
import sqlite3, sys
connection = sqlite3.connect(sys.argv[1])
row = connection.execute(
    "SELECT expected_stop FROM sessions WHERE id = ?", (sys.argv[2],)).fetchone()
connection.close()
print("none" if row is None else row[0])
PY
}

# the proof from the artifact: with `project_backup` on, the first session of a day bundles the
# project repository once, a second session on the same day adds nothing, the bundle is one git can
# restore, and the prune keeps the last seven days per project.
#
# It boots its own server, like `case_expiry`: `project_backup` is a config key, and the shared boot must
# keep the default (off) so its creates cost nothing. The backend is `stub`, so the create needs no daemon
# and no worktree — the bundle is of the host checkout, which is the same path a Docker run would use.
case_backup() {
  local name=case_backup response body backups id
  local create_body='{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}'
  # Two statements, not one `local`: with `set -u`, `local a=... b="$a"` expands `$a` before `local`
  # runs, so the second name would be unbound.
  local projects="$WORK/projects-backup"
  local repo="$projects/holosmith"
  backups="$WORK/data-backup/backups"

  stop_controller
  mkdir -p "$repo" "$backups"
  git -C "$repo" init --quiet || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"

  # Eight days of bundles that are already there, so the prune has something to remove. They are named
  # like bundles rather than being bundles: the retention rule is the *name*, which is what makes it
  # cheap on a machine that is short of space, and a test of it should not pretend otherwise.
  local day
  for day in 1 2 3 4 5 6 7 8; do
    : >"$backups/holosmith-2020-01-0$day.bundle"
  done

  printf 'owner = "%s"\nmax_live_sessions = 3\nbackend = "stub"\nproject_backup = true\nprojects_root = "%s"\nidle_stop_min = 0\n' \
    "$owner" "$projects" >"$WORK/config-backup.toml"
  start_controller "$WORK/config-backup.toml" "$WORK/data-backup"

  # Two sessions on one day. The second must find the first's bundle and add nothing.
  local key
  for key in verify-backup-1 verify-backup-2; do
    fetch_body "${name}_$key" POST /api/sessions "$create_body" \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: $key" ||
      fail "${name}_$key/no_answer" "POST /api/sessions did not answer"
    expect_status "${name}_$key" "$(answer "${name}_$key")" 202
  done

  # Eight stale days plus today's is nine, so the two oldest go and the week that remains ends today.
  check "$name/kept" 7 "$(ls "$backups" | wc -l | tr -d ' ')"
  if [ -f "$backups/holosmith-2020-01-01.bundle" ]; then
    fail "$name/prune_oldest" "the oldest bundle survived the prune"
  fi
  if [ -f "$backups/holosmith-2020-01-02.bundle" ]; then
    fail "$name/prune_second" "the second oldest bundle survived the prune"
  fi
  if [ ! -f "$backups/holosmith-2020-01-03.bundle" ]; then
    fail "$name/prune_kept" "the prune took a bundle inside the seven it keeps"
  fi
  assertions=$((assertions + 3))

  # Exactly one bundle that is not one of the eight planted ones: the day's.
  check "$name/one_for_the_day" 1 \
    "$(ls "$backups" | { grep -v '^holosmith-2020-' || true; } | wc -l | tr -d ' ')"
  id="$(ls "$backups" | { grep -v '^holosmith-2020-' || true; } | sed -n '1p')"
  git -C "$repo" bundle verify "$backups/$id" >/dev/null 2>&1 ||
    fail "$name/verify" "git could not read the bundle the create kept: $id"

  # The bundle is a recovery point, so it carries the branch: `--all` is the story's own flag.
  if ! git -C "$repo" bundle list-heads "$backups/$id" | grep -q 'refs/heads/'; then
    fail "$name/heads" "the bundle carries no branch: $(git -C "$repo" bundle list-heads "$backups/$id")"
  fi
  assertions=$((assertions + 1))

  # A project with no repository at all: the story's third line is that the failure is **logged** and the
  # session is created anyway. Both halves are asserted, because a `warn` nothing greps is a `warn` that
  # can be deleted without a test noticing.
  fetch_body "${name}_missing" POST /api/sessions \
    '{"project":"absent","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-backup-absent" ||
    fail "${name}_missing/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_missing" "$(answer "${name}_missing")" 202
  if ! grep -q "the project's backups are not up to date" "$controller_err"; then
    fail "$name/logged" "a failed bundle was not logged: $(tail -5 "$controller_err")"
  fi
  assertions=$((assertions + 1))
}

# fake_docker_ping <socket>: a unix socket that answers the preflight's `GET /_ping` with `200 OK`, and then
# keeps listening for the next one. Prints the pid it left behind.
#
# The gate's only use of python3, and it exists because of one order of events: the Docker preflight refuses a
# machine with no daemon *before* anything can be provisioned, and the worktree step `case_worktree` is about
# runs on the host and never talks to Docker. A socket that says what dockerd says is the smallest thing that
# gets past the gate without inventing a flag that skips the check (which ADR-0028 forbids). A machine without
# python3 gets one SKIP line from that case and the rest of the gate runs on: `cargo test` covers the behaviour
# either way, and `tests/worktree.rs` is where it is asserted.
fake_docker_ping() {
  python3 - "$1" <<'PY' >/dev/null 2>&1 &
import os, socket, sys

path = sys.argv[1]
try:
    os.unlink(path)
except FileNotFoundError:
    pass
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(path)
server.listen(8)
while True:
    connection, _ = server.accept()
    connection.recv(4096)
    connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
    connection.close()
PY
  echo $!
}

# unix_socket_fits <case> <path>: the gate's one `AF_UNIX` length guard, printed as the case's SKIP when it does not
# fit. The kernel caps a socket path at 107 bytes (`sun_path` is 108 and the terminating NUL takes one), and a bind past
# that raises in whichever child binds it — `fake_docker_ping`'s python, whose stderr this gate discards, so its wait
# loop sees no socket and fails with "the fake daemon socket never appeared"; or a `serve` the case boots, which exits
# over a socket it could not bind. Either way the sentence blames a missing daemon when the fact is the depth of the
# path. Every host-to-host stand-in audits its `$WORK` path here, so a `TMPDIR` deep enough to overrun the cap is this
# SKIP rather than "the fake daemon socket never appeared". `case_smoke`'s root is a container mount source the product
# hands the daemon and is deliberately unguarded: its smoke run's drain socket only warns when the name does not fit,
# and the case measures the turn. A path that does not fit is a machine where the case cannot measure its fact, so it
# SKIPs naming the depth
# rather than passing quietly or blaming the daemon.
unix_socket_fits() {
  local case_name="$1" path="$2"
  if [ "${#path}" -le 107 ]; then
    return 0
  fi
  skip 'SKIP %s: the socket path is %d bytes and AF_UNIX caps one at 107 (%s)\n' \
    "$case_name" "${#path}" "$path"
  return 1
}

# daemon_sees_mount <case> <path>: whether a directory a case is about to hand a container as a **bind source** is a path
# this machine's daemon resolves, printed as the case's SKIP when it is not.
#
# A bind source is resolved by the daemon in the *host's* namespace, and one it cannot reach becomes an empty root-owned
# directory with no error anywhere (ADR-0035). So a case whose subject needs a container to read a scratch tree has to
# **measure** that the daemon sees the tree rather than assume it, and the two ways a `mktemp -d` fails this are real:
# a sandbox can put `/tmp` on a tmpfs, and a gate run inside a container whose `TMPDIR` is a container-side name — which
# is what `scripts/verify-in-container.sh` did while it mounted the tree's work root at `/verify-work`, and that name
# resolves to nothing on this machine (ADR-0169 makes the work root one path both namespaces name, so this guard now
# passes in there; it stays, because a `TMPDIR` on a tmpfs or a daemon in another namespace is the machine's question
# and not this wrapper's). Both are a machine where the case cannot measure its fact.
#
# The container is built from the artifact's own bytes — `docker import` of a root holding nothing else — so no image of
# this machine's is assumed, and the question asked of it is one static binary reading a file the mount carries: exit 0
# is the file, anything else is a source the daemon could not resolve. The probe image and its root are removed either
# way.
daemon_sees_mount() {
  local case_name="$1" path="$2" image="holosmith-mount-probe-$$" status=0 said
  mkdir -p "$path/rootfs" || fail "$case_name/probe" "could not create $path"
  printf '' >"$path/probe.toml"
  install -m 0755 "$artifact" "$path/rootfs/holosmith" ||
    fail "$case_name/probe" "could not put the artifact in a root for $image"
  said="$( { tar -C "$path/rootfs" -cf - . | docker import - "$image" &&
    docker run --rm --user "$(id -u):$(id -g)" --volume "$path:/probe:ro" "$image" \
      /holosmith config show --config /probe/probe.toml; } 2>&1 )" || status=$?
  docker image rm -f "$image" >/dev/null 2>&1 || true
  rm -rf "$path"
  if [ "$status" = 0 ]; then
    return 0
  fi
  skip 'SKIP %s: %s is not a bind source this machine'"'"'s daemon resolves, so a container started from under it reads an empty directory instead (%s)\n' \
    "$case_name" "$path" "$(printf '%s\n' "$said" | tail -1)"
  return 1
}

# free_port: a TCP port the kernel just gave us on loopback, printed and released — the same bet `--port 0`
# makes. Something could take it in between, which is why a case that uses one *asserts* the port's answer
# (a `pass` naming it free) rather than assuming it.
free_port() {
  python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
}

# The directory the delegation extension is installed into inside the image, and the argument that loads it:
# `agent::SUBAGENTS`. It is a fact about an image, so this gate names it once, for the two cases that ask an image.
subagents_in_image="/usr/local/lib/node_modules/pi-subagents"

# image_has_subagents <image>: whether an image carries the delegation extension — the one question
# `agent::subagents_in` asks before it launches, spelled here so the two cases that need the answer ask it the same way.
# Exit 0 is yes, and every other answer (a false `test`, a missing program, a daemon that would not start one) is no:
# the product degrades the same way, because a session without the tool beats a session that will not start (ADR-0155).
image_has_subagents() {
  timeout 120 docker run --rm --network none --entrypoint test "$1" -d "$subagents_in_image" >/dev/null 2>&1
}

# ensure_test_image: on a fresh Sysbox inner daemon there is no host image to tag as `pi-agent:local`, so the cases that
# need the stand-in session image would all SKIP. Once `case_images` has built `holosmith-base:<version>`, seed an
# stand-in over it — `sh`, `git`, `node`, the base's non-root default user, and a stub `pi` that answers the
# pinned version and stays alive — and point `$HOLOSMITH_TEST_IMAGE` at it for this run. An explicit
# `$HOLOSMITH_TEST_IMAGE` and an existing `pi-agent:local` are the caller's and are never replaced; with no base yet
# (a daemon-free session, or a selected case before the base is built) the callers' own SKIP lines still apply.
ensure_test_image() {
  local image_version base pin root detail
  [ -z "${HOLOSMITH_TEST_IMAGE:-}" ] || return 0
  [ -z "${seeded_test_image:-}" ] || return 0
  gate_daemon_answers || return 0
  docker image inspect pi-agent:local >/dev/null 2>&1 && return 0
  image_version="${version:-}"
  if [ -z "$image_version" ]; then
    image_version="$("$artifact" version 2>/dev/null | sed -n 's/^version //p')"
  fi
  [ -n "$image_version" ] || return 0
  base="holosmith-base:$image_version"
  docker image inspect "$base" >/dev/null 2>&1 || return 0
  pin="$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)" || return 0
  root="$repo_root/target/verify-test-image-$$"
  rm -rf "$root"
  mkdir -p "$root" || return 0
  cat >"$root/pi" <<PI
#!/bin/sh
if [ "\$1" = "--version" ]; then
  printf '%s\\n' '$pin'
  exit 0
fi
printf 'pi stand-in: running\\n'
while :; do sleep 3600; done
PI
  chmod 0644 "$root/pi"
  # `USER root` for the `COPY`; the final `USER node` is the base recipe's own non-root default user, which these cases
  # expect a plain `docker run` of the stand-in to have.
  printf 'FROM %s\nUSER root\nCOPY pi /usr/local/bin/pi\nRUN chmod 0755 /usr/local/bin/pi\nUSER node\n' "$base" \
    >"$root/Dockerfile"
  seeded_test_image="hs-verify-agent:$$"
  if ! docker build --quiet --tag "$seeded_test_image" "$root" >"$WORK/test-image.log" 2>&1; then
    detail="$(tail -n 5 "$WORK/test-image.log")"
    rm -rf "$root"
    docker image rm -f "$seeded_test_image" >/dev/null 2>&1 || true
    seeded_test_image=""
    fail "verify/test-image" "could not seed the test stand-in from $base: $detail"
  fi
  rm -rf "$root"
  export HOLOSMITH_TEST_IMAGE="$seeded_test_image"
}

# fake_pinned_fetch <bin dir>: the `docker` a **pinned fetch that did not answer** is measured through — the daemon's
# architecture this binary builds for, no image on the machine, and a `build` whose output is the shape BuildKit prints
# when a `RUN` could not reach musl.cc. Every argv is one line of `$HS_FETCH_LOG`, so "which builds were asked for, and
# which one it stopped at" is a file rather than a claim, and the archive on stdin is drained as a real daemon reads it.
#
# A function because two cases measure the same fact from two ends: `case_image_fetch` through `image build`'s verb and
# `case_base_image_lazy` through a create's image build, which must answer the same 4 and name the same fetch. The lines
# below carry the pre-fallback `RUN curl -fsSL …`, which is what a build of the current recipe prints as
# `RUN if curl …`: the fallback changed the instruction and not this measurement, which reads the host's name and the
# build's last exit status and never the instruction's text (ADR-0111, ADR-0116).
fake_pinned_fetch() {
  local dir="$1"
  mkdir -p "$dir" || fail "fake_pinned_fetch/mkdir" "could not create $dir"
  cat >"$dir/docker" <<'SHIM'
#!/bin/sh
if [ "${1:-}" = "-H" ]; then shift 2; fi
{
  printf 'docker'
  for arg in "$@"; do printf ' %s' "$arg"; done
  printf '\n'
} >>"$HS_FETCH_LOG"
case "$*" in
  *"compose --project-name holosmith version"*) printf 'Docker Compose version v5.6.1\n'; exit 0 ;;
  *"info --format"*) printf '{"runc":{},"sysbox-runc":{}}\n'; exit 0 ;;
esac
case "${1:-} ${2:-}" in
  "version --format")
    case "$(uname -m)" in
      aarch64 | arm64) printf 'arm64\n' ;;
      *) printf 'amd64\n' ;;
    esac
    ;;
  "image inspect")
    # Absence, not a daemon failure: the product classifies image_exists only on Docker's own `No such image` sentence.
    image=""
    want=""
    shift 2
    for arg in "$@"; do
      if [ -n "$want" ]; then want=""; continue; fi
      case "$arg" in
        --format | -f) want=1 ;;
        -*) ;;
        *) image="$arg" ;;
      esac
    done
    printf 'Error response from daemon: No such image: %s\n' "${image:-image}" >&2
    exit 1
    ;;
  "build -t")
    cat >/dev/null
    printf '%s\n' \
      '#8 [4/9] RUN curl -fsSL --retry 4 --retry-delay 2 --retry-all-errors -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz' \
      "#8 0.512 curl: (7) Failed to connect to musl.cc port 443 after 0 ms: Couldn't connect to server" \
      '#8 0.512 Warning: Transient problem: connection refused Will retry in 2 seconds. 4 retries left.' \
      '------' \
      ' > [4/9] RUN curl -fsSL -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz:' \
      '0.512 curl: (28) Connection timed out after 300000 milliseconds' \
      '------' \
      'Dockerfile:76' \
      '--------------------' \
      '  76 | >>> RUN curl -fsSL -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz' \
      '--------------------' \
      'ERROR: failed to build: failed to solve: process "/bin/sh -c curl -fsSL -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz" did not complete successfully: exit code: 28'
    exit 1
    ;;
  *) exit 1 ;;
esac
SHIM
  chmod 0755 "$dir/docker"
}

# fake_pinned_package_fetch <bin dir>: the `docker` the base recipe's **pinned npm install** is measured through — the
# architecture question answered, every `image inspect` answered with Docker's `No such image` sentence so the product
# reads absence (never a daemon error) and the build is the one measured, and a `build` whose output is the shape
# BuildKit prints when that recipe's pi install fails.
#
# `HS_FETCH_ARM` is which failure, and `HS_PIN_PI` is the version the printed instruction names, so the log carries the
# version the build was handed rather than a copy of `compose.yaml's HOLOSMITH_PI_VERSION` typed into this script:
#
#   registry  npm's own code for a request that never got an answer (`EAI_AGAIN`), which is a host that is away.
#   version   npm answering for the pinned version with `ETARGET`, which is a recipe or a pin that is wrong.
#
# Both end at exit 1, which is why the signature cannot be the status: npm answers 1 for every failure it reports.
#
# `HS_PASSTHROUGH` is the machine's own `docker`, and it is what a **session create** needs: every call the three arms
# above do not name is handed to it. The verb is one `docker build`, so refusing the rest costs nothing; a create also
# makes its worktree, its network and the undo of a failed step, and a create whose network step was refused would never
# reach the build — the row would say `the network step` and the class could not be measured at all.
fake_pinned_package_fetch() {
  local dir="$1"
  mkdir -p "$dir" || fail "fake_pinned_package_fetch/mkdir" "could not create $dir"
  cat >"$dir/docker" <<'SHIM'
#!/bin/sh
host=""
if [ "${1:-}" = "-H" ]; then host="$2"; shift 2; fi
case "$*" in
  *"compose --project-name holosmith version"*) printf 'Docker Compose version v5.6.1\n'; exit 0 ;;
  *"info --format"*) printf '{"runc":{},"sysbox-runc":{}}\n'; exit 0 ;;
esac
case "${1:-} ${2:-}" in
  "version --format")
    case "$(uname -m)" in
      aarch64 | arm64) printf 'arm64\n' ;;
      *) printf 'amd64\n' ;;
    esac
    ;;
  "image inspect")
    # Absence, not a daemon failure: the product classifies image_exists only on Docker's own `No such image` sentence.
    image=""
    want=""
    shift 2
    for arg in "$@"; do
      if [ -n "$want" ]; then want=""; continue; fi
      case "$arg" in
        --format | -f) want=1 ;;
        -*) ;;
        *) image="$arg" ;;
      esac
    done
    printf 'Error response from daemon: No such image: %s\n' "${image:-image}" >&2
    exit 1
    ;;
  "build -t")
    cat >/dev/null
    install="npm install -g --omit=dev \"@earendil-works/pi-coding-agent@${HS_PIN_PI}\" && npm cache clean --force"
    escaped="npm install -g --omit=dev \\\"@earendil-works/pi-coding-agent@${HS_PIN_PI}\\\" && npm cache clean --force"
    case "${HS_FETCH_ARM:-registry}" in
      version)
        code=ETARGET
        detail="npm error notarget No matching version found for @earendil-works/pi-coding-agent@${HS_PIN_PI}."
        ;;
      *)
        code=EAI_AGAIN
        detail="npm error network request to https://registry.npmjs.org/@earendil-works%2fpi-coding-agent failed, reason: getaddrinfo EAI_AGAIN registry.npmjs.org"
        ;;
    esac
    printf '%s\n' \
      "#4 [4/7] RUN ${install}" \
      "#4 0.412 npm error code ${code}" \
      "#4 0.412 ${detail}" \
      '#4 0.412 npm error A complete log of this run can be found in: /root/.npm/_logs/2026-01-01T00_00_00_000Z-debug-0.log' \
      "#4 ERROR: process \"/bin/sh -c ${escaped}\" did not complete successfully: exit code: 1" \
      '------' \
      " > [4/7] RUN ${install}:" \
      "0.412 npm error code ${code}" \
      '------' \
      'Dockerfile:73' \
      '--------------------' \
      '  72 |     # pi from npm at the pinned version, and then the npm cache cleaned away' \
      '  73 | >>> RUN npm install -g --omit=dev "@earendil-works/pi-coding-agent@${HOLOSMITH_PI_VERSION}" \\' \
      '  74 |       && npm cache clean --force' \
      '--------------------' \
      "ERROR: failed to build: failed to solve: process \"/bin/sh -c ${escaped}\" did not complete successfully: exit code: 1"
    exit 1
    ;;
  *)
    # Everything above is the pinned install's. Any other call is the machine's own docker when `HS_PASSTHROUGH`
    # names it: a **session create** runs real steps around its build — the worktree on the host, the session's
    # network, and the undo of whatever a failed step made — so a stand-in that refused those would fail the create
    # at its network step, before the build this is about. `image inspect` stays answered not-found above, which is
    # what makes the create build the base at all: a tag the shim let through would be "already there" and nothing
    # would be measured. Unset, a call outside the three arms is a refusal — the shape `case_base_image_fetch`
    # measures with no daemon on the machine at all.
    if [ -n "${HS_PASSTHROUGH:-}" ]; then
      if [ -n "$host" ]; then exec "$HS_PASSTHROUGH" -H "$host" "$@"; fi
      exec "$HS_PASSTHROUGH" "$@"
    fi
    exit 1
    ;;
esac
SHIM
  chmod 0755 "$dir/docker"
}

# fake_docker_bookkeeping <bin dir> <state dir>: the `docker` **CLI** a case whose subject is bookkeeping *around*
# containers measures through — the CLI of the ledger the four helpers below plant — and the second half of the one
# instrument the gate has for a machine with no daemon (ADR-0188).
#
# The first half is `fake_docker_ping`: a unix socket that answers the pre-flight's `GET /_ping`, which is the whole of
# the daemon that this build speaks over HTTP. Everything past it is the **CLI** — `crate::docker`'s header says so, and
# its one `Command::new("docker")` is the reason the ticket that asked for an HTTP fake would have given the socket no
# caller. So a case that boots a Docker-backed `serve` with no daemon needs both: the socket for the pre-flight and this
# file on `PATH` for the calls the boot and the flows then make.
#
# What it answers is a **ledger, not a Docker**. `<state>/containers/<name>` holds one container's id and state,
# `networks/` and `images/` hold one file per object, `attached/<network>/<container>` holds an endpoint, and
# `argv.log` records every invocation — which is the point: a case can assert what the daemon was **asked** to remove,
# not only what the ledger ended up holding.
#
# **It runs nothing.** A `run` without `--detach`, an `exec`, an `attach`, a probe: refused, because those are a
# container's process and a stand-in that could carry one would be a second Docker — the thing ADR-0179 D4 says the
# daemon tier exists to avoid having. `run --detach` is the one verb that makes a container, because the four proxies
# every boot starts are containers by name, and `stop`/`kill` move one to `exited` as Docker's own keep it.
#
# The switch is `HS_FAKE_DOCKER`, and without it this file is **inert**: it exits 1 and says so. That is what lets a
# case put this directory on `PATH` for its sandbox arm and still ask the machine's own daemon in its real arm — the
# arm tests `command -v docker` and `docker info`, and an inert stand-in answers neither.
fake_docker_bookkeeping() {
  local dir="$1" state="$2"
  mkdir -p "$dir" "$state/containers" "$state/networks" "$state/images" "$state/attached" ||
    fail fake_docker_bookkeeping/mkdir "could not create $dir and $state"
  cat >"$dir/docker" <<'SHIM'
#!/bin/sh
# The gate's `docker`: a ledger of containers, networks and images, and no container runtime (ADR-0188).
#
# Inert without a state directory, so a real-daemon arm that inherits this `PATH` still asks the machine's own daemon.
#
# Every `rm` below is `command -p rm`: this file runs on a `PATH` a case has already extended with its own `rm` stand-in
# (`case_uninstall`), and a bare `rm` here would be recorded as a child of the product's teardown.
if [ -z "${HS_FAKE_DOCKER:-}" ]; then
  printf 'the gate docker stand-in is inert: HS_FAKE_DOCKER names no state directory\n' >&2
  exit 1
fi
state="$HS_FAKE_DOCKER"
if [ "${1:-}" = "-H" ]; then shift 2; fi
{
  printf 'docker'
  for argument in "$@"; do printf ' %s' "$argument"; done
  printf '\n'
} >>"$state/argv.log"
verb="${1:-}"
sub="${2:-}"

# id_of <name>: the id the ledger has for a container, and nothing when there is none.
id_of() {
  [ -f "$state/containers/$1" ] || return 0
  cut -d' ' -f1 "$state/containers/$1"
}
# new_id: the next id this ledger has not used, so two containers are never the same one.
new_id() {
  count=0
  if [ -f "$state/next" ]; then count="$(cat "$state/next")"; fi
  count=$((count + 1))
  printf '%s' "$count" >"$state/next"
  printf 'faked%059d' "$count"
}
# admits <filter> <name>: whether a `--filter name=<filter>` admits this name, which for Docker's own is a substring.
admits() {
  if [ -z "$1" ]; then return 0; fi
  case "$2" in
    *"$1"*) return 0 ;;
  esac
  return 1
}
# field <template> <name>: what a `--format` template of a container or a network asks for.
field() {
  case "$1" in
    *Running*)
      if [ -f "$state/containers/$2" ] && [ "$(cut -d' ' -f2 "$state/containers/$2")" = running ]; then
        printf 'true\n'
      else
        printf 'false\n'
      fi
      ;;
    *Containers*)
      if [ -d "$state/attached/$2" ]; then
        for attached in "$state/attached/$2"/*; do
          [ -e "$attached" ] || continue
          id_of "$(basename "$attached")"
        done
      fi
      ;;
    *Names*) printf '%s\n' "$2" ;;
    *Id*) id_of "$2" ;;
    *) printf '\n' ;;
  esac
}
# collect <flags that take a value> <leading words> <argument>...: the positional words of one verb, in order, in `p1`,
# `p2`, … — a flag's value never looks like one — and `--format`/`-f`'s own value in `fmt`.
collect() {
  takes_value="$1"
  drop="$2"
  shift 2
  p1=""
  p2=""
  p3=""
  fmt=""
  want=""
  want_for=""
  seen=0
  for argument in "$@"; do
    if [ "$drop" -gt 0 ]; then
      drop=$((drop - 1))
      continue
    fi
    if [ "$want" = value ]; then
      want=""
      if [ "$want_for" = format ]; then fmt="$argument"; fi
      continue
    fi
    case "$argument" in
      -*)
        case " $takes_value " in
          *" $argument "*)
            want=value
            case "$argument" in
              --format | -f) want_for=format ;;
              *) want_for=other ;;
            esac
            ;;
        esac
        continue
        ;;
    esac
    seen=$((seen + 1))
    case "$seen" in
      1) p1="$argument" ;;
      2) p2="$argument" ;;
      3) p3="$argument" ;;
    esac
  done
}

case "$verb $sub" in
  "info ")
    printf 'Server:\n Containers: 0\n'
    ;;
  compose*)
    printf 'Docker Compose version v5.6.1\n'
    ;;
  "version --format")
    case "$(uname -m)" in
      aarch64 | arm64) printf 'arm64\n' ;;
      *) printf 'amd64\n' ;;
    esac
    ;;
  "version ")
    printf 'Client:\n Version: faked\nServer:\n Engine:\n  Version: faked\n'
    ;;
  "ps "* | "ps ")
    name_filter=""
    format=""
    all=0
    want=""
    want_for=""
    for argument in "$@"; do
      if [ "$want" = value ]; then
        want=""
        case "$want_for" in
          filter)
            case "$argument" in
              name=*) name_filter="${argument#name=}" ;;
            esac
            ;;
          format) format="$argument" ;;
        esac
        continue
      fi
      case "$argument" in
        --filter) want=value; want_for=filter ;;
        --format) want=value; want_for=format ;;
        -a | --all) all=1 ;;
      esac
    done
    for record in "$state/containers"/*; do
      [ -e "$record" ] || continue
      candidate="$(basename "$record")"
      admits "$name_filter" "$candidate" || continue
      if [ "$all" -eq 0 ] && [ "$(cut -d' ' -f2 "$record")" != running ]; then continue; fi
      field "$format" "$candidate"
    done
    ;;
  "container inspect")
    collect "--format -f" 2 "$@"
    [ -f "$state/containers/$p1" ] || {
      printf 'Error response from daemon: No such container: %s\n' "${p1:-}" >&2
      exit 1
    }
    if [ -n "$fmt" ]; then field "$fmt" "$p1"; fi
    ;;
  "inspect "*)
    collect "--format -f" 1 "$@"
    [ -f "$state/containers/$p1" ] || {
      printf 'Error: No such object: %s\n' "$p1" >&2
      exit 1
    }
    if [ -n "$fmt" ]; then field "$fmt" "$p1"; fi
    ;;
  "image inspect")
    collect "--format -f" 2 "$@"
    [ -f "$state/images/$p1" ] || {
      printf 'Error response from daemon: No such image: %s\n' "$p1" >&2
      exit 1
    }
    if [ -n "$fmt" ]; then printf 'null\n'; else printf 'sha256:faked\n'; fi
    ;;
  rm*)
    collect "--volumes -v" 1 "$@"
    [ -n "$p1" ] || {
      printf 'the gate docker stand-in removes a container by name\n' >&2
      exit 1
    }
    status=0
    for name in "$p1" "$p2" "$p3"; do
      [ -n "$name" ] || continue
      if [ -f "$state/containers/$name" ]; then
        command -p rm -f "$state/containers/$name"
        for attached in "$state/attached"/*; do
          [ -d "$attached" ] || continue
          command -p rm -f "$attached/$name"
        done
        printf '%s\n' "$name"
      else
        printf 'Error: No such container: %s\n' "$name" >&2
        status=1
      fi
    done
    exit "$status"
    ;;
  stop* | kill*)
    collect "--signal -s --time -t" 1 "$@"
    status=0
    for name in "$p1" "$p2" "$p3"; do
      [ -n "$name" ] || continue
      if [ -f "$state/containers/$name" ]; then
        printf '%s exited\n' "$(id_of "$name")" >"$state/containers/$name"
        printf '%s\n' "$name"
      else
        printf 'Error: No such container: %s\n' "$name" >&2
        status=1
      fi
    done
    exit "$status"
    ;;
  network*)
    case "$sub" in
      ls)
        name_filter=""
        format=""
        want=""
        want_for=""
        for argument in "$@"; do
          if [ "$want" = value ]; then
            want=""
            case "$want_for" in
              filter)
                case "$argument" in
                  name=*) name_filter="${argument#name=}" ;;
                esac
                ;;
              format) format="$argument" ;;
            esac
            continue
          fi
          case "$argument" in
            --filter) want=value; want_for=filter ;;
            --format) want=value; want_for=format ;;
          esac
        done
        for record in "$state/networks"/*; do
          [ -e "$record" ] || continue
          candidate="$(basename "$record")"
          admits "$name_filter" "$candidate" || continue
          printf '%s\n' "$candidate"
        done
        ;;
      inspect)
        collect "--format -f" 2 "$@"
        [ -f "$state/networks/$p1" ] || {
          printf 'Error: No such network: %s\n' "$p1" >&2
          exit 1
        }
        if [ -n "$fmt" ]; then field "$fmt" "$p1"; fi
        ;;
      create)
        collect "--driver -d --subnet --gateway --opt -o --label --ip-range --ipam-driver" 2 "$@"
        if [ -f "$state/networks/$p1" ]; then
          printf 'Error response from daemon: network with name %s already exists\n' "$p1" >&2
          exit 1
        fi
        mkdir -p "$state/attached/$p1"
        : >"$state/networks/$p1"
        printf '%s\n' "$p1"
        ;;
      rm)
        collect "" 2 "$@"
        [ -f "$state/networks/$p1" ] || {
          printf 'Error: No such network: %s\n' "$p1" >&2
          exit 1
        }
        if [ -n "$(ls -A "$state/attached/$p1" 2>/dev/null)" ]; then
          printf 'Error response from daemon: error while removing network: network %s has active endpoints\n' \
            "$p1" >&2
          exit 1
        fi
        command -p rm -rf "$state/attached/$p1"
        command -p rm -f "$state/networks/$p1"
        printf '%s\n' "$p1"
        ;;
      connect)
        collect "--alias --ip --ip6 --link --link-local-ip --driver-opt" 2 "$@"
        [ -f "$state/networks/$p1" ] || {
          printf 'Error: No such network: %s\n' "$p1" >&2
          exit 1
        }
        mkdir -p "$state/attached/$p1"
        : >"$state/attached/$p1/$p2"
        ;;
      disconnect)
        collect "" 2 "$@"
        [ -f "$state/networks/$p1" ] || {
          printf 'Error: No such network: %s\n' "$p1" >&2
          exit 1
        }
        [ -e "$state/attached/$p1/$p2" ] || {
          printf 'Error response from daemon: container %s is not connected to network %s\n' "$p2" "$p1" >&2
          exit 1
        }
        command -p rm -f "$state/attached/$p1/$p2"
        ;;
      *)
        printf 'the gate docker stand-in answers no `network %s`\n' "$sub" >&2
        exit 1
        ;;
    esac
    ;;
  run*)
    detached=0
    name=""
    network=""
    want=""
    want_for=""
    for argument in "$@"; do
      if [ "$want" = value ]; then
        want=""
        case "$want_for" in
          name) name="$argument" ;;
          network) network="$argument" ;;
        esac
        continue
      fi
      case "$argument" in
        --detach | -d) detached=1 ;;
        --name) want=value; want_for=name ;;
        --network | --net) want=value; want_for=network ;;
      esac
    done
    if [ "$detached" -eq 0 ]; then
      printf 'the gate docker stand-in runs no container: a `run --detach` name is all its ledger holds\n' >&2
      exit 1
    fi
    [ -n "$name" ] || {
      printf 'the gate docker stand-in needs --name\n' >&2
      exit 1
    }
    id="$(new_id)"
    printf '%s running\n' "$id" >"$state/containers/$name"
    if [ -n "$network" ] && [ -f "$state/networks/$network" ]; then
      mkdir -p "$state/attached/$network"
      : >"$state/attached/$network/$name"
    fi
    printf '%s\n' "$id"
    ;;
  build)
    cat >/dev/null
    printf 'the gate docker stand-in builds no image: it has no recipe and no network\n' >&2
    exit 1
    ;;
  *)
    printf 'the gate docker stand-in answers no `%s`\n' "$*" >&2
    exit 1
    ;;
esac
exit 0
SHIM
  chmod 0755 "$dir/docker"
}

# fake_docker_container <state dir> <name> [running|exited]: plant a container in the ledger, so a case can say what the
# machine already holds without a `run` — the four proxies a teardown removes, a container no row owns, a container
# still attached to the machine's `egress` network.
#
# Its id is `planted…`, and it counts in a file of its own: a planted container is not one a `run --detach` made, and
# two writers of one counter is how two containers become the same id.
fake_docker_container() {
  local state="$1" name="$2" word="${3:-running}" count=0
  [ -f "$state/planted" ] && count="$(cat "$state/planted")"
  count=$((count + 1))
  printf '%s' "$count" >"$state/planted"
  printf 'planted%057d %s\n' "$count" "$word" >"$state/containers/$name"
  printf 'planted%057d\n' "$count"
}

# fake_docker_network <state dir> <name>: plant a network, and fake_docker_attach <state dir> <network> <container>: put
# an endpoint on it, which is what makes `network rm` refuse — the machine's `egress` network held by a container.
fake_docker_network() {
  local state="$1" name="$2"
  mkdir -p "$state/networks" "$state/attached/$name" ||
    fail fake_docker_network/mkdir "could not create the network $name in $state"
  : >"$state/networks/$name"
}

fake_docker_attach() {
  local state="$1" network="$2" container="$3"
  mkdir -p "$state/attached/$network" ||
    fail fake_docker_attach/mkdir "could not attach $container to $network in $state"
  : >"$state/attached/$network/$container"
}

# fake_docker_image <state dir> <image>: plant an image the ledger says is there, which is what a boot's proxy start
# asks before it runs one (`proxies::Containers::image_exists`).
fake_docker_image() {
  local state="$1" image="$2"
  mkdir -p "$state/images" || fail fake_docker_image/mkdir "could not create $state/images"
  : >"$state/images/$image"
}

# fake_docker_asked <state dir> <snippet>: whether the ledger's log holds one invocation carrying `<snippet>` — how a
# case asserts what the daemon was asked, rather than only what its ledger lost.
fake_docker_asked() {
  grep -qF -- "$2" "$1/argv.log" 2>/dev/null
}

# the proof from the artifact: the worktree step is host git, so a create makes `.worktrees/<id>` on
# branch `agent/<id>` from the repository's HEAD, records both on the row, and — because the *next* step is
# the session's network, which runs `docker network create` against the socket this case answers
# with a `_ping` shim and nothing else — the provisioner takes the worktree back, leaving the registration
# clean. (Before the network step refused outright, naming its story in the reason; now it fails on a
# daemon that cannot create a network, so the reason names the step instead of a story number.)
#
# It boots its own server, like `case_expiry`: the backend is `docker` and the projects root has to be a
# real repository, which the shared boot's stub neither needs nor should carry.
case_worktree() {
  local name=case_worktree response body id base
  local projects="$WORK/projects" repo="$WORK/projects/holosmith"
  # The guards come first, before `stop_controller`: a case that skipped after stopping the run's server would
  # leave `phase_controller`'s own `stop_controller` with no pid to signal, and a blessed configuration (python3 is
  # optional) would fail the gate at the last assertion with a message about SIGTERM. The second is the
  # socket's length — the helper prints the SKIP naming the depth, where the wait below would otherwise fail
  # as "the fake daemon socket never appeared".
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/worktree.rs covers this)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker.sock" ] && break
    sleep 0.05
  done
  # `min_free_gb = 1` because this machine's own free space is not the case's subject, and
  # `idle_stop_min = 0` because this boot lasts a second and a sweeper would only be noise.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-worktree.toml"
  start_controller "$WORK/config-worktree.toml" "$WORK/data-worktree"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-worktree-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"

  # The row is the record: the path, the base commit and the reason the next step refused. The step itself is
  # a background task's, so the row is what the wait is on.
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  expect_status "${name}_row" "$(answer "${name}_row")" 200
  printf '%s\n' "$body" | grep -qF "\"worktree\":\"$projects/.worktrees/$id\"" ||
    fail "${name}_row/worktree" "the row does not record the worktree path: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "${name}_row/status" "the session did not end error after the network step refused: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF 'the network step' ||
    fail "${name}_row/reason" "the failure is not the network step's: $body"
  assertions=$((assertions + 1))

  # Teardown, which the provisioner runs because the network step failed: the directory, the branch and the
  # registration are all gone. `<projects>` holds only the repository again.
  [ ! -d "$projects/.worktrees/$id" ] ||
    fail "${name}/worktree_left" "the refused session left its worktree at $projects/.worktrees/$id"
  assertions=$((assertions + 1))
  if git -C "$repo" rev-parse --verify --quiet "refs/heads/agent/$id" >/dev/null; then
    fail "${name}/branch_left" "the refused session left branch agent/$id behind"
  fi
  assertions=$((assertions + 1))
  check "${name}/registration" 1 "$(git -C "$repo" worktree list --porcelain | grep -c '^worktree ')"

  # A delete whose worktree is already gone is not a refusal and needs no flag: a delete is never refused, so the
  # teardown runs over an absent worktree and branch and the row goes. It is the only host-side place that measures
  # that over a real `BrokerBackend`; the stub's is `tests/delete.rs`'s.
  fetch "${name}_delete" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_delete/no_answer" "DELETE /api/sessions/$id did not answer"
  expect_status "${name}_delete" "$(answer "${name}_delete")" 202
  wait_for_gone "${name}_gone" "$id"

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: the changes view's summary, over a real repository, with **no daemon**.
#
# Every acceptance bullet is a git fact, so the case owns the repository and moves it between two readings: a
# commit on `agent/<id>`, a commit on `main` (the target moving on), an uncommitted file (the worktree's
# `dirty`), then a planted conflict for `mergeable: false`, then a removed and a pruned worktree for the 409.
# The numbers are compared with `git rev-list --count` run here rather than with the code's own arithmetic.
#
# The boot is `case_worktree`'s: `backend = "docker"` against a socket that answers the preflight's `_ping`
# and nothing else, so the create's worktree step runs on the host and the network step then fails — which is
# the measurement for "no container is involved". The provisioner undoes what it made, so the case puts the
# worktree back with the step's own command; that is a fixture, and it is the command the step runs.
case_changes() {
  local name=case_changes response body id base tip wt ahead behind before
  # Two statements, not one: in a single `local` the right-hand sides expand before either assignment, so
  # `repo="$projects/holosmith"` on the same line reads an unset `projects` and `set -u` stops the run.
  local projects="$WORK/projects-changes"
  local repo="$projects/holosmith"
  # The guard comes first, before `stop_controller`, for the reason `case_worktree` gives: a skipped case that
  # stopped the server leaves the phase's own teardown with no pid to signal.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/changes.rs covers this)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-changes.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-changes.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-changes.sock" ] && break
    sleep 0.05
  done
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-changes.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-changes.toml"
  start_controller "$WORK/config-changes.toml" "$WORK/data-changes"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-changes-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"

  # The row is what the wait is on: the worktree step is a background task's, and the network step's failure
  # is what ends it — with the worktree and the branch taken back.
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  expect_status "${name}_row" "$(answer "${name}_row")" 200
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"
  assertions=$((assertions + 1))

  wt="$projects/.worktrees/$id"
  # The provisioner removed what its worktree step made (ADR-0029), so the case makes it again with the
  # step's own command — absolute paths, because `worktree add` resolves a relative one against the
  # repository.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "${name}/worktree" "git worktree add did not work for $wt"
  printf 'one\n' >"$wt/a.txt" || fail "${name}/write" "the session's file is not writable"
  git -C "$wt" add a.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  # A second commit on the branch, so the two counts below **differ** (2 and 1). With one commit each way a
  # swapped `behind` range would pass, and this case exists to measure which side of the range is which.
  printf 'two\n' >"$wt/c.txt" || fail "${name}/write" "the session's second file is not writable"
  git -C "$wt" add c.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's second change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"

  # The target moves on: one commit that is not on the branch, which is what `behind` counts.
  printf 'the target\n' >"$repo/t.txt" || fail "${name}/write" "the target's file is not writable"
  git -C "$repo" add t.txt || fail "${name}/add" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet -m "the target moves on" ||
    fail "${name}/commit" "git commit did not work in $repo"
  # An uncommitted file: the worktree holds work, which is `dirty` and nothing else.
  printf 'wip\n' >"$wt/untracked.txt" || fail "${name}/write" "the untracked file is not writable"

  fetch "${name}_summary" GET "/api/sessions/$id/changes" "Host: 127.0.0.1" ||
    fail "${name}_summary/no_answer" "GET /api/sessions/$id/changes did not answer"
  response="$(answer "${name}_summary")"
  expect_status "${name}_summary" "$response" 200
  expect_header "${name}_summary" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_summary.body")"
  printf '%s\n' "$body" | grep -qF "\"branch\":\"agent/$id\"" ||
    fail "${name}_summary/branch" "the answer names no session branch: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_summary/base" "the answer's base commit is not the row's: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF "\"head\":\"$tip\"" ||
    fail "${name}_summary/head" "the answer's head is not the branch's tip: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"target":"main"' ||
    fail "${name}_summary/target" "the repository's own branch is not the target: $body"
  assertions=$((assertions + 1))
  # Both counts against git's own arithmetic: two commits on the branch, one on the target. The two must
  # differ, or the assertions below cannot tell `behind` from `ahead`.
  ahead="$(git -C "$repo" rev-list --count "$base..agent/$id")" ||
    fail "${name}/ahead" "git rev-list did not work"
  behind="$(git -C "$repo" rev-list --count "agent/$id..main")" ||
    fail "${name}/behind" "git rev-list did not work"
  check "${name}/counts_differ" "2 1" "$ahead $behind"
  check "${name}_summary/ahead" "\"ahead\":$ahead" \
    "$(printf '%s\n' "$body" | sed -n 's/.*\("ahead":[0-9]*\).*/\1/p')"
  check "${name}_summary/behind" "\"behind\":$behind" \
    "$(printf '%s\n' "$body" | sed -n 's/.*\("behind":[0-9]*\).*/\1/p')"
  printf '%s\n' "$body" | grep -qF '"dirty":true' ||
    fail "${name}_summary/dirty" "an uncommitted file did not make the worktree dirty: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"mergeable":true' ||
    fail "${name}_summary/mergeable" "a clean merge is not mergeable: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"path":"a.txt","status":"A","additions":1,"deletions":0' ||
    fail "${name}_summary/files" "the file list does not carry a.txt's line counts: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"touches_ci":false' ||
    fail "${name}_summary/touches_ci" "a plain file touched CI: $body"
  assertions=$((assertions + 1))

  # A planted conflict on the same path, and the two measurements the acceptance asks for: the merge is not
  # possible, and nothing on disk moved — no working tree was touched by `merge-tree --write-tree`.
  printf 'the target\x27s version\n' >"$repo/a.txt" || fail "${name}/write" "the conflicting file is not writable"
  git -C "$repo" add a.txt || fail "${name}/add" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet -m "the conflict" ||
    fail "${name}/commit" "git commit did not work in $repo"
  before="$(git -C "$repo" rev-parse HEAD) $(git -C "$repo" status --porcelain) | $(git -C "$wt" status --porcelain)" ||
    fail "${name}/status" "git status did not work"
  fetch "${name}_conflict" GET "/api/sessions/$id/changes" "Host: 127.0.0.1" ||
    fail "${name}_conflict/no_answer" "GET /api/sessions/$id/changes did not answer"
  expect_status "${name}_conflict" "$(answer "${name}_conflict")" 200
  body="$(cat "$WORK/responses/${name}_conflict.body")"
  printf '%s\n' "$body" | grep -qF '"mergeable":false' ||
    fail "${name}_conflict/mergeable" "a conflict is reported as mergeable: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF 'a.txt' ||
    fail "${name}_conflict/reason" "the conflict names no path: $body"
  assertions=$((assertions + 1))
  check "${name}_conflict/unmoved" "$before" \
    "$(git -C "$repo" rev-parse HEAD) $(git -C "$repo" status --porcelain) | $(git -C "$wt" status --porcelain)"

  # A missing worktree is the story's 409 with a sentence, never a 500.
  rm -rf "$wt"
  fetch "${name}_missing" GET "/api/sessions/$id/changes" "Host: 127.0.0.1" ||
    fail "${name}_missing/no_answer" "GET /api/sessions/$id/changes did not answer"
  response="$(answer "${name}_missing")"
  expect_status "${name}_missing" "$response" 409
  expect_code "${name}_missing" "$response" no_worktree
  expect_header "${name}_missing" "$response" "Content-Type" "application/json"
  # ... and a pruned one: git forgets the registration, and a directory that is there anyway is not a worktree.
  git -C "$repo" worktree prune || fail "${name}/prune" "git worktree prune did not work"
  mkdir -p "$wt"
  fetch "${name}_pruned" GET "/api/sessions/$id/changes" "Host: 127.0.0.1" ||
    fail "${name}_pruned/no_answer" "GET /api/sessions/$id/changes did not answer"
  response="$(answer "${name}_pruned")"
  expect_status "${name}_pruned" "$response" 409
  expect_code "${name}_pruned" "$response" no_worktree
  body="$(cat "$WORK/responses/${name}_pruned.body")"
  printf '%s\n' "$body" | grep -qF 'resume' ||
    fail "${name}_pruned/sentence" "the sentence names no next step: $body"
  assertions=$((assertions + 1))

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the Changes sheet is **shipped**. No gate may need a browser, so this case measures the three halves a
# browser would otherwise be the only witness of:
#
#   1. the sheet's screen is still the app shell, byte-for-byte (`case_session_screen`'s comparison, on a session
#      whose changes exist) — a `dist/` built before the sheet fails here;
#   2. the bundle the artifact **serves** carries the sheet's element ids and the three sentences the ADRs fixed, so
#      a tree that dropped a rule, or an artifact built before it, is red;
#   3. the changes answer carries the pickers' options — the one key this story added — with the configured targets
#      the repository has (in the config's order) and the publish remote passed through verbatim.
#
# The sheet's *behaviour* is `web/test/copy.test.ts`'s: `npm test` is the only gate that can see a sentence,
# and a rule that only the DOM could show would not be a gate case at all (the gate rule).
case_changes_screen() {
  local name=case_changes_screen response body id base wt asset needle
  # Two statements, not one, for the reason `case_changes` gives: in a single `local` every right-hand side expands
  # before either assignment, so `repo="$projects/…"` on the same line reads an unset `projects` and `set -u` stops.
  local projects="$WORK/projects-screen"
  local repo="$projects/holosmith"
  # The guard comes first, before `stop_controller`: a skipped case that stopped the server leaves the phase's own
  # teardown with no pid to signal.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (web/test/copy.test.ts covers the rules)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-screen.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"
  # The default `[merge] targets` is `["main", "master"]`, and a repository has one of them — so the second branch
  # is what makes the picker's list more than its preselection: both exist here, and the order is the config's.
  git -C "$repo" branch master || fail "$name/git" "git branch master did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-screen.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-screen.sock" ] && break
    sleep 0.05
  done
  # A publish remote is configured, and no repository here has a remote by that name: the list is the config's,
  # unfiltered (ADR-0067), and that is the arm this asserts.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-screen.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n[publish]\nremotes = ["origin"]\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-screen.toml"
  start_controller "$WORK/config-screen.toml" "$WORK/data-screen"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-screen-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"

  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  expect_status "${name}_row" "$(answer "${name}_row")" 200
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"
  assertions=$((assertions + 1))

  wt="$projects/.worktrees/$id"
  # The provisioner took back what its worktree step made (ADR-0029), so the case makes it again with the step's own
  # command — absolute paths, because `worktree add` resolves a relative one against the repository.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "${name}/worktree" "git worktree add did not work for $wt"
  # The file-name arm of `CI_PATHS`, so the answer says `touches_ci: true` and the sheet's warning has something to
  # show; a `.github/` prefix would measure the other arm.
  printf 'pipeline {}\n' >"$wt/Jenkinsfile" || fail "${name}/write" "the session's file is not writable"
  git -C "$wt" add Jenkinsfile || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's change" ||
    fail "${name}/commit" "git commit did not work in $wt"

  # 1. The screen is the shell, byte for byte.
  fetch "$name" GET "/sessions/$id" "Host: 127.0.0.1" ||
    fail "$name/no_answer" "GET /sessions/$id did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 200
  [ -f web/dist/index.html ] ||
    fail "$name/index_html" "web/dist/index.html is missing: run scripts/build.sh"
  cmp -s "$WORK/responses/$name.body" web/dist/index.html ||
    fail "$name/index_html" "the screen path is not this tree's web/dist/index.html"
  assertions=$((assertions + 1))

  # 2. The bundle the artifact serves: the file the build made, and the sheet's own strings inside it.
  asset="$(sed -n 's/.*src="\([^"]*\.js\)".*/\1/p' web/dist/index.html | head -1)"
  [ -n "$asset" ] || fail "$name/asset" "the shell names no script to fetch"
  fetch "${name}_asset" GET "$asset" "Host: 127.0.0.1" ||
    fail "${name}_asset/no_answer" "GET $asset did not answer"
  response="$(answer "${name}_asset")"
  expect_status "${name}_asset" "$response" 200
  cmp -s "$WORK/responses/${name}_asset.body" "web/dist$asset" ||
    fail "${name}_asset/bytes" "the served bundle is not this tree's web/dist$asset"
  assertions=$((assertions + 1))
  # One id per element the sheet is made of, and the one sentence a decision fixed: the CI warning (ADR-0066 D11). The
  # sheet's two prompt buttons — "ask the agent to commit" and "Resolve with agent" — went with the prompt route
  # (ADR-0147 D5), so neither their ids nor their sentences are needles any more; the agent's half is typed in the
  # terminal. A `for` over needles rather than a dozen `grep`s, and every needle counted so a needle that found
  # nothing cannot pass as one that did.
  # Each needle names the assignment's own quotes (`id="changes-conflict"`), not the bare word: `changes-conflict`
  # is a prefix of `changes-conflict-text` and `changes-publish` one of `changes-publish-start`, so a bare word
  # would still pass with the container element deleted — the opposite of what this loop is for. Both triggers — the
  # terminal-bar icon and the Box button — are needles (ADR-0220).
  for needle in \
    'id="changes-bar-toggle"' 'id="changes-box-toggle"' 'id="changes-body"' 'id="changes-counts"' \
    'id="changes-warning"' 'id="changes-files"' \
    'id="changes-diff"' 'id="changes-target"' 'id="changes-strategy"' 'id="changes-merge"' 'id="changes-reason"' \
    'id="changes-conflict"' 'id="changes-publish"' \
    'id="changes-confirm"' 'id="changes-conflict-text"' 'id="changes-conflict-paths"' 'id="changes-remote"' \
    'id="changes-question"' \
    'this branch changes CI configuration, so publishing it may run workflows in the remote repository'; do
    grep -qF -- "$needle" "$WORK/responses/${name}_asset.body" ||
      fail "${name}_asset/sheet" "the served bundle does not carry $needle"
    assertions=$((assertions + 1))
  done

  # 3. The answer the sheet draws, including the one key this story added.
  fetch "${name}_changes" GET "/api/sessions/$id/changes" "Host: 127.0.0.1" ||
    fail "${name}_changes/no_answer" "GET /api/sessions/$id/changes did not answer"
  response="$(answer "${name}_changes")"
  expect_status "${name}_changes" "$response" 200
  expect_header "${name}_changes" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_changes.body")"
  # Both existing configured targets, in the config's order, and the remote verbatim: the pickers' options.
  printf '%s\n' "$body" | grep -qF '"choices":{"targets":["main","master"],"remotes":["origin"]}' ||
    fail "${name}_changes/choices" "the answer does not carry the pickers' options: $body"
  assertions=$((assertions + 1))
  # `target` is the first of that list, which is what the target picker preselects and what the counts are about.
  printf '%s\n' "$body" | grep -qF '"target":"main"' ||
    fail "${name}_changes/target" "the preselected target is not the first configured one: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"touches_ci":true' ||
    fail "${name}_changes/touches_ci" "a Jenkinsfile did not raise the CI flag: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"path":"Jenkinsfile"' ||
    fail "${name}_changes/files" "the file list does not carry the session's file: $body"
  assertions=$((assertions + 1))

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: the unified diff itself. One real repository under a temp projects root and
# a `_ping`-only socket (no daemon, which is what item 12 asks for — "all git work for review and merge runs on
# the host"), a session whose worktree the provisioner took back and this case re-makes with the step's own
# command, and three commits on `agent/<id>`: a text file, a NUL-bearing binary, and one large enough that its
# patch is past the 256 KB cap.
#
# Every byte this case accepts is compared with `git diff` run by the case itself, so the artifact cannot pass
# by agreeing with its own arithmetic; the two refusals are asserted as status **and** code **and** sentence,
# because a path that leaked would still be a 404 for a file that is not there. It boots its own server for the
# reason `case_changes` does: the worktree it asserts is the one the failed network step took back.
case_changes_diff() {
  local name=case_changes_diff response body id base tip wt size counted marker attempted label n
  # Two statements, not one, for the reason `case_changes` gives: in a single `local` every right-hand side
  # expands before either assignment, so `repo="$projects/..."` would read an unset `projects` under `set -u`.
  local projects="$WORK/projects-diff"
  local repo="$projects/holosmith"
  # The guards come first, before `stop_controller`: a skipped case that stopped the server leaves the phase's own
  # teardown with no pid to signal.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/changes.rs covers this)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-diff.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  # A file the base holds and the branch does not touch: the sharpest `path` refusal, because git *would*
  # answer an empty patch for it and only the changed-file list knows there is nothing to show.
  printf 'kept\n' >"$repo/keep.txt" || fail "$name/write" "the file is not writable"
  git -C "$repo" add keep.txt || fail "$name/add" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet -m "the first commit" ||
    fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-diff.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-diff.sock" ] && break
    sleep 0.05
  done
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-diff.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-diff.toml"
  start_controller "$WORK/config-diff.toml" "$WORK/data-diff"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-diff-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"

  wt="$projects/.worktrees/$id"
  # The step's own command, absolute paths, because `worktree add` resolves a relative one against the
  # repository — a fixture, not a re-implementation of the step.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "${name}/worktree" "git worktree add did not work for $wt"
  printf 'one\ntwo\n' >"$wt/a.txt" || fail "${name}/write" "the session's file is not writable"
  git -C "$wt" add a.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the text change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  # A NUL in the first 8000 bytes is git's whole definition of a binary file.
  printf '\000\001\002binary\n' >"$wt/bin.dat" || fail "${name}/write" "the binary file is not writable"
  git -C "$wt" add bin.dat || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the binary" ||
    fail "${name}/commit" "git commit did not work in $wt"
  # ~520 KB of patch: past the 256 KB cap with room to spare, and well under `changes::COUNT_MAX` (8 MiB), so
  # the marker's total is an exact count rather than a lower bound. Written with a shell loop rather than `seq`,
  # because a fixture must not be the reason this case skips: `seq` is not the feature, and the wait loops below
  # already assume coreutils on a machine that runs the gate at all.
  n=0
  : >"$wt/big.txt" || fail "${name}/write" "the large file is not writable"
  while [ "$n" -lt 20000 ]; do
    printf 'the agent wrote this line\n' >>"$wt/big.txt" || fail "${name}/write" "the large file is not writable"
    n=$((n + 1))
  done
  git -C "$wt" add big.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the large file" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"

  # 1. One text file: the bytes are git's own, compared with the command the module runs.
  fetch "${name}_file" GET "/api/sessions/$id/changes/diff?path=a.txt" "Host: 127.0.0.1" ||
    fail "${name}_file/no_answer" "GET /api/sessions/$id/changes/diff?path=a.txt did not answer"
  response="$(answer "${name}_file")"
  expect_status "${name}_file" "$response" 200
  expect_header "${name}_file" "$response" "Content-Type" "text/plain; charset=utf-8"
  git -C "$repo" diff --no-ext-diff --no-textconv --no-renames --no-color "$base" "$tip" -- a.txt \
    >"$WORK/responses/$name.git-a.txt" || fail "${name}/git" "git diff did not work in $repo"
  cmp -s "$WORK/responses/${name}_file.body" "$WORK/responses/$name.git-a.txt" ||
    fail "${name}_file/bytes" "the answer is not git's own diff of a.txt"
  assertions=$((assertions + 1))
  grep -qF '+two' "$WORK/responses/${name}_file.body" ||
    fail "${name}_file/hunk" "the answer carries no hunk of the change (${name}_file.body)"
  assertions=$((assertions + 1))

  # 2. The whole branch, with no `path`: capped like any other answer, and it names the first file alphabetically.
  fetch "${name}_branch" GET "/api/sessions/$id/changes/diff" "Host: 127.0.0.1" ||
    fail "${name}_branch/no_answer" "GET /api/sessions/$id/changes/diff did not answer"
  response="$(answer "${name}_branch")"
  expect_status "${name}_branch" "$response" 200
  expect_header "${name}_branch" "$response" "Content-Type" "text/plain; charset=utf-8"
  # Read from the file, not through `printf | grep -q` (see `expect_header`): a matched `grep -q` closes the
  # pipe under a `printf` that is still writing 256 KB, and `pipefail` turns that SIGPIPE into a 141 — a
  # passing assertion reported as a failure (measured, this case's first run).
  grep -qF 'diff --git a/a.txt b/a.txt' "$WORK/responses/${name}_branch.body" ||
    fail "${name}_branch/names" "the branch patch names no file (the answer is in ${name}_branch.body)"
  assertions=$((assertions + 1))
  size="$(wc -c <"$WORK/responses/${name}_branch.body")"
  [ "$size" -le 262144 ] || fail "${name}_branch/cap" "the whole-branch answer is $size bytes, past the cap"
  assertions=$((assertions + 1))
  marker="$(tail -1 "$WORK/responses/${name}_branch.body")"
  case "$marker" in
    '[diff truncated:'*) ;;
    *) fail "${name}_branch/marker" "a capped answer ends with no marker: $marker" ;;
  esac
  assertions=$((assertions + 1))

  # 3. The binary file: git's own summary, and not one NUL byte on the wire.
  fetch "${name}_binary" GET "/api/sessions/$id/changes/diff?path=bin.dat" "Host: 127.0.0.1" ||
    fail "${name}_binary/no_answer" "the binary diff did not answer"
  response="$(answer "${name}_binary")"
  expect_status "${name}_binary" "$response" 200
  body="$(cat "$WORK/responses/${name}_binary.body")"
  printf '%s\n' "$body" | grep -qF 'Binary files /dev/null and b/bin.dat differ' ||
    fail "${name}_binary/summary" "the binary file was not summarised: $body"
  assertions=$((assertions + 1))
  size="$(wc -c <"$WORK/responses/${name}_binary.body")"
  counted="$(tr -d '\000' <"$WORK/responses/${name}_binary.body" | wc -c)"
  [ "$size" = "$counted" ] || fail "${name}_binary/nul" "a NUL byte reached the answer"
  assertions=$((assertions + 1))

  # 4. A file past the cap: at most 256 KB, and the marker names what git really printed.
  fetch "${name}_large" GET "/api/sessions/$id/changes/diff?path=big.txt" "Host: 127.0.0.1" ||
    fail "${name}_large/no_answer" "the large diff did not answer"
  response="$(answer "${name}_large")"
  expect_status "${name}_large" "$response" 200
  size="$(wc -c <"$WORK/responses/${name}_large.body")"
  [ "$size" -le 262144 ] || fail "${name}_large/cap" "the answer is $size bytes, past the cap"
  assertions=$((assertions + 1))
  counted="$(git -C "$repo" diff --no-ext-diff --no-textconv --no-renames --no-color "$base" "$tip" -- big.txt | wc -c)" ||
    fail "${name}/git" "git diff did not work in $repo"
  [ "$counted" -gt 262144 ] || fail "${name}_large/fixture" "the fixture's patch is only $counted bytes"
  assertions=$((assertions + 1))
  marker="$(tail -1 "$WORK/responses/${name}_large.body")"
  case "$marker" in
    *'diff is '"$counted"' bytes'*) ;;
    *) fail "${name}_large/marker" "the marker does not name git's $counted bytes: $marker" ;;
  esac
  assertions=$((assertions + 1))

  # 5. A traversal and an unchanged path: the same 404, and neither reaches git.
  for attempted in '..%2Fetc%2Fpasswd' '%2Fetc%2Fpasswd' 'keep.txt'; do
    label="${name}_miss_$(printf '%s' "$attempted" | tr -c 'a-zA-Z0-9' '_')"
    fetch "$label" GET "/api/sessions/$id/changes/diff?path=$attempted" "Host: 127.0.0.1" ||
      fail "$label/no_answer" "a refused path did not answer"
    response="$(answer "$label")"
    expect_status "$label" "$response" 404
    expect_code "$label" "$response" not_found
    if grep -qF 'root:' "$WORK/responses/$label.body"; then
      fail "$label/leak" "the answer carried a file's contents"
    fi
    assertions=$((assertions + 1))
  done

  # 6. The worktree gone: the summary's own `409 no_worktree`, which is the fact a client already knows how to
  # read — never a 500 from a git asked about a directory that is not there.
  rm -rf "$wt"
  fetch "${name}_gone" GET "/api/sessions/$id/changes/diff?path=a.txt" "Host: 127.0.0.1" ||
    fail "${name}_gone/no_answer" "the gone-worktree diff did not answer"
  response="$(answer "${name}_gone")"
  expect_status "${name}_gone" "$response" 409
  expect_code "${name}_gone" "$response" no_worktree
  body="$(cat "$WORK/responses/${name}_gone.body")"
  printf '%s\n' "$body" | grep -qF 'resume' ||
    fail "${name}_gone/sentence" "the sentence names no next step: $body"
  assertions=$((assertions + 1))

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: spec item 12's rules 2 and 4, and the first route in this build whose work
# **writes to the project repository**. One real repository under a temp projects root and a `_ping`-only socket
# (no daemon, which is item 12's own shape — "all git work for review and merge runs on the host"), a session
# whose worktree the provisioner took back and this case re-makes with the step's own command.
#
# The two update paths rule 4 names are measured **separately**, because they differ in what moves: a detached
# checkout makes the target unchecked-out (`git rev-parse main` moves, the checkout's file does not appear), and
# the ordinary checkout is then restored so the fast-forward moves the operator's working tree too. Every ref this
# case accepts is compared with `git rev-parse` run by the case, so the artifact cannot pass by agreeing with its
# own arithmetic, and the four refusals are asserted as status **and** code with the target unmoved across them.
case_merge() {
  local name=case_merge response body id base tip tip2 tip3 main wt
  # Two statements, not one, for the reason `case_changes` gives: in a single `local` every right-hand side
  # expands before either assignment, so `repo="$projects/holosmith"` would read an unset `projects` under
  # `set -u`.
  local projects="$WORK/projects-merge"
  local repo="$projects/holosmith"
  # The guard comes first, before `stop_controller`, for the reason `case_worktree` gives: a skipped case that
  # stopped the server leaves the phase's own teardown with no pid to signal.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/merge.rs covers this)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-merge.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-merge.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-merge.sock" ] && break
    sleep 0.05
  done
  # `trunk` is in the list and not in the repository: the second `bad_target` fact and the ordinary shape of the
  # default `["main", "master"]` list, which names a branch half the machines do not have.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-merge.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n[merge]\ntargets = ["main", "trunk"]\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-merge.toml"
  start_controller "$WORK/config-merge.toml" "$WORK/data-merge"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-merge-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"

  wt="$projects/.worktrees/$id"
  # The step's own command, absolute paths, because `worktree add` resolves a relative one against the
  # repository — a fixture, not a re-implementation of the step.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "${name}/worktree" "git worktree add did not work for $wt"
  printf 'one\n' >"$wt/a.txt" || fail "${name}/write" "the session's file is not writable"
  git -C "$wt" add a.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"

  # 1. **The unchecked-out path**: rule 4's first arm. Detaching the project's checkout is what makes `main` a
  # ref no working tree holds, so the merge must move the ref and *nothing else* — an implementation that always
  # ran `git merge --ff-only` somewhere would move a working tree here.
  git -C "$repo" checkout --quiet --detach "$base" || fail "${name}/detach" "git checkout --detach did not work"
  fetch_body "${name}_unchecked" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_unchecked/no_answer" "POST /api/sessions/$id/merge did not answer"
  response="$(answer "${name}_unchecked")"
  expect_status "${name}_unchecked" "$response" 200
  expect_header "${name}_unchecked" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_unchecked.body")"
  printf '%s\n' "$body" | grep -qF "\"merged_commit\":\"$tip\"" ||
    fail "${name}_unchecked/commit" "the answer does not name the branch's tip: $body"
  assertions=$((assertions + 1))
  # A body with no `strategy` is `ff-only`, which is item 12's default rather than an echo of the request.
  printf '%s\n' "$body" | grep -qF '"strategy":"ff-only"' ||
    fail "${name}_unchecked/strategy" "the default strategy is not ff-only: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"target":"main"' ||
    fail "${name}_unchecked/target" "the answer names no target: $body"
  assertions=$((assertions + 1))
  check "${name}_unchecked/ref" "$tip" "$(git -C "$repo" rev-parse refs/heads/main)"
  # ... and the checkout did not move: it is still detached at the base and the agent's file is not in it.
  check "${name}_unchecked/checkout" "$base" "$(git -C "$repo" rev-parse HEAD)"
  if [ -e "$repo/a.txt" ]; then
    fail "${name}_unchecked/untouched" "the unchecked-out merge wrote into the detached checkout"
  fi
  assertions=$((assertions + 1))

  # 2. **The refusals that move nothing**, with the target compared across all of them. `squash` used to be one of
  # these (`422 unsupported`) and is a strategy, and `delete_session` left the list when built
  # it (its arm is `case_merge_guards`'s, because it needs a repository to delete from). What remains is the
  # parameter's own facts: two `bad_target`s and a fourth strategy word.
  main="$(git -C "$repo" rev-parse refs/heads/main)"
  for pair in '{"target":"nope"}|bad_target' '{"target":"trunk"}|bad_target' \
    '{"target":"main","strategy":"rebase"}|bad_strategy'; do
    fixture_body="${pair%|*}"
    fixture_code="${pair##*|}"
    label="${name}_refused_$fixture_code"
    label="$label$(printf '%s' "$fixture_body" | tr -c 'a-z0-9' '_')"
    fetch_body "$label" POST "/api/sessions/$id/merge" "$fixture_body" \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
      fail "$label/no_answer" "a refused merge did not answer"
    response="$(answer "$label")"
    expect_status "$label" "$response" 422
    expect_code "$label" "$response" "$fixture_code"
    expect_header "$label" "$response" "Content-Type" "application/json"
  done
  check "${name}_refused/unmoved" "$main" "$(git -C "$repo" rev-parse refs/heads/main)"

  # 3. **The ordinary path**: rule 4's second arm. `main` is checked out in the project's own checkout again, so
  # the fast-forward runs there and the operator's working tree moves with the ref.
  git -C "$repo" checkout --quiet main || fail "${name}/checkout" "git checkout main did not work"
  printf 'two\n' >"$wt/c.txt" || fail "${name}/write" "the session's second file is not writable"
  git -C "$wt" add c.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's second change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip2="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  fetch_body "${name}_checked" POST "/api/sessions/$id/merge" '{"target":"main","strategy":"ff-only"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_checked/no_answer" "the checked-out merge did not answer"
  response="$(answer "${name}_checked")"
  expect_status "${name}_checked" "$response" 200
  body="$(cat "$WORK/responses/${name}_checked.body")"
  printf '%s\n' "$body" | grep -qF "\"merged_commit\":\"$tip2\"" ||
    fail "${name}_checked/commit" "the answer does not name the second tip: $body"
  assertions=$((assertions + 1))
  check "${name}_checked/ref" "$tip2" "$(git -C "$repo" rev-parse refs/heads/main)"
  # The difference between the two update paths, measured: *this* time the file is on disk in the checkout.
  if [ ! -e "$repo/c.txt" ]; then
    fail "${name}_checked/working_tree" "the fast-forward did not move the checkout's working tree"
  fi
  assertions=$((assertions + 1))
  check "${name}_checked/clean" "" "$(git -C "$repo" status --porcelain)"

  # 4. **`target_dirty`**: the branch adds a file the checkout already holds untracked, so git refuses to
  # overwrite the operator's work. Nothing moves and the operator's file is untouched.
  printf 'three\n' >"$wt/d.txt" || fail "${name}/write" "the session's third file is not writable"
  git -C "$wt" add d.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's third change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip3="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  printf 'the operator\x27s work in progress\n' >"$repo/d.txt" ||
    fail "${name}/write" "the operator's file is not writable"
  fetch_body "${name}_dirty" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_dirty/no_answer" "the dirty merge did not answer"
  response="$(answer "${name}_dirty")"
  expect_status "${name}_dirty" "$response" 409
  expect_code "${name}_dirty" "$response" target_dirty
  body="$(cat "$WORK/responses/${name}_dirty.body")"
  printf '%s\n' "$body" | grep -qF 'nothing was merged' ||
    fail "${name}_dirty/sentence" "the sentence does not say nothing happened: $body"
  assertions=$((assertions + 1))
  check "${name}_dirty/ref" "$tip2" "$(git -C "$repo" rev-parse refs/heads/main)"
  check "${name}_dirty/operator_file" "the operator's work in progress" "$(cat "$repo/d.txt")"

  # ... and the same merge with the file out of the way lands, which is what makes the refusal the file's fault.
  rm -f "$repo/d.txt" || fail "${name}/rm" "the operator's file is not removable"
  fetch_body "${name}_retry" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_retry/no_answer" "the retried merge did not answer"
  response="$(answer "${name}_retry")"
  expect_status "${name}_retry" "$response" 200
  check "${name}_retry/ref" "$tip3" "$(git -C "$repo" rev-parse refs/heads/main)"

  # 5. **`not_fast_forward`**: the target moves on, so there is nothing to fast-forward to. Both refs and the
  # checkout are unchanged — "nothing was merged" measured rather than asserted from a sentence.
  printf 'the target\n' >"$repo/t.txt" || fail "${name}/write" "the target's file is not writable"
  git -C "$repo" add t.txt || fail "${name}/add" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet -m "the target moves on" ||
    fail "${name}/commit" "git commit did not work in $repo"
  main="$(git -C "$repo" rev-parse refs/heads/main)"
  fetch_body "${name}_behind" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_behind/no_answer" "the refused merge did not answer"
  response="$(answer "${name}_behind")"
  expect_status "${name}_behind" "$response" 409
  expect_code "${name}_behind" "$response" not_fast_forward
  body="$(cat "$WORK/responses/${name}_behind.body")"
  printf '%s\n' "$body" | grep -qF 'nothing was merged' ||
    fail "${name}_behind/sentence" "the sentence does not say nothing happened: $body"
  assertions=$((assertions + 1))
  check "${name}_behind/ref" "$main" "$(git -C "$repo" rev-parse refs/heads/main)"
  check "${name}_behind/branch" "$tip3" "$(git -C "$repo" rev-parse "agent/$id")"
  check "${name}_behind/checkout" "" "$(git -C "$repo" status --porcelain)"

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: the two strategies that make a commit, and rule 3's conflict, over **one**
# repository. It boots its own Docker run over its own projects root and data root for the reason `case_merge`
# does — a case here must own the repository it moves — and it re-makes the worktree the failed network step took
# back with the step's own command.
#
# The three phases are one session's history, in order, because that is the shape the operator's is:
#   * a **squash** of three commits is *one* commit whose parent is the old target and whose tree is the
#     branch's — the tree, because `git log --oneline` cannot tell one commit from one commit that lost a hunk;
#   * a **merge** of two more commits is *one* commit with two parents, the target and the branch's tip;
#   * a **conflict** on one path is a `409 conflict` whose body names it, with the target unmoved and the
#     checkout's status untouched.
# `<data>/merge` is measured empty after every one of them: rule 2 says the temporary worktree is removed
# afterwards, and "afterwards" includes a refusal.
case_merge_strategies() {
  local name=case_merge_strategies response body id base wt tip main squashed parents merge_dir
  # Two statements, not one, for the reason `case_changes` gives: in a single `local` every right-hand side
  # expands before either assignment, so `repo="$projects/holosmith"` would read an unset `projects` under
  # `set -u`.
  local projects="$WORK/projects-strategies"
  local data="$WORK/data-strategies"
  local repo="$projects/holosmith"
  merge_dir="$data/merge"
  # The guard comes first, before `stop_controller`, for the reason `case_worktree` gives.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/merge.rs covers this)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-strategies.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-strategies.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-strategies.sock" ] && break
    sleep 0.05
  done
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-strategies.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n[merge]\ntargets = ["main"]\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-strategies.toml"
  start_controller "$WORK/config-strategies.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-strategies-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"

  wt="$projects/.worktrees/$id"
  # The step's own command, absolute paths, because the failed network step took the
  # worktree back — a fixture, not a re-implementation of the step.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "${name}/worktree" "git worktree add did not work for $wt"
  for file in one two three; do
    printf '%s\n' "$file" >"$wt/$file.txt" || fail "${name}/write" "$file.txt is not writable"
    git -C "$wt" add "$file.txt" || fail "${name}/add" "git add did not work in $wt"
    git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the $file change" ||
      fail "${name}/commit" "git commit did not work in $wt"
  done
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"

  # 1. **`squash`**: three commits become one. The target's new commit has **one** parent, the old target, and the
  # branch's **tree** — one commit that lost a hunk is still one commit with one parent, so the tree is what has
  # to be compared.
  fetch_body "${name}_squash" POST "/api/sessions/$id/merge" '{"target":"main","strategy":"squash"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_squash/no_answer" "POST /api/sessions/$id/merge did not answer"
  response="$(answer "${name}_squash")"
  expect_status "${name}_squash" "$response" 200
  expect_header "${name}_squash" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_squash.body")"
  squashed="$(git -C "$repo" rev-parse refs/heads/main)" || fail "${name}/rev" "git rev-parse did not work"
  printf '%s\n' "$body" | grep -qF "\"merged_commit\":\"$squashed\"" ||
    fail "${name}_squash/commit" "the answer does not name where the target is: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"strategy":"squash"' ||
    fail "${name}_squash/strategy" "the answer does not name the strategy that ran: $body"
  assertions=$((assertions + 1))
  check "${name}_squash/count" "1" "$(git -C "$repo" rev-list --count "$base..refs/heads/main")"
  check "${name}_squash/parent" "$base" "$(git -C "$repo" rev-parse refs/heads/main^)"
  check "${name}_squash/tree" "$(git -C "$wt" rev-parse "agent/$id^{tree}")" \
    "$(git -C "$repo" rev-parse "refs/heads/main^{tree}")"
  # The working tree moved with the ref: the ordinary path.
  if [ ! -e "$repo/three.txt" ]; then
    fail "${name}_squash/working_tree" "the squash did not move the checkout's working tree"
  fi
  assertions=$((assertions + 1))
  check "${name}_squash/clean" "" "$(git -C "$repo" status --porcelain)"

  # 2. **`merge`**: two more commits on the branch, and the target gets a commit with **two** parents — the
  # squashed target and the branch's tip. This is the assertion `strategy:"merge"` exists for, and the one an
  # implementation that quietly fast-forwarded cannot pass.
  for file in four five; do
    printf '%s\n' "$file" >"$wt/$file.txt" || fail "${name}/write" "$file.txt is not writable"
    git -C "$wt" add "$file.txt" || fail "${name}/add" "git add did not work in $wt"
    git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the $file change" ||
      fail "${name}/commit" "git commit did not work in $wt"
  done
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  fetch_body "${name}_merge" POST "/api/sessions/$id/merge" '{"target":"main","strategy":"merge"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_merge/no_answer" "the merge did not answer"
  response="$(answer "${name}_merge")"
  expect_status "${name}_merge" "$response" 200
  body="$(cat "$WORK/responses/${name}_merge.body")"
  printf '%s\n' "$body" | grep -qF '"strategy":"merge"' ||
    fail "${name}_merge/strategy" "the answer does not name the strategy that ran: $body"
  assertions=$((assertions + 1))
  parents="$(git -C "$repo" rev-list --parents -n 1 refs/heads/main)" ||
    fail "${name}/rev" "git rev-list did not work"
  check "${name}_merge/parents" "$(git -C "$repo" rev-parse refs/heads/main) $squashed $tip" "$parents"
  check "${name}_merge/clean" "" "$(git -C "$repo" status --porcelain)"

  # 3. **The conflict**: one path touched on both sides. `409 conflict`, the path in the body's `conflicts`, the
  # target unmoved, the checkout's status untouched — and the temporary directory empty, because the abort *is*
  # the worktree's removal.
  printf 'the target\x27s line\n' >"$repo/f.txt" || fail "${name}/write" "f.txt is not writable in the repo"
  git -C "$repo" add f.txt || fail "${name}/add" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet -m "the target's line" ||
    fail "${name}/commit" "git commit did not work in $repo"
  printf 'the branch\x27s line\n' >"$wt/f.txt" || fail "${name}/write" "f.txt is not writable in the worktree"
  git -C "$wt" add f.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the branch's line" ||
    fail "${name}/commit" "git commit did not work in $wt"
  main="$(git -C "$repo" rev-parse refs/heads/main)" || fail "${name}/rev" "git rev-parse did not work"
  fetch_body "${name}_conflict" POST "/api/sessions/$id/merge" '{"target":"main","strategy":"merge"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_conflict/no_answer" "the conflicting merge did not answer"
  response="$(answer "${name}_conflict")"
  expect_status "${name}_conflict" "$response" 409
  expect_code "${name}_conflict" "$response" conflict
  body="$(cat "$WORK/responses/${name}_conflict.body")"
  printf '%s\n' "$body" | grep -qF '"conflicts":["f.txt"]' ||
    fail "${name}_conflict/paths" "the body does not name the conflicting path: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF 'nothing was merged' ||
    fail "${name}_conflict/sentence" "the sentence does not say nothing happened: $body"
  assertions=$((assertions + 1))
  check "${name}_conflict/unmoved" "$main" "$(git -C "$repo" rev-parse refs/heads/main)"
  check "${name}_conflict/checkout" "" "$(git -C "$repo" status --porcelain)"
  check "${name}_conflict/operator_file" "the target's line" "$(cat "$repo/f.txt")"

  # Rule 2's last sentence, measured after all three: `<data>/merge` exists and holds nothing. `find` rather than
  # an inference from a status code — a worktree left behind is exactly what an `ls` would show.
  if [ -d "$merge_dir" ]; then
    check "${name}/temporary" "0" "$(find "$merge_dir" -mindepth 1 | wc -l | tr -d ' ')"
  else
    fail "${name}/temporary" "the merge never made $merge_dir, so this case measured nothing"
  fi

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# `set_row_status <database> <id> <status>`: the one write a case makes by hand.
#
# A `running` row is what an **upgraded database** carries: the prompt route retired with the transcript, so nothing in
# this build moves a row there any more (ADR-0147), and the merge's rule-1 guard, the drain's wait and the reconcile
# still read the column. So the case writes it — with `sqlite3` from `python3`, the way `case_exit_classification`
# reads `expected_stop` out of the same file. The server's connection is in WAL, so a committed write from another
# process is what its next read sees. `tests/merge.rs` and `tests/drain.rs` plant the same row through the server's own
# table, which is why this shortcut is the gate's and not the code's.
set_row_status() {
  python3 - "$1" "$2" "$3" <<'PY'
import sqlite3, sys
connection = sqlite3.connect(sys.argv[1], timeout=5)
connection.execute("UPDATE sessions SET status = ?, status_reason = NULL WHERE id = ?",
                   (sys.argv[3], sys.argv[2]))
connection.commit()
connection.close()
PY
}

# the proof from the artifact: rule 1's two guards, and the delete that follows a landing, over its own repository,
# projects root and **data root** — `<data>/merge` is what a refused merge must not make and what a landing must
# leave empty — and its own `_ping` socket. Six arms, in the order each one needs:
#
#   * an untracked file in the session's own worktree is `409 dirty_worktree`, with the target, the branch and the
#     file untouched and no `<data>/merge` at all. The file is *untracked* on purpose: that is `changes::dirty`'s
#     definition of work, so the guard cannot be a `status --ignored` or an `ls-files --others`;
#   * the same file **ignored** by a committed `.gitignore` does not refuse — every build writes ignored files;
#   * a row whose turn is running is `409 session_running` (its one column written by hand), and the same row in
#     the `error` state its failed provision left **merges**: the negative half, which an `!= Idle` guard would
#     refuse;
#   * a squash **lands and answers rule 6's three keys**, and the row, the worktree and `agent/<id>` are still there
#     afterwards: a merge is neither a transition nor an event, and `delete_session` is not a field of this route
#     any more — a second request does the delete (ADR-0182);
#   * a body carrying `delete_session` is `422 bad_body`: the field is named only so it can be refused, because a
#     `200` that ignored it would tell the operator something happened that did not;
#   * the ordinary `DELETE` afterwards takes the row, the worktree and the branch — the same delete as any other,
#     and the one that measures "a landing and a delete are two requests".
case_merge_guards() {
  local name=case_merge_guards response body id id2 base wt wt2 tip main branch2
  # Two statements, not one, for the reason `case_changes` gives: in a single `local` every right-hand side expands
  # before either assignment, so `repo="$projects/holosmith"` would read an unset `projects` under `set -u`.
  local projects="$WORK/projects-guards"
  local data="$WORK/data-guards"
  local repo="$projects/holosmith"
  local db="$data/app.db"
  # The guard comes first, before `stop_controller`, for the reason `case_worktree` gives.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 for the `_ping` socket and the row write (tests/merge.rs covers both guards)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-guards.sock" || return 0
  stop_controller
  mkdir -p "$repo"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-guards.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-guards.sock" ] && break
    sleep 0.05
  done
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-guards.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n[merge]\ntargets = ["main"]\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-guards.toml"
  start_controller "$WORK/config-guards.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-guards-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"
  # The network step failed on the shim, which is what makes this boot possible at all; the row the merge route
  # reads must therefore not be `idle`. Asserting it here is what makes arm 4 a measurement of `error`.
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "${name}_row/status" "the failed provision did not leave the row in error: $body"
  assertions=$((assertions + 1))

  wt="$projects/.worktrees/$id"
  # The step's own command, absolute paths: the failed network step took the worktree back.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "$name/worktree" "git worktree add did not work for $wt"
  printf 'one\n' >"$wt/a.txt" || fail "${name}/write" "a.txt is not writable"
  git -C "$wt" add a.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  main="$(git -C "$repo" rev-parse refs/heads/main)" || fail "${name}/rev" "git rev-parse did not work"

  # 1. **`dirty_worktree`**: an untracked file in the session's own worktree. Nothing moves, the file is untouched,
  # and the sentence says what did not happen and what to do instead.
  printf 'still being written\n' >"$wt/wip.txt" || fail "${name}/write" "wip.txt is not writable"
  fetch_body "${name}_dirty" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_dirty/no_answer" "POST /api/sessions/$id/merge did not answer"
  response="$(answer "${name}_dirty")"
  expect_status "${name}_dirty" "$response" 409
  expect_code "${name}_dirty" "$response" dirty_worktree
  expect_header "${name}_dirty" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_dirty.body")"
  printf '%s\n' "$body" | grep -qF 'nothing was merged' ||
    fail "${name}_dirty/sentence" "the sentence does not say nothing happened: $body"
  assertions=$((assertions + 1))
  # The sentence is what an operator acts on next, so it has to name a commit and where to make it: the session's
  # terminal, because the sheet's prompt button retired with the prompt route (ADR-0147 D5). The needle is the next
  # step and not the word "commit": "uncommitted" contains that, so a bare-word guard stays green when the whole
  # next-step half is deleted (S1).
  printf '%s\n' "$body" | grep -qF "commit it in the session's terminal" ||
    fail "${name}_dirty/offer" "the sentence names no commit to make: $body"
  assertions=$((assertions + 1))
  check "${name}_dirty/ref" "$main" "$(git -C "$repo" rev-parse refs/heads/main)"
  check "${name}_dirty/branch" "$tip" "$(git -C "$repo" rev-parse "agent/$id")"
  check "${name}_dirty/file" "still being written" "$(cat "$wt/wip.txt")"
  if [ -e "$data/merge" ]; then
    fail "${name}_dirty/temporary" "a refused merge made $data/merge"
  fi
  assertions=$((assertions + 1))

  # 2. **An ignored file is not work.** A committed `.gitignore` and a log file: the guard is `changes::dirty`'s,
  # and dropping to `--ignored` or to `ls-files --others` would refuse here.
  printf '*.log\n' >"$wt/.gitignore" || fail "${name}/write" ".gitignore is not writable"
  git -C "$wt" add .gitignore || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "ignore the logs" ||
    fail "${name}/commit" "git commit did not work in $wt"
  printf 'noise\n' >"$wt/build.log" || fail "${name}/write" "build.log is not writable"
  rm -f "$wt/wip.txt" || fail "${name}/rm" "wip.txt is not removable"
  fetch_body "${name}_ignored" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_ignored/no_answer" "the merge of an ignored file did not answer"
  response="$(answer "${name}_ignored")"
  expect_status "${name}_ignored" "$response" 200
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  check "${name}_ignored/ref" "$tip" "$(git -C "$repo" rev-parse refs/heads/main)"

  # 3. **`session_running`**: the row's one column, written by hand, because a gate may not run a turn.
  set_row_status "$db" "$id" running || fail "${name}/row" "the row's status was not writable"
  fetch "${name}_running_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
    fail "${name}_running_row/no_answer" "GET /api/sessions/$id did not answer"
  body="$(cat "$WORK/responses/${name}_running_row.body")"
  printf '%s\n' "$body" | grep -qF '"status":"running"' ||
    fail "${name}_running_row/status" "the row is not running: $body"
  assertions=$((assertions + 1))
  fetch_body "${name}_running" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_running/no_answer" "the merge of a running session did not answer"
  response="$(answer "${name}_running")"
  expect_status "${name}_running" "$response" 409
  expect_code "${name}_running" "$response" session_running
  expect_header "${name}_running" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_running.body")"
  printf '%s\n' "$body" | grep -qF 'nothing was merged' ||
    fail "${name}_running/sentence" "the sentence does not say nothing happened: $body"
  assertions=$((assertions + 1))
  check "${name}_running/ref" "$tip" "$(git -C "$repo" rev-parse refs/heads/main)"
  if [ -e "$data/merge" ]; then
    fail "${name}_running/temporary" "a refused merge made $data/merge"
  fi
  assertions=$((assertions + 1))

  # 4. **The negative half**: the row back to the `error` its failed provision left, and the same request lands.
  # An `!= Idle` guard — which is how "not running" gets written by mistake — refuses exactly this row.
  set_row_status "$db" "$id" error || fail "${name}/row" "the row's status was not writable"
  printf 'two\n' >"$wt/extra.txt" || fail "${name}/write" "extra.txt is not writable"
  git -C "$wt" add extra.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "one more change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  fetch_body "${name}_error_row" POST "/api/sessions/$id/merge" '{"target":"main"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_error_row/no_answer" "the merge of an error row did not answer"
  response="$(answer "${name}_error_row")"
  expect_status "${name}_error_row" "$response" 200
  check "${name}_error_row/ref" "$tip" "$(git -C "$repo" rev-parse refs/heads/main)"

  # 5. **A squash lands and changes nothing about the row.** Rule 5's delete retired with its field (ADR-0182): a
  # landing is a merge, and a delete is the request after it. The branch is a non-ancestor of the target after a
  # squash, so nothing here could delete it but the delete that follows.
  printf 'three\n' >"$wt/third.txt" || fail "${name}/write" "third.txt is not writable"
  git -C "$wt" add third.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "a third change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  fetch_body "${name}_squash" POST "/api/sessions/$id/merge" \
    '{"target":"main","strategy":"squash"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_squash/no_answer" "the squash did not answer"
  response="$(answer "${name}_squash")"
  expect_status "${name}_squash" "$response" 200
  expect_header "${name}_squash" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_squash.body")"
  main="$(git -C "$repo" rev-parse refs/heads/main)" || fail "${name}/rev" "git rev-parse did not work"
  printf '%s\n' "$body" | grep -qF "\"merged_commit\":\"$main\"" ||
    fail "${name}_squash/commit" "the answer does not name where the target is: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"strategy":"squash"' ||
    fail "${name}_squash/strategy" "the answer does not name the strategy that ran: $body"
  assertions=$((assertions + 1))
  # Rule 6's answer, exactly: three keys.
  case "$body" in
    *'"merged_commit"'*'"target"'*'"strategy"'*'"kept"'*)
      fail "${name}_squash/keys" "the answer gained a key: $body"
      ;;
    *)
      assertions=$((assertions + 1))
      ;;
  esac
  # The squash's commit has the old target as its only parent and the tree of the commit this request landed —
  # the branch's work is in the target even though the branch's own commits are not.
  check "${name}_squash/tree" "$(git -C "$repo" rev-parse "$tip^{tree}")" \
    "$(git -C "$repo" rev-parse "refs/heads/main^{tree}")"
  # The row, the worktree and the branch are all still there: a merge deletes nothing.
  fetch "${name}_after_squash" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
    fail "${name}_after_squash/no_answer" "GET /api/sessions/$id did not answer"
  body="$(cat "$WORK/responses/${name}_after_squash.body")"
  case "$body" in
    *'"status":"deleting"'*) fail "${name}_after_squash/status" "a merge moved the row to deleting: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  [ -e "$wt" ] || fail "${name}_squash/worktree" "a merge removed the worktree"
  assertions=$((assertions + 1))
  check "${name}_squash/branch" "$tip" "$(git -C "$repo" rev-parse --verify --quiet "refs/heads/agent/$id")"

  # 6. **A body carrying `delete_session` is `bad_body`**, which is what this route answers for a request it cannot
  # make. It is checked here because the field used to be read, and a `200` for it would be silence.
  fetch_body "${name}_retired_field" POST "/api/sessions/$id/merge" \
    '{"target":"main","strategy":"squash","delete_session":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_retired_field/no_answer" "the retired-field merge did not answer"
  response="$(answer "${name}_retired_field")"
  expect_status "${name}_retired_field" "$response" 422
  expect_code "${name}_retired_field" "$response" bad_body

  # 7. **The ordinary delete**, which is the request that does remove it: the row, the worktree and the branch.
  fetch "${name}_deleted" DELETE "/api/sessions/$id" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_deleted/no_answer" "DELETE /api/sessions/$id did not answer"
  response="$(answer "${name}_deleted")"
  expect_status "${name}_deleted" "$response" 202
  body="$(cat "$WORK/responses/${name}_deleted.body")"
  case "$body" in
    *'"kept"'*) fail "${name}_deleted/kept" "the 202 still carries a keep-rule's answer: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  wait_for_gone "${name}_deleted_row" "$id"
  [ ! -e "$wt" ] || fail "${name}_deleted/worktree" "the delete left the worktree"
  assertions=$((assertions + 1))
  check "${name}_deleted/branch" "" "$(git -C "$repo" rev-parse --verify --quiet "refs/heads/agent/$id")"

  # 8. **A second session's own delete**, which is the same request over a row nothing landed on: the row goes and
  # the branch goes with it.
  fetch_body "${name}_create2" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-guards-2" ||
    fail "${name}_create2/no_answer" "the second create did not answer"
  response="$(answer "${name}_create2")"
  expect_status "${name}_create2" "$response" 202
  body="$(cat "$WORK/responses/${name}_create2.body")"
  id2="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id2" ] || fail "${name}_create2/id" "the second response names no id: $body"
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row2" GET "/api/sessions/$id2" "Host: 127.0.0.1" ||
      fail "${name}_row2/no_answer" "GET /api/sessions/$id2 did not answer"
    body="$(cat "$WORK/responses/${name}_row2.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$main\"" ||
    fail "${name}_row2/base" "the second row does not record the branch's base commit: $body"
  wt2="$projects/.worktrees/$id2"
  git -C "$repo" worktree add --quiet -b "agent/$id2" "$wt2" "$main" ||
    fail "${name}/worktree2" "git worktree add did not work for $wt2"
  printf 'four\n' >"$wt2/four.txt" || fail "${name}/write" "four.txt is not writable"
  git -C "$wt2" add four.txt || fail "${name}/add" "git add did not work in $wt2"
  git -C "$wt2" -c user.name=verify -c user.email=verify@example commit --quiet -m "the fourth change" ||
    fail "${name}/commit" "git commit did not work in $wt2"
  fetch "${name}_deleted2" DELETE "/api/sessions/$id2" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_deleted2/no_answer" "DELETE /api/sessions/$id2 did not answer"
  expect_status "${name}_deleted2" "$(answer "${name}_deleted2")" 202
  wait_for_gone "${name}_deleted2_row" "$id2"
  check "${name}_deleted2/branch" "" "$(git -C "$repo" rev-parse --verify --quiet "refs/heads/agent/$id2")"

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: a real push into a **bare repository under `$WORK`**, and every refusal
# around it. The remote is the story's own constraint made a measurement — it is on the host's filesystem and in
# no container's mount vector, so a `200` and a `git ls-remote` that names the branch is evidence that the
# **host** pushed, not a container and not a stub. `publish.remotes = []` is a second boot, because the disabled
# endpoint is a property of the process's config and not of a request.
#
# Its own projects root **and** its own data root, like the merge cases: two boots over one data root are the
# second arm, and `<data>` is where the session's own directory lives. The `[merge] targets` list is `["trunk"]`
# so the target refusal is reachable and distinct from the protected names — with the default list, `main` is
# protected first and the second fact could not be measured at all.
case_publish() {
  local name=case_publish response body id base wt tip first refs_before pushurl refusals arm
  # Two statements, not one, for the reason `case_changes` gives: in a single `local` every right-hand side
  # expands before either assignment, so `repo="$projects/holosmith"` would read an unset `projects` under
  # `set -u`.
  local projects="$WORK/projects-publish"
  local data="$WORK/data-publish"
  local repo="$projects/holosmith"
  local bare="$WORK/publish-remote.git"
  local config="$WORK/config-publish.toml"
  # The guard comes first, before `stop_controller`, for the reason `case_worktree` gives.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 for the `_ping` socket (tests/publish.rs covers the push and every refusal)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-publish.sock" || return 0
  stop_controller
  mkdir -p "$repo" || fail "$name/mkdir" "$repo is not creatable"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet --allow-empty \
    -m "the first commit" || fail "$name/git" "git commit did not work in $repo"
  base="$(git -C "$repo" rev-parse HEAD)" || fail "$name/git" "git rev-parse did not work in $repo"
  # The remote: a bare repository with no network, no daemon and no credential. `origin` is added by URL, so the
  # push is a real one and the refs git writes are the measurement.
  mkdir -p "$bare" || fail "$name/mkdir" "$bare is not creatable"
  git -C "$bare" init --quiet --bare || fail "$name/git" "git init --bare did not work in $bare"
  git -C "$repo" remote add origin "$bare" || fail "$name/git" "git remote add did not work in $repo"

  socket_pid="$(fake_docker_ping "$WORK/docker-publish.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-publish.sock" ] && break
    sleep 0.05
  done
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-publish.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n[merge]\ntargets = ["trunk"]\n[publish]\nremotes = ["origin"]\n' \
    "$owner" "$projects" "$WORK" >"$config"
  start_controller "$config" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-publish-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  body=""
  for _ in $(seq 1 100); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.1 ;;
      *) break ;;
    esac
  done
  printf '%s\n' "$body" | grep -qF "\"base_commit\":\"$base\"" ||
    fail "${name}_row/base" "the row does not record the branch's base commit: $body"
  assertions=$((assertions + 1))

  wt="$projects/.worktrees/$id"
  # The step's own command, absolute paths: the failed network step took the worktree back.
  git -C "$repo" worktree add --quiet -b "agent/$id" "$wt" "$base" ||
    fail "$name/worktree" "git worktree add did not work for $wt"
  printf 'one\n' >"$wt/a.txt" || fail "${name}/write" "a.txt is not writable"
  git -C "$wt" add a.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "the session's change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  first="$tip"
  # The remote starts with no branch at all, which is what makes the first assertion a creation.
  check "${name}/empty" "" "$(git -C "$bare" for-each-ref --format='%(refname)' refs/heads)"

  # 1. **The push.** Item 12's ordinary request: our branch, under its own name, on the remote. The answer is
  # exactly three keys — `touches_ci` is the changes view's and the warning is that story's, so a flag the route
  # never computed must not appear — and the commit it names is the branch's tip.
  fetch_body "${name}_push" POST "/api/sessions/$id/publish" '{"remote":"origin","confirm":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_push/no_answer" "POST /api/sessions/$id/publish did not answer"
  response="$(answer "${name}_push")"
  expect_status "${name}_push" "$response" 200
  expect_header "${name}_push" "$response" "Content-Type" "application/json"
  body="$(cat "$WORK/responses/${name}_push.body")"
  printf '%s\n' "$body" | grep -qF '"remote":"origin"' ||
    fail "${name}_push/remote" "the answer does not name the remote: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF "\"branch\":\"agent/$id\"" ||
    fail "${name}_push/branch" "the answer does not name the destination: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF "\"commit\":\"$tip\"" ||
    fail "${name}_push/commit" "the answer does not name the commit that was read: $body"
  assertions=$((assertions + 1))
  case "$body" in
    *touches_ci*) fail "${name}_push/keys" "the answer carries the changes view's flag: $body" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  check "${name}_push/ref" "$tip" "$(git -C "$bare" rev-parse "refs/heads/agent/$id")"
  # ... and the local branch did not move: a publish pushes and lands nothing.
  check "${name}_push/local" "$tip" "$(git -C "$repo" rev-parse "agent/$id")"

  # 2. **The destination is the remote's ref.** `branch:"pr/one"` creates *that* ref at the branch's tip and
  # leaves `agent/<id>` where it was; a build that read `branch` as a second local branch would push nothing.
  fetch_body "${name}_destination" POST "/api/sessions/$id/publish" \
    '{"remote":"origin","branch":"pr/one","confirm":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_destination/no_answer" "the destination publish did not answer"
  response="$(answer "${name}_destination")"
  expect_status "${name}_destination" "$response" 200
  body="$(cat "$WORK/responses/${name}_destination.body")"
  printf '%s\n' "$body" | grep -qF '"branch":"pr/one"' ||
    fail "${name}_destination/branch" "the answer does not name the destination ref: $body"
  assertions=$((assertions + 1))
  check "${name}_destination/ref" "$tip" "$(git -C "$bare" rev-parse refs/heads/pr/one)"
  if git -C "$repo" rev-parse --verify --quiet refs/heads/pr/one >/dev/null; then
    fail "${name}_destination/local" "the publish made a local branch called pr/one"
  fi
  assertions=$((assertions + 1))
  check "${name}_destination/ours" "$tip" "$(git -C "$bare" rev-parse "refs/heads/agent/$id")"

  # 3. **The request's refusals**, each with the remote's refs read before and after: a refused publish touches
  # nothing. `main` is protected; `trunk` is this machine's merge target (the config's list is `["trunk"]`, which
  # is what makes the second fact reachable at all); `upstream` is not configured; and `confirm:false` is a
  # request that said no.
  refs_before="$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"
  for arm in 'protected|{"remote":"origin","branch":"main","confirm":true}' \
    'target|{"remote":"origin","branch":"trunk","confirm":true}' \
    'remote|{"remote":"upstream","confirm":true}' \
    'confirm|{"remote":"origin","confirm":false}'; do
    refusals="${arm%%|*}"
    fetch_body "${name}_$refusals" POST "/api/sessions/$id/publish" "${arm#*|}" \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
      fail "${name}_$refusals/no_answer" "the $refusals publish did not answer"
    response="$(answer "${name}_$refusals")"
    expect_status "${name}_$refusals" "$response" 422
    body="$(cat "$WORK/responses/${name}_$refusals.body")"
    printf '%s\n' "$body" | grep -qF 'nothing was pushed' ||
      fail "${name}_$refusals/sentence" "the sentence does not say nothing happened: $body"
    assertions=$((assertions + 1))
  done
  expect_code "${name}_protected" "$(answer "${name}_protected")" protected_branch
  expect_code "${name}_target" "$(answer "${name}_target")" target_not_pushable
  expect_code "${name}_remote" "$(answer "${name}_remote")" bad_remote
  expect_code "${name}_confirm" "$(answer "${name}_confirm")" confirm_required
  check "${name}/refusals" "$refs_before" \
    "$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"

  # 4. **The remote's own refusal.** A second commit is published (the remote moves), the branch is then rewound,
  # and the same request is `409 push_rejected` — the remote has a commit this branch does not, which is exactly
  # what a force-push would overwrite. The remote's refs are unchanged afterwards, which is the whole of "never
  # force-pushes".
  printf 'two\n' >"$wt/b.txt" || fail "${name}/write" "b.txt is not writable"
  git -C "$wt" add b.txt || fail "${name}/add" "git add did not work in $wt"
  git -C "$wt" -c user.name=verify -c user.email=verify@example commit --quiet -m "a second change" ||
    fail "${name}/commit" "git commit did not work in $wt"
  tip="$(git -C "$wt" rev-parse HEAD)" || fail "${name}/head" "git rev-parse did not work in $wt"
  fetch_body "${name}_second" POST "/api/sessions/$id/publish" '{"remote":"origin","confirm":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_second/no_answer" "the second publish did not answer"
  response="$(answer "${name}_second")"
  expect_status "${name}_second" "$response" 200
  check "${name}_second/ref" "$tip" "$(git -C "$bare" rev-parse "refs/heads/agent/$id")"
  git -C "$wt" reset --hard --quiet "$first" || fail "${name}/reset" "git reset did not work in $wt"
  refs_before="$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"
  fetch_body "${name}_moved_on" POST "/api/sessions/$id/publish" '{"remote":"origin","confirm":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_moved_on/no_answer" "the rejected publish did not answer"
  response="$(answer "${name}_moved_on")"
  expect_status "${name}_moved_on" "$response" 409
  expect_code "${name}_moved_on" "$response" push_rejected
  body="$(cat "$WORK/responses/${name}_moved_on.body")"
  printf '%s\n' "$body" | grep -qF 'never force-pushes' ||
    fail "${name}_moved_on/sentence" "the sentence does not name the next step: $body"
  assertions=$((assertions + 1))
  check "${name}_moved_on/remote" "$refs_before" \
    "$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"
  check "${name}_moved_on/ref" "$tip" "$(git -C "$bare" rev-parse "refs/heads/agent/$id")"

  # 5. **The push is the host's own git, with the host's environment.** The server is booted with git's
  # `GIT_CONFIG_*` pair naming a `remote.origin.pushurl` for a **second** bare repository, so a push that inherits
  # the environment lands there and not at the URL the repository itself names. This is the arm that makes the
  # inheritance a measurement: `.env_clear()` on the push's command is the one change that would silently destroy
  # "the host's own git credentials" while every other arm stayed green (the other pushes go to a local path that
  # needs no credential at all), and under it this ref would appear in `$bare` and not in `$pushurl` — which is
  # exactly the pair asserted here.
  stop_controller
  pushurl="$WORK/publish-pushurl.git"
  mkdir -p "$pushurl" || fail "$name/mkdir" "$pushurl is not creatable"
  git -C "$pushurl" init --quiet --bare || fail "$name/git" "git init --bare did not work in $pushurl"
  refs_before="$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=remote.origin.pushurl GIT_CONFIG_VALUE_0="$pushurl" \
    start_controller "$config" "$data"
  fetch_body "${name}_environment" POST "/api/sessions/$id/publish" \
    '{"remote":"origin","branch":"env/one","confirm":true}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_environment/no_answer" "the environment publish did not answer"
  response="$(answer "${name}_environment")"
  expect_status "${name}_environment" "$response" 200
  check "${name}_environment/ref" "$first" "$(git -C "$pushurl" rev-parse refs/heads/env/one)"
  check "${name}_environment/not_the_url" "$refs_before" \
    "$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"

  # 6. **The disabled endpoint is the process's config**, so it is a third boot over the same data root: the key
  # names no remote, and the answer is `403 publish_disabled` — for the row that exists and for an id the table
  # does not hold, because an endpoint the config turned off answers before it reads a session.
  stop_controller
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-publish.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n[merge]\ntargets = ["trunk"]\n[publish]\nremotes = []\n' \
    "$owner" "$projects" "$WORK" >"$config"
  start_controller "$config" "$data"
  for disabled_id in "$id" 0123456789abcdef; do
    fetch_body "${name}_disabled_$disabled_id" POST "/api/sessions/$disabled_id/publish" \
      '{"remote":"origin","confirm":true}' \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
      fail "${name}_disabled/no_answer" "the disabled publish did not answer"
    response="$(answer "${name}_disabled_$disabled_id")"
    expect_status "${name}_disabled_$disabled_id" "$response" 403
    expect_code "${name}_disabled_$disabled_id" "$response" publish_disabled
  done
  check "${name}_disabled/remote" "$refs_before" \
    "$(git -C "$bare" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: four projects a create refuses, each with its own code before a row exists.
# Three are unsafe repository shapes; the fourth is the project's own file, which is not a repository shape at
# all — a `holosmith.toml` this build cannot read is refused with the file's own sentence and the line to edit
# (ADR-0189), and it belongs on this boot rather than a stub one because only a backend that mounts a repository
# reads that file. The checks are read on the create's own path, so what this case asserts is the 422 itself
# and the absence of everything a create would have left behind.
#
# It boots its own Docker run over its own projects root, because the run's server was started over a
# projects root with no repository at all and a case must own the state it asserts.
case_worktree_refusal() {
  local name=case_worktree_refusal response body pair project code
  local projects="$WORK/projects-refusal"
  # The guard comes first, before `stop_controller`, for the reason `case_worktree` gives: a skipped case that
  # stopped the server leaves the phase's own teardown with no pid to signal.
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/worktree.rs covers this)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$WORK/docker-refusal.sock" || return 0
  stop_controller

  # 1. A `.git` that is a file: a linked worktree's or a submodule checkout's shape.
  local linked="$projects/linked"
  mkdir -p "$linked"
  git -C "$linked" init --quiet || fail "$name/git" "git init did not work in $linked"
  mv "$linked/.git" "$linked/moved.git" || fail "$name/git" "the .git directory is not movable"
  printf 'gitdir: moved.git\n' >"$linked/.git" || fail "$name/git" "the .git file is not writable"
  # 2. A repository with submodules declared: the hooks they carry would live under `.git/modules`.
  local submodules="$projects/submodules"
  mkdir -p "$submodules"
  git -C "$submodules" init --quiet || fail "$name/git" "git init did not work in $submodules"
  printf '[submodule "dep"]\n\tpath = dep\n\turl = ../dep\n' >"$submodules/.gitmodules" ||
    fail "$name/git" ".gitmodules is not writable"
  # 3. `extensions.worktreeConfig`, which would let the agent write a per-worktree config.
  local configured="$projects/configured"
  mkdir -p "$configured"
  git -C "$configured" init --quiet || fail "$name/git" "git init did not work in $configured"
  git -C "$configured" config extensions.worktreeConfig true ||
    fail "$name/git" "extensions.worktreeConfig is not settable"
  # 4. The project's own file, and the one refusal whose sentence is not this build's static line: `recipe` is not
  # a key this build has, and the second line is the position the sentence has to name.
  local misspelt="$projects/misspelt"
  mkdir -p "$misspelt"
  git -C "$misspelt" init --quiet || fail "$name/git" "git init did not work in $misspelt"
  printf 'name = "misspelt"\nrecipe = "docker/Dockerfile"\n' >"$misspelt/holosmith.toml" ||
    fail "$name/file" "the project's own file is not writable"

  socket_pid="$(fake_docker_ping "$WORK/docker-refusal.sock")"
  for _ in $(seq 1 100); do
    [ -S "$WORK/docker-refusal.sock" ] && break
    sleep 0.05
  done
  # `min_free_gb = 1` because this machine's free space is not the case's subject, and `idle_stop_min = 0`
  # because this boot lasts a second and a sweeper would only be noise.
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndocker_host = "unix://%s/docker-refusal.sock"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$WORK" >"$WORK/config-refusal.toml"
  start_controller "$WORK/config-refusal.toml" "$WORK/data-refusal"

  for pair in "linked:git_not_directory" "submodules:submodules_present" \
    "configured:worktree_config_enabled" "misspelt:project_file"; do
    project="${pair%%:*}"
    code="${pair##*:}"
    fetch_body "${name}_$project" POST /api/sessions \
      "{\"project\":\"$project\",\"model\":\"claude-sonnet-4.5\",\"thinking\":\"high\"}" \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" \
      "Idempotency-Key: verify-refusal-$project" ||
      fail "${name}_$project/no_answer" "POST /api/sessions did not answer for $project"
    response="$(answer "${name}_$project")"
    expect_status "${name}_$project" "$response" 422
    expect_header "${name}_$project" "$response" "Content-Type" "application/json"
    body="$(cat "$WORK/responses/${name}_$project.body")"
    printf '%s\n' "$body" | grep -qF "\"code\":\"$code\"" ||
      fail "${name}_$project/code" "the answer is not $code: $body"
    assertions=$((assertions + 1))
    # The file's own sentence, with the position that fixes it, rather than a code the operator has to look up.
    if [ "$code" = project_file ]; then
      printf '%s\n' "$body" | grep -qF 'holosmith.toml:2:1: recipe: unknown key' ||
        fail "${name}_$project/sentence" \
          "the refusal is not the file's own sentence with the position that fixes it: $body"
      assertions=$((assertions + 1))
    fi
  done

  # Nothing was written. The list is the artifact's own answer, so a refused create that had inserted a row
  # would show up here; the directory check is the fourth acceptance line's other half.
  fetch "${name}_list" GET /api/sessions "Host: 127.0.0.1" ||
    fail "${name}_list/no_answer" "GET /api/sessions did not answer"
  body="$(cat "$WORK/responses/${name}_list.body")"
  printf '%s\n' "$body" | grep -qF '"sessions":[]' ||
    fail "${name}_list/empty" "a refused create wrote a session: $body"
  assertions=$((assertions + 1))
  if [ -d "$projects/.worktrees" ]; then
    fail "${name}/worktrees" "a refused create made a worktree directory: $projects/.worktrees"
  fi
  assertions=$((assertions + 1))

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
}

# the proof from the artifact: a machine that cannot run Docker sessions refuses *at startup*, with
# one sentence that names the fix, and binds nothing.
#
# The case points `docker_host` at a socket that cannot exist, so it is deterministic on every machine —
# including one with a running daemon, which is what a case that waited for "no docker here" would depend
# on. It boots nothing that serves, so it needs no `start_controller`: exit code, stderr, and no banner.
# The broker's real-daemon case: server::serve binds one 0700/0600 socket, creates a session, a proxy, a network and a
# companion through the semantic interface and cleans them all through it.
case_broker_daemon() {
  # daemon-only: the broker's semantic Docker calls and its own socket are facts about a real daemon
  local name=case_broker_daemon
  if ! command -v docker >/dev/null 2>&1; then
    skip 'SKIP %s: no docker CLI\n' "$name"
    return 0
  fi
  if ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  local out="$WORK/responses/$name.out"
  if ! cargo test -p holosmith-broker --test broker_daemon -- --nocapture >"$out" 2>&1; then
    fail "$name/test" "the broker daemon case failed: $(tail -20 "$out")"
  fi
  assertions=$((assertions + 1))
}

# The fixture companion project on a real daemon: the project's own `holosmith.toml` declares two companions, the
# broker builds both images, starts both containers on the session network with their own aliases, and removes them.
case_companions() {
  # daemon-only: the fixture companion project builds, starts and removes real containers on the daemon
  local name=case_companions
  if ! command -v docker >/dev/null 2>&1; then
    skip 'SKIP %s: no docker CLI\n' "$name"
    return 0
  fi
  if ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  local out="$WORK/responses/$name.out"
  if ! cargo test -p holosmith-broker --test broker_daemon fixture_companion_project \
    -- --nocapture >"$out" 2>&1; then
    fail "$name/test" "the fixture companion daemon case failed: $(tail -20 "$out")"
  fi
  assertions=$((assertions + 1))
}

# The runtime and device catalogues: machine config maps logical runtimes, each project file maps its own devices,
# the broker resolves them (with a fake Docker runtime list and device filesystem, so no daemon is needed), and doctor
# --quick prints the missing mapping and absent-device lines as information for a project that requests them — never as
# failures, because quick is the unit's ExecStartPre and the deploy preflight.
case_runtime_device_catalogues() {
  local name=case_runtime_device_catalogues root="$WORK/runtime-device-case"
  local out="$WORK/responses/$name.out" device
  rm -rf "$root"
  mkdir -p "$root/projects/demo" || fail "$name/mkdir" "could not create $root"
  install -d -m 0755 "$root/data" || fail "$name/mkdir" "could not create $root/data"
  device="$root/missing-device"
  printf 'name = "demo"\ndockerfile = "docker/Dockerfile"\n\n[devices]\nesp32 = { path = "%s", gid = 993, projects = ["demo"] }\n\n[session]\nruntime = "sysbox"\ndevices = ["esp32", "camera"]\n' \
    "$device" >"$root/projects/demo/holosmith.toml" ||
    fail "$name/project" "could not write the project file"
  printf 'backend = "stub"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s/no-such.sock"\nmin_free_gb = 1\n\n[runtimes]\nsysbox = "sysbox-runc"\n' \
    "$root/data" "$root/projects" "$root" >"$WORK/config-runtime-device.toml" ||
    fail "$name/config" "could not write the config"
  chmod 0644 "$WORK/config-runtime-device.toml" || fail "$name/chmod" "could not set the config to 0644"

  "$artifact" doctor --quick --config "$WORK/config-runtime-device.toml" \
    >"$out" 2>&1 || true
  grep -q '^runtime: ' "$out" ||
    fail "$name/doctor/runtime" "doctor printed no runtime catalogue line: $(cat "$out")"
  grep -q 'sysbox' "$out" ||
    fail "$name/doctor/runtime_name" "doctor did not name the configured logical runtime: $(cat "$out")"
  grep -q '^device: info: .*esp32.*not present' "$out" ||
    fail "$name/doctor/device" "doctor did not report the absent mapped device: $(cat "$out")"
  grep -q '^device: info: project `demo` requests device `camera`' "$out" ||
    fail "$name/doctor/unknown" "doctor did not report the unmapped logical device: $(cat "$out")"
  if grep -Eq '^(runtime|device): fail:' "$out"; then
    fail "$name/doctor/quick_failure" "doctor --quick failed a catalogue line: $(cat "$out")"
  fi
  assertions=$((assertions + 5))

  # The broker's pure policy suite through the fake runtime list/device filesystem: sysbox selection becomes
  # `--runtime sysbox-runc`, ESP32 becomes `--device`/`--group-add`, an absent mapped device creates without
  # device flags and reports the name, and unknown/restricted devices and runtimes are refused.
  if ! cargo test -p holosmith-broker --test broker_fake logical_runtime_and_device_catalogues \
    -- --nocapture >"$WORK/$name.broker" 2>&1; then
    fail "$name/broker" "the broker catalogue case failed: $(tail -20 "$WORK/$name.broker")"
  fi
  assertions=$((assertions + 1))

  rm -rf "$root" "$WORK/config-runtime-device.toml" "$WORK/$name.broker"
  return 0
}

case_docker_preflight() {
  local name=case_docker_preflight status=0
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\ndocker_host = "unix://%s/absent.sock"\ndata_root = "%s/data-docker"\nprojects_root = "%s/docker-projects"\nmin_free_gb = 1\n' \
    "$owner" "$WORK" "$WORK" "$WORK" >"$WORK/config-docker.toml"
  chmod 0644 "$WORK/config-docker.toml"
  # `--admin-dir` like every other boot in this run: a case must never bind the machine's own
  # `/data/run/drain.sock`, and the refusal this case measures happens before any socket is bound.
  "${artifact%/*}/holosmith-controller" --config "$WORK/config-docker.toml" --port 0 --data-dir "$WORK/data-docker" \
    --admin-dir "$WORK/data/run" \
    >"$WORK/$name.out" 2>"$WORK/$name.err" || status=$?
  check "$name/exit" 1 "$status"
  if grep -q '^control_listen ' "$WORK/$name.err"; then
    fail "$name/banner" "a refused startup printed a banner: $(cat "$WORK/$name.err")"
  fi
  assertions=$((assertions + 1))
  # The four lines that depend on nothing the pre-flight decides are printed **before** it (ADR-0168), so this refusal
  # names the build, the config and the data root it is about, and a capture of it is never empty: the two arms
  # `wait_for_banner` reads are "nothing at all", which is now a boot that never got past its config, and "lines and no
  # banner", which names the last line. Ordered, not merely present: the header is the first four lines.
  local header
  header="$(sed -n '1,4p' "$WORK/$name.err")"
  case "$header" in
    "log "*"holosmith "*"config "*"data_root "*) assertions=$((assertions + 1)) ;;
    *)
      fail "$name/header" \
        "a refused startup did not print the four header lines before the pre-flight: $(cat "$WORK/$name.err")"
      ;;
  esac
  # No migration either: the preflight runs before the database is opened, so a machine that cannot run
  # sessions does not get one (the review of this story found the order was the other way round).
  if [ -f "$WORK/data-docker/app.db" ]; then
    fail "$name/database" "a refused startup created the database: $WORK/data-docker"
  fi
  assertions=$((assertions + 1))
  # The sentence names the failing part and one fix. With the sibling broker beside the artifact, the controller
  # starts it and the broker reports the unreachable daemon; a boot with no sibling broker reports the broker itself.
  local line
  line="$(grep 'docker: ' "$WORK/$name.err" | tail -n 1 || true)"
  [ -n "$line" ] ||
    fail "$name/sentence" "no docker sentence in the refusal: $(cat "$WORK/$name.err")"
  case "$line" in
    *"start the broker"*"data root"*)
      assertions=$((assertions + 1))
      ;;
    *"Docker daemon is unreachable"*"start the daemon"*"docker_host"*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/fix" "the sentence names no fix: $line"
      ;;
  esac
}

# the `--quick`, from the shipped artifact, on a machine that needs no daemon: six checks that are the
# preflight's own (`docker`, `git`, `disk` — and `merge`, V2's trial), and four doctor adds (`systemd`,
# `tailscale`, `ports`, `database`). The daemon is a `_ping` socket this case answers, so the docker
# line is deterministic on every machine — including one with a real daemon — which is `case_docker_preflight`'s
# determinism applied to a passing run. Three runs, each one a different fact:
#
#   1. a machine that passes: exit 0, one line per check, and the two `unknown` lines this machine must have
#      (no systemd, no `tailscaled`) — ADR-0054's rule that "not measured" is not "broken";
#   2. a held control port, bound by a python listener this case starts after the first run: `ports` fails
#      with the sentence that names what to stop, and the exit code is 1 — `ExecStartPre`'s whole point;
#   3. `docker_host` at a socket that cannot exist: the `docker` line carries **the same sentence** `serve`
#      refuses with (`case_docker_preflight` asserts that half) and the other checks still print, because a
#      machine missing one thing must be fixable in one round trip.
#
# `tests/doctor.rs` is where every check's arms are driven over shims, including the ones no gate machine can
# produce (a logged-out Tailscale, a git 2.37, an image running another pi).
case_doctor_quick() {
  local name=case_doctor_quick root="$repo_root/target/verify-doctor-$$"
  local sock="$WORK/docker-doctor-quick.sock" bin="$root/bin"
  local status line dictation_port closed_port
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer `_ping` (tests/doctor.rs covers every check)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$sock" || return 0
  rm -rf "$root"
  install -d -m 0755 "$root/data" "$bin" || fail "$name/mkdir" "could not create the fixture tree"
  cat >"$bin/docker" <<'SHIM'
#!/bin/sh
if [ "${1:-}" = "-H" ]; then shift 2; fi
case "$*" in
  *compose*version*) printf 'Docker Compose version v5.6.1\n'; exit 0 ;;
esac
exit 1
SHIM
  chmod 0755 "$bin/docker"
  socket_pid="$(fake_docker_ping "$sock")"
  for _ in $(seq 1 100); do [ -S "$sock" ] && break; sleep 0.05; done
  [ -S "$sock" ] || fail "$name/socket" "the fake daemon socket never appeared"
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:0"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s"\nmin_free_gb = 1\n' \
    "$owner" "$root/data" "$root/projects" "$sock" >"$WORK/config-doctor-quick.toml"
  chmod 0644 "$WORK/config-doctor-quick.toml"

  status=0
  PATH="$bin:$PATH" "$artifact" doctor --quick --config "$WORK/config-doctor-quick.toml" \
    >"$WORK/$name.out" 2>"$WORK/$name.err" || status=$?
  [ "$status" -eq 0 ] ||
    fail "$name/exit" "doctor --quick exited $status on a passing machine: $(cat "$WORK/$name.out" "$WORK/$name.err")"
  grep -qx 'doctor: quick' "$WORK/$name.out" ||
    fail "$name/header" "the report does not name its depth: $(cat "$WORK/$name.out")"
  grep -q '^doctor: 7 findings: 7 pass, 0 fail, 0 unknown, 0 info$' "$WORK/$name.out" ||
    fail "$name/tally" "the report is not seven passes: $(cat "$WORK/$name.out")"
  for word in compose docker git merge disk database archive; do
    grep -q "^$word: pass: " "$WORK/$name.out" ||
      fail "$name/$word" "$word did not pass: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  grep -q '^database: pass: .*no database' "$WORK/$name.out" ||
    fail "$name/database" "a fresh data root is not a pass: $(cat "$WORK/$name.out")"
  for word in sysbox tailscale ports perms systemd; do
    if grep -q "^$word: " "$WORK/$name.out"; then
      fail "$name/absent/$word" "quick printed a removed check '$word': $(cat "$WORK/$name.out")"
    fi
    assertions=$((assertions + 1))
  done
  if grep -q '^dictation: ' "$WORK/$name.out"; then
    fail "$name/dictation/disabled" "disabled dictation printed a line: $(cat "$WORK/$name.out")"
  fi
  assertions=$((assertions + 1))

  # A daemon that cannot answer: one failure whose sentence names the fix, and the rest still printed.
  printf 'owner = "%s"\nbackend = "docker"\ndocker_host = "unix://%s/absent.sock"\ndata_root = "%s"\nprojects_root = "%s"\nmin_free_gb = 1\n' \
    "$owner" "$root" "$root/data" "$root/projects" >"$WORK/config-doctor-absent.toml"
  status=0
  PATH="$bin:$PATH" "$artifact" doctor --quick --config "$WORK/config-doctor-absent.toml" \
    >"$WORK/$name.absent.out" 2>&1 || status=$?
  check "$name/absent/exit" 1 "$status"
  line="$(grep '^docker: fail: ' "$WORK/$name.absent.out" || true)"
  [ -n "$line" ] || fail "$name/absent/line" "an absent daemon is not a failure: $(cat "$WORK/$name.absent.out")"
  case "$line" in
    *docker_host* | *"start"*daemon*) assertions=$((assertions + 1)) ;;
    *) fail "$name/absent/sentence" "the failure names no fix: $line" ;;
  esac
  for word in compose docker git merge disk database archive; do
    grep -q "^$word: " "$WORK/$name.absent.out" ||
      fail "$name/absent/$word" "one failure hid the $word line: $(cat "$WORK/$name.absent.out")"
    assertions=$((assertions + 1))
  done

  # Enabled dictation: a missing model is info in quick, a present 0600 model is a pass, and --full reports a
  # backend mismatch and an unreachable route without needing a real daemon.
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:0"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s"\nmin_free_gb = 1\n\n[dictation]\nenabled = true\n' \
    "$owner" "$root/data" "$root/projects" "$sock" >"$WORK/config-doctor-dictation.toml"
  status=0
  PATH="$bin:$PATH" "$artifact" doctor --quick --config "$WORK/config-doctor-dictation.toml" \
    >"$WORK/$name.dictation.missing.out" 2>&1 || status=$?
  check "$name/dictation/missing/exit" 0 "$status"
  line="$(grep '^dictation: info: ' "$WORK/$name.dictation.missing.out" || true)"
  [ -n "$line" ] || fail "$name/dictation/missing" "a missing model is not info in quick: $(cat "$WORK/$name.dictation.missing.out")"
  case "$line" in
    *"$root/data/dictation/model.bin"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/dictation/missing/path" "the missing-model line does not name the model path: $line" ;;
  esac
  case "$line" in
    *'enabled = false'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/dictation/missing/fix" "the missing-model line names no off switch: $line" ;;
  esac

  install -d -m 0700 "$root/data/dictation" || fail "$name/dictation/dir" "could not create the dictation model directory"
  printf 'x' >"$root/data/dictation/model.bin" || fail "$name/dictation/model" "could not write the model fixture"
  chmod 0600 "$root/data/dictation/model.bin"
  status=0
  PATH="$bin:$PATH" "$artifact" doctor --quick --config "$WORK/config-doctor-dictation.toml" \
    >"$WORK/$name.dictation.present.out" 2>&1 || status=$?
  check "$name/dictation/present/exit" 0 "$status"
  grep -q '^dictation: pass: .*model.bin.*1 bytes' "$WORK/$name.dictation.present.out" ||
    fail "$name/dictation/present" "a present model is not a pass: $(cat "$WORK/$name.dictation.present.out")"
  assertions=$((assertions + 1))

  dictation_port="$(free_port)" || fail "$name/dictation/port" "could not ask the kernel for a dictation status port"
  python3 - "$dictation_port" >"$root/dictation-status.log" 2>&1 <<'PY' &
import http.server, json, sys
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/api/dictation":
            body = json.dumps({"available": True, "backend": "cpu"}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()
    def log_message(self, *args):
        pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
PY
  extra_pid=$!
  for _ in $(seq 1 100); do
    python3 -c 'import socket,sys; s=socket.create_connection(("127.0.0.1",int(sys.argv[1])),timeout=0.2); s.close()' "$dictation_port" >/dev/null 2>&1 && break
    sleep 0.05
  done
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:%s"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s/absent.sock"\nmin_free_gb = 1\n\n[dictation]\nenabled = true\ngpu = "vulkan"\n' \
    "$owner" "$dictation_port" "$root/data" "$root/projects" "$root" >"$WORK/config-doctor-dictation-full.toml"
  PATH="$bin:$PATH" "$artifact" doctor --full --config "$WORK/config-doctor-dictation-full.toml" \
    >"$WORK/$name.dictation.full.out" 2>&1 || true
  line="$(grep '^dictation: fail: ' "$WORK/$name.dictation.full.out" || true)"
  [ -n "$line" ] || fail "$name/dictation/full/mismatch" "a backend mismatch is not a fail line: $(cat "$WORK/$name.dictation.full.out")"
  case "$line" in
    *'[dictation] gpu = "vulkan"'*compose.vulkan.yaml*dictation-vulkan*cpu*)
      assertions=$((assertions + 1))
      ;;
    *) fail "$name/dictation/full/sentence" "the mismatch does not name the config, overlay, target and backend: $line" ;;
  esac
  kill "$extra_pid" 2>/dev/null || true
  wait "$extra_pid" 2>/dev/null || true
  extra_pid=""
  closed_port="$(free_port)" || fail "$name/dictation/closed-port" "could not ask the kernel for a closed port"
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:%s"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s/absent.sock"\nmin_free_gb = 1\n\n[dictation]\nenabled = true\ngpu = "off"\n' \
    "$owner" "$closed_port" "$root/data" "$root/projects" "$root" >"$WORK/config-doctor-dictation-unknown.toml"
  PATH="$bin:$PATH" "$artifact" doctor --full --config "$WORK/config-doctor-dictation-unknown.toml" \
    >"$WORK/$name.dictation.unknown.out" 2>&1 || true
  line="$(grep '^dictation: unknown: ' "$WORK/$name.dictation.unknown.out" || true)"
  [ -n "$line" ] || fail "$name/dictation/full/unknown" "an unreachable status route is not unknown: $(cat "$WORK/$name.dictation.unknown.out")"
  case "$line" in
    *'[dictation] gpu = "off"'*'not a verdict'*) assertions=$((assertions + 1)) ;;
    *) fail "$name/dictation/full/unknown/sentence" "the unknown line does not name the gpu and verdict: $line" ;;
  esac

  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
  rm -rf "$root"
}

# the stored tool key and the machine's Linear configuration, measured by `doctor --full` and by nothing else: the three
# answers a rotation can leave behind — no key stored, a key the tool's host refuses, and a key it accepts — and the two
# the second line has — a `[linear] mcp` mode with no key to spend, and one with a key — with no real key, no internet,
# no daemon and no python3.
#
# The TLS client is a process (`openssl s_client`), so a stand-in on `PATH` answers it: one bounded read of the
# request the probe writes, then a canned HTTP answer this case rewrites between the runs. That is
# `case_mcp_proxy_request`'s pattern, and it is the only way this gate can measure the check at all — the real host
# needs the internet and a key issued in Linear's own settings. What it proves is the five finding sentences and
# that a stored key is what makes the probe happen; what it cannot prove is that Linear accepts a real key, which is
# the by-hand step AGENTS.md records. The stand-in also **counts** its `s_client` calls, which is how the `linear` line
# is proved to make no request of its own: the one probe in a run with a key stored is `tool-key`'s, and a run with no
# key never starts the client at all.
#
# The lines are asserted rather than the exit code: the daemon question fails here by design (`backend = "stub"` with
# a socket nothing listens on), so a `--full` run has one real failure in it whatever this check says. Faking a daemon
# to make the tally green would be inventing a machine rather than measuring one.
case_doctor_tool_key() {
  local name=case_doctor_tool_key root="$repo_root/target/verify-doctor-tool-key-$$"
  local config="$WORK/config-doctor-tool-key.toml" shim="$root/bin" capture="$root/request.bin"
  local linear_config="$WORK/config-doctor-linear.toml" calls="$root/s_client.calls"
  local key='lin_api_verify_rotated' accepted_line line linear_line calls_made
  rm -rf "$root"
  # `install -d -m 0755` and `-m 0700` for `case_doctor_quick`'s reason: this shell's umask leaves directories wider
  # than a machine's fixed layout, so each fixture directory carries its own mode.
  install -d -m 0755 "$root/data" || fail "$name/data" "could not create $root/data"
  install -d -m 0700 "$root/data/secrets" || fail "$name/secrets" "could not create the secrets directory"
  install -d -m 0755 "$shim" || fail "$name/shim" "could not create $shim"
  cat >"$shim/openssl" <<'SH'
#!/bin/sh
# Stand in for `openssl`, twice: `version` is what doctor's notification finding reads (it has to stay a pass, or this
# case would be measuring two checks), and `s_client` is the TLS client the probe spawns. One bounded read rather than
# a read-until-EOF, because the probe deliberately keeps our stdin open exactly as a forward does; the request is far
# below PIPE_BUF and written in one `write_all`, so one read returns all of it. Every `s_client` call is counted, so a
# check that made a request of its own would show up as a second line here.
case "$1" in
  version) printf 'OpenSSL 3.0.13 30 Jan 2024\n'; exit 0 ;;
esac
printf 's_client\n' >>"$CALLS"
dd bs=8192 count=1 of="$CAPTURE" 2>/dev/null
cat "$ANSWER"
SH
  chmod 0755 "$shim/openssl"
  printf 'HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n' >"$root/answer-401"
  printf 'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok' \
    >"$root/answer-200"

  # `role = "server"` (a hub is asked nothing about a tool key, and that arm is `src/doctor.rs`'s unit test),
  # `backend = "stub"` so nothing here can start a container, and a `docker_host` that answers nothing so the daemon
  # question fails cheaply and in the sentence it fails with on a machine that has no daemon.
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:0"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s/no-such.sock"\nmin_free_gb = 1\n' \
    "$owner" "$root/data" "$root/projects" "$root" >"$config"
  chmod 0644 "$config" || fail "$name/chmod" "could not set the config to 0644"
  # The same machine with a `[linear] mcp` mode, which is the second question `--full` asks about one credential: the
  # store is this case's, and only the mode differs. `readonly` rather than `write` so the endpoint the line names is the
  # read-only one — a sentence hardcoded to `/mcp` would be wrong on the half the operators choose.
  printf 'owner = "%s"\nbackend = "stub"\ncontrol_listen = "127.0.0.1:0"\ndata_root = "%s"\nprojects_root = "%s"\ndocker_host = "unix://%s/no-such.sock"\nmin_free_gb = 1\n\n[linear]\nmcp = "readonly"\n' \
    "$owner" "$root/data" "$root/projects" "$root" >"$linear_config"
  chmod 0644 "$linear_config" || fail "$name/chmod-linear" "could not set the linear config to 0644"
  : >"$calls"

  # 1. A store with no `[tools]` row: the MCP proxy's own 503 sentence, so a session's refusal and this line are one
  # spelling of one fact.
  printf '[providers]\n\n[sessions]\n' >"$root/data/secrets/keys.toml"
  chmod 0600 "$root/data/secrets/keys.toml"
  PATH="$shim:$PATH" ANSWER="$root/answer-200" CAPTURE="$capture" CALLS="$calls" \
    "$artifact" doctor --full --config "$config" \
    >"$WORK/$name.none.out" 2>&1 || true
  grep -q '^tool-key: unknown: ' "$WORK/$name.none.out" ||
    fail "$name/none" "a machine with no stored tool key is not an unknown line: $(cat "$WORK/$name.none.out")"
  assertions=$((assertions + 1))
  grep -q '^tool-key: unknown: .*no linear key is stored on this machine' "$WORK/$name.none.out" ||
    fail "$name/none/sentence" "the line is not the proxy's own sentence: $(grep '^tool-key: ' "$WORK/$name.none.out")"
  assertions=$((assertions + 1))
  grep -q '^tool-key: unknown: .*key set linear' "$WORK/$name.none.out" ||
    fail "$name/none/fix" "the line names no command that stores a key: $(grep '^tool-key: ' "$WORK/$name.none.out")"
  assertions=$((assertions + 1))

  # 2. A stored key the host refuses: a failure, the status in the sentence, and the command that replaces it.
  printf '[providers]\n\n[tools]\nlinear = "%s"\n\n[sessions]\n' "$key" >"$root/data/secrets/keys.toml"
  chmod 0600 "$root/data/secrets/keys.toml"
  rm -f "$capture"
  PATH="$shim:$PATH" ANSWER="$root/answer-401" CAPTURE="$capture" CALLS="$calls" \
    "$artifact" doctor --full --config "$config" \
    >"$WORK/$name.refused.out" 2>&1 || true
  grep -q '^tool-key: fail: ' "$WORK/$name.refused.out" ||
    fail "$name/refused" "a revoked key is not a failure: $(cat "$WORK/$name.refused.out")"
  assertions=$((assertions + 1))
  grep -q '^tool-key: fail: .*401' "$WORK/$name.refused.out" ||
    fail "$name/refused/status" "the failure does not name the status: $(grep '^tool-key: ' "$WORK/$name.refused.out")"
  assertions=$((assertions + 1))
  grep -q '^tool-key: fail: .*key set linear' "$WORK/$name.refused.out" ||
    fail "$name/refused/fix" "the failure names no fix: $(grep '^tool-key: ' "$WORK/$name.refused.out")"
  assertions=$((assertions + 1))
  # What the host was asked: the row's endpoint and host, and the stored key in the row's header — the probe spends
  # the key a session would, through the one request builder this build has.
  if [ -f "$capture" ]; then
    check "$name/request-line" "POST /mcp HTTP/1.1" "$(head -1 "$capture" | tr -d '\r')"
    grep -q '^Host: mcp.linear.app' "$capture" ||
      fail "$name/host" "the probe did not ask the row's host: $(head -c 400 "$capture")"
    assertions=$((assertions + 1))
    grep -q "^Authorization: Bearer $key" "$capture" ||
      fail "$name/key" "the probe did not spend the stored key: $(head -c 400 "$capture")"
    assertions=$((assertions + 1))
  else
    fail "$name/capture" "the stand-in TLS client was never started"
  fi

  # 3. A stored key the host accepts: the pass, naming the status, the endpoint and the host. It also names the mode,
  # and this fixture config has no `[linear]` section — so the artifact must say `off`, and that this machine
  # configures no session with it. A line claiming a session spends the key is false of a machine whose mode is the
  # default, which is what this case's config is.
  PATH="$shim:$PATH" ANSWER="$root/answer-200" CAPTURE="$capture" CALLS="$calls" \
    "$artifact" doctor --full --config "$config" \
    >"$WORK/$name.accepted.out" 2>&1 || true
  grep -q '^tool-key: pass: ' "$WORK/$name.accepted.out" ||
    fail "$name/accepted" "an accepted key is not a pass: $(cat "$WORK/$name.accepted.out")"
  assertions=$((assertions + 1))
  accepted_line="$(grep '^tool-key: pass: ' "$WORK/$name.accepted.out")"
  # `case` rather than a grep pattern: `[linear]` is a bracket expression to a regex, and this asserts the literal
  # words the line has to carry.
  for line in 200 'POST /mcp' mcp.linear.app '[linear] mcp is off'; do
    case "$accepted_line" in
      *"$line"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/accepted/name" "the pass does not name $line: $accepted_line" ;;
    esac
  done

  # 4. A `[linear] mcp` mode with no key stored: the machine is configured to do something it cannot do, so the line is
  # a **failure** and not an unknown — nothing here is unmeasured, and an operator reads the mode, the address every
  # session is pointed at, and the command that makes it work. It is also the run that proves the line makes **no
  # request**: no key is stored, so nothing may start the stand-in TLS client, and the capture file must not appear.
  printf '[providers]\n\n[sessions]\n' >"$root/data/secrets/keys.toml"
  chmod 0600 "$root/data/secrets/keys.toml"
  rm -f "$capture"
  : >"$calls"
  PATH="$shim:$PATH" ANSWER="$root/answer-200" CAPTURE="$capture" CALLS="$calls" \
    "$artifact" doctor --full --config "$linear_config" \
    >"$WORK/$name.linear-none.out" 2>&1 || true
  grep -q '^linear: fail: ' "$WORK/$name.linear-none.out" ||
    fail "$name/linear-none" \
      "a configured mode with no key is not a failure: $(cat "$WORK/$name.linear-none.out")"
  assertions=$((assertions + 1))
  linear_line="$(grep '^linear: fail: ' "$WORK/$name.linear-none.out" || true)"
  # `case` rather than a grep pattern: `[linear]` is a bracket expression to a regex, and these are the literal words the
  # line has to carry — the mode, the endpoint the session's own `mcp.json` names, the proxy's 503, and the two facts
  # about a session that make the mode worth having.
  for line in '[linear] mcp is readonly' 'http://mcp-proxy:8090/linear/mcp/readonly' \
    '503' 'no linear key is stored on this machine' 'key set linear' 'not marked error' 'Internet access off'; do
    case "$linear_line" in
      *"$line"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/linear-none/name" "the failure does not name '$line': $linear_line" ;;
    esac
  done
  calls_made="$(wc -l <"$calls" | tr -d ' ')"
  check "$name/linear-none/no_request" 0 "$calls_made"
  if [ -e "$capture" ]; then
    fail "$name/linear-none/capture" "the unmeasured line started the TLS client: $(head -c 400 "$capture")"
  fi
  assertions=$((assertions + 1))

  # 5. The same mode with a key stored: the pass, naming the mode and the endpoint, and **deferring** the key's validity
  # to `tool-key` — one probe of one key, which the call count is the proof of: the tool-key check is the only line that
  # asked the host.
  printf '[providers]\n\n[tools]\nlinear = "%s"\n\n[sessions]\n' "$key" >"$root/data/secrets/keys.toml"
  chmod 0600 "$root/data/secrets/keys.toml"
  : >"$calls"
  PATH="$shim:$PATH" ANSWER="$root/answer-200" CAPTURE="$capture" CALLS="$calls" \
    "$artifact" doctor --full --config "$linear_config" \
    >"$WORK/$name.linear-pass.out" 2>&1 || true
  grep -q '^linear: pass: ' "$WORK/$name.linear-pass.out" ||
    fail "$name/linear-pass" \
      "a configured mode with a key is not a pass: $(cat "$WORK/$name.linear-pass.out")"
  assertions=$((assertions + 1))
  linear_line="$(grep '^linear: pass: ' "$WORK/$name.linear-pass.out" || true)"
  for line in '[linear] mcp is readonly' 'http://mcp-proxy:8090/linear/mcp/readonly' 'tool-key'; do
    case "$linear_line" in
      *"$line"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/linear-pass/name" "the pass does not name '$line': $linear_line" ;;
    esac
  done
  calls_made="$(wc -l <"$calls" | tr -d ' ')"
  check "$name/linear-pass/one_request" 1 "$calls_made"

  # 6. `--quick` is the unit's `ExecStartPre` and asks none of it: a stored key, or a mode with no key, must not decide
  # whether a machine boots, so both checks are `--full`'s and the word list in `case_doctor_quick` stays what it was.
  PATH="$shim:$PATH" ANSWER="$root/answer-200" CAPTURE="$capture" CALLS="$calls" \
    "$artifact" doctor --quick --config "$linear_config" \
    >"$WORK/$name.quick.out" 2>&1 || true
  for line in tool-key linear; do
    if grep -q "^$line: " "$WORK/$name.quick.out"; then
      fail "$name/quick/$line" "--quick asked about $line: $(cat "$WORK/$name.quick.out")"
    fi
    assertions=$((assertions + 1))
  done
  rm -rf "$root"
}

# the floor on the two request paths that *start* work: item 14's "session creation and resume fail with 507
# below `min_free_gb`".
#
# The boot already refuses below the floor, so this case cannot simply be run on a small disk — a server
# that would refuse to start has no request path to measure. The stand-in is therefore a `df` on `PATH` that
# `cat`s a file this case rewrites (`deploy_machine_shims`' shape): the boot measures a healthy machine, one
# session is created on it, and then the answer is lowered so the floor can fire **while the server is up**.
#
# Three facts, and the third is the acceptance's "`doctor` reports the same measurement, so the two never
# disagree": the create answers 507 with the envelope's code and a sentence naming both numbers, a resume of a
# row that already exists answers the same, and `doctor --quick` over the *same* stand-in fails with the same two
# numbers. The row is created before the floor is crossed and is never touched by either refusal, which is item
# 14's fourth line — "only new starts are refused" — as far as a gate may measure it (`tests/disk.rs` measures
# a turn that settles mid-flight; this case only asserts the row is where it was).
#
# `backend = "docker"` for the predicate itself: `disk::guarded` asks the *run's* backend, and a stub run is not
# measured at all. The daemon is `fake_docker_ping`, so nothing here can start a container.
#
# It takes back what it made — its scratch root, its stand-in, its socket — and puts the shared boot back, like
# every other case that reboots the fixture.
case_disk_floor() {
  local name=case_disk_floor root="$WORK/disk-floor" body id response status line saved_path
  local healthy=500 short=5
  # The guard comes first and before `stop_controller`: a skipped case that stopped the server leaves the phase's own
  # teardown with no pid to signal (`case_changes`' note).
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer the docker preflight (tests/disk.rs covers both paths)\n' "$name"
    return 0
  fi
  unix_socket_fits "$name" "$root/docker.sock" || return 0
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/bin" "$root/data" "$root/projects/holosmith"
  # The stand-in: the two lines `df -P` promises, written by this case and read by the artifact's own reader.
  # Everything on `PATH` except `df` stays the machine's, which is what keeps the boot's other checks real.
  printf '%s\n' '#!/bin/sh' "cat $root/df-answer" >"$root/bin/df" ||
    fail "$name/stand_in" "could not write the df stand-in"
  chmod 0755 "$root/bin/df"
  disk_floor_answer "$root/df-answer" "$healthy"

  # A repository for the one create: `refuse_project` refuses a project that is not a plain checkout before any
  # row is written, and this case is about the floor rather than about that refusal.
  git -C "$root/projects/holosmith" init --quiet -b main || fail "$name/git" "git init did not work"
  git -C "$root/projects/holosmith" -c user.name=verify -c user.email=verify@example \
    commit --quiet --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"

  socket_pid="$(fake_docker_ping "$root/docker.sock")"
  for _ in $(seq 1 100); do
    [ -S "$root/docker.sock" ] && break
    sleep 0.05
  done
  [ -S "$root/docker.sock" ] || fail "$name/socket" "the fake daemon socket never appeared"

  # `min_free_gb` at its default rather than a case-specific number: the story's own "default 20", and the
  # sentence has to name it.
  printf 'owner = "%s"\nmax_live_sessions = 3\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\ndocker_host = "unix://%s/docker.sock"\nmin_free_gb = 20\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$root/data" "$root" >"$WORK/config-disk-floor.toml"

  saved_path="$PATH"
  export PATH="$root/bin:$PATH"
  start_controller "$WORK/config-disk-floor.toml" "$root/data"

  # 1. A create on a healthy machine, so there is a row for the resume below to be refused.
  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-disk-floor-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  # The row has to be out of `starting` before a resume may be asked for: the network step fails against the
  # `_ping` shim, which is `case_changes`' boot and leaves the row `error` — a state the resume accepts.
  body=""
  for _ in $(seq 1 200); do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*) sleep 0.05 ;;
      *) break ;;
    esac
  done
  expect_status "${name}_row" "$(answer "${name}_row")" 200
  printf '%s\n' "$body" | grep -q '"status":"error"' ||
    fail "${name}_row/state" "the row did not reach a resumable state: $body"
  assertions=$((assertions + 1))

  # 2. The floor is crossed under the running server, and only a new start is refused.
  disk_floor_answer "$root/df-answer" "$short"
  fetch_body "${name}_floor" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-disk-floor-2" ||
    fail "${name}_floor/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_floor")"
  expect_status "${name}_floor" "$response" 507
  expect_code "${name}_floor" "$response" disk_floor
  expect_header "${name}_floor" "$response" content-type "application/json"
  body="$(cat "$WORK/responses/${name}_floor.body")"
  # The sentence is the request's own: it names the free space, the floor and the machine, so an operator on a
  # phone knows how much to free. A sentence that named neither number would pass a status-only assertion.
  for line in "has $short GB free" "min_free_gb is 20" "$root/data" 'free some space'; do
    printf '%s\n' "$body" | grep -qF "$line" ||
      fail "${name}_floor/sentence" "the refusal does not name \"$line\": $body"
    assertions=$((assertions + 1))
  done

  # 3. The resume of the row that already exists is refused the same way, and the row is untouched: a refused
  # resume must not strand it in `starting`.
  fetch "${name}_resume" POST "/api/sessions/$id/resume" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$id/resume did not answer"
  response="$(answer "${name}_resume")"
  expect_status "${name}_resume" "$response" 507
  expect_code "${name}_resume" "$response" disk_floor
  fetch "${name}_after" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
    fail "${name}_after/no_answer" "GET /api/sessions/$id did not answer"
  body="$(cat "$WORK/responses/${name}_after.body")"
  printf '%s\n' "$body" | grep -q '"status":"error"' ||
    fail "${name}_after/state" "the refused resume moved the row: $body"
  assertions=$((assertions + 1))

  # 4. Everything else still answers, which is what "only new starts are refused" means from outside.
  fetch "${name}_list" GET /api/sessions "Host: 127.0.0.1" ||
    fail "${name}_list/no_answer" "GET /api/sessions did not answer"
  response="$(answer "${name}_list")"
  expect_status "${name}_list" "$response" 200
  body="$(cat "$WORK/responses/${name}_list.body")"
  printf '%s\n' "$body" | grep -qF "\"id\":\"$id\"" ||
    fail "${name}_list/missing" "the session list lost the row: $body"
  assertions=$((assertions + 1))
  # ...and no route other than the two that start work answers the floor's code.
  if grep -q disk_floor "$WORK/responses/${name}_list.http" "$WORK/responses/${name}_after.http"; then
    fail "${name}_list/floor" "a read answered the floor's code"
  fi
  assertions=$((assertions + 1))

  # 5. `doctor --quick` over the same stand-in: the same measurement, so the two cannot disagree.
  status=0
  "$artifact" doctor --quick --config "$WORK/config-disk-floor.toml" \
    >"$WORK/$name.doctor.out" 2>&1 || status=$?
  check "$name/doctor/exit" 1 "$status"
  line="$(grep '^disk: fail: ' "$WORK/$name.doctor.out" || true)"
  [ -n "$line" ] || fail "$name/doctor/line" "the floor is not a failure in the report: $(cat "$WORK/$name.doctor.out")"
  case "$line" in
    *"has $short GB free"*"min_free_gb is 20"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/doctor/sentence" "doctor does not name the numbers the refusal did: $line" ;;
  esac

  export PATH="$saved_path"
  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
  rm -rf "$root"
  # The shared boot comes back: the cases after this one talk to `$port` and to `$control_origin`, and a case
  # that stopped it and left `controller_pid` empty would make the next unguarded `stop_controller` a hard failure
  # (`case_delete_session`'s idiom, and `case_status` says why).
  stop_controller
  start_controller
}

# The two lines a POSIX `df -Pk` prints, with `gb` gigabytes free. `%%` because it is a printf format.
disk_floor_answer() {
  printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/mapper/root 1000000000 1 %s 1%% /\n' \
    "$(( $2 * 1024 * 1024 ))" >"$1"
}

# the per-session disk soft cap (spec item 14). One pass, over the shipped artifact, with the size a
# stand-in reports.
#
# The policy's interval is the spec's five minutes, so this case cannot wait for a tick — and `session_disk_soft_gb`
# is not the interval. What it does instead is let the watchdog's **first** pass do it: the pass after a restart
# waits for the boot's own re-provisioning to settle (ADR-0069 D6) and then measures, which is two seconds after a
# second `serve` rather than five minutes after the first. So the shape is: a session, idle, then a restart.
#
# Five measurements:
#
#   measured  the `du` stand-in logged its arguments and they name **that session's** `.worktrees/<id>` — not the
#             data root and not the projects root. This is the story's "a watchdog runs `du` on each live session's
#             worktree", and the only way a gate can see it: no worktree a gate can build is 10 GB, and a case
#             that set a small cap to avoid the stand-in would be measuring the size of a checkout.
#   stopped   the row is `stopped` with `status_reason: "disk_quota"` — the third acceptance bullet, which is the
#             row and not the event ("not `error`").
#   reported  the transition carries the reason on the stream, and the `error` event with `code: "disk_quota"` is
#             in the durable log beside it — the frame's kind on its `event:` line and the payload on its `data:`
#             line, read back out of a replay.
#   resumed   `POST …/resume` answers 202 and the row walks back to `idle`: "resumable after cleanup", measured. The
#             shim still reports 15 GB, and the session is not stopped again inside this case because the next pass
#             is five minutes away — which is the interval doing its job, not a hole.
#
# **The policy is measured here with no daemon at all, and that arm is the case's** (ADR-0188). The watchdog's
# candidate is an `idle` row carrying a worktree path, and a stub session records none — so the row is made `idle` by
# the create, and the two columns a container launch writes are the ones this case writes, `worktree` and the
# `base_commit` beside it. The restart is what orders that behind the boot's own pass: `reconcile` takes an `idle` row
# through `starting` and back to `idle`, and `Quota::settle` waits for no `starting` row before its first pass, so the
# pass this case reads is the one after the re-provisioning rather than a race with it. What only a daemon can add is
# the candidate's **provenance** — an `idle` row whose worktree a `docker run` recorded rather than one this case
# wrote — and that is the real arm's.
#
# `tests/quota.rs` covers both ladder rungs, the under-the-cap arm, an unmeasurable worktree, `session_disk_soft_gb = 0`
# and the arithmetic without a daemon, so a `SKIP` here is not the bug this case exists to catch.
case_disk_quota() {
  local name=case_disk_quota root="$repo_root/target/verify-quota-$$" image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local repo="$root/projects/holosmith" data="$root/data" database="$root/data/app.db" saved_path
  local response body id worktree head
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to write the row worktree column (tests/quota.rs covers both arms without one)\n' "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/bin" "$repo" || fail "$name/mkdir" "could not create $root"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"
  head="$(git -C "$repo" rev-parse HEAD)"

  # The stand-in: `du -sk -- <path>` answered with 15 GiB, and every question recorded. Everything on `PATH` except
  # `du` stays the machine's, which is what keeps the boot's other checks and git's work real. It is the real arm's
  # stand-in too, and here it is the whole of the measurement: no worktree a gate can build is 10 GB.
  {
    printf '#!/bin/sh\n'
    printf 'printf "%%s\\n" "$*" >> "%s"\n' "$root/du.log"
    printf 'printf "15728640\\t%%s\\n" "$3"\n'
  } >"$root/bin/du" || fail "$name/stand_in" "could not write the du stand-in"
  chmod 0755 "$root/bin/du"

  # `backend = "stub"`: no daemon, no container and no image, because the policy reads rows and the worktree column is
  # the one fact a launch would have put there. `session_disk_soft_gb` at the spec's own number (10, ADR-0069), and one
  # the shim's 15 GiB is over, rather than a case-specific one. It is deliberately *below* the shipped default of 40,
  # because a cap above the stand-in's answer would name a session that never crossed it (ADR-0107, ADR-0206).
  # `min_free_gb = 1` because the gate's `/tmp` is small and this case is not about the floor.
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "stub"\nprojects_root = "%s"\ndata_root = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\nsession_disk_soft_gb = 10\n' \
    "$owner" "$root/projects" "$data" >"$WORK/config-disk-quota.toml"

  saved_path="$PATH"
  export PATH="$root/bin:$PATH"
  start_controller "$WORK/config-disk-quota.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-disk-quota-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_idle_id "${name}_create" "$id"

  # The worktree, written rather than recorded: a launch puts the session's files and its branch's base commit on the
  # row (`sessions::Repo::set_worktree`) and a stub puts neither there (`Provisioned::Nothing`, ADR-0015), so those two
  # columns are this case's to make. The path holds a file, because a `du` of a path that is not there is the arm
  # `tests/quota.rs` owns and not this one.
  worktree="$root/projects/.worktrees/$id"
  mkdir -p "$worktree" || fail "$name/worktree" "could not create $worktree"
  printf 'the files a launch would have left here\n' >"$worktree/work.txt" ||
    fail "$name/worktree" "could not write in $worktree"
  python3 - "$database" "$id" "$worktree" "$head" <<'PY'
import sqlite3, sys
connection = sqlite3.connect(sys.argv[1])
# The two columns `Provisioned::Worktree` writes, and nothing else: the status is the build's own `idle`.
connection.execute("UPDATE sessions SET worktree = ?, base_commit = ? WHERE id = ?",
                   (sys.argv[3], sys.argv[4], sys.argv[2]))
connection.commit()
connection.close()
PY

  # The row as the API reports it, so the `du` argument asserted below is the row's column and not this case's
  # variable — and, after the restart, a column the boot's own re-provisioning left alone.
  fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
    fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
  body="$(cat "$WORK/responses/${name}_row.body")"
  worktree="$(printf '%s\n' "$body" | sed -n 's/.*"worktree":"\([^"]*\)".*/\1/p')"
  [ -n "$worktree" ] || fail "${name}_row/worktree" "the row names no worktree: $body"

  # The restart: the reconcile re-provisions the row and the watchdog's first pass waits for that and measures.
  stop_controller
  start_controller "$WORK/config-disk-quota.toml" "$data"
  wait_for_stopped_id "${name}_stopped" "$id"
  body="$(cat "$WORK/responses/${name}_stopped.body")"
  case "$body" in
    *'"status":"stopped"'*'"status_reason":"disk_quota"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stopped/reason" "the stopped row does not say why: $body"
      ;;
  esac

  # 1. The measurement: that session's own worktree, and not the data root.
  if grep -qF -- "-- $worktree" "$root/du.log" 2>/dev/null; then
    assertions=$((assertions + 1))
  else
    fail "${name}/measured" \
      "the watchdog did not measure $worktree: $(cat "$root/du.log" 2>/dev/null | sed -n '1,5p')"
  fi
  if grep -qF -- "-- $controller_data" "$root/du.log" 2>/dev/null ||
    { [ "$controller_data" != "$data" ] && grep -qF -- "-- $data" "$root/du.log" 2>/dev/null; }; then
    fail "${name}/data_root" "the watchdog measured the data root rather than the worktree: $(cat "$root/du.log")"
  fi
  assertions=$((assertions + 1))

  # 2. The transition, on the stream a client watches, with the reason the policy's own word.
  fetch_sse_until "${name}_stream" "/api/sessions/$id/events" '"reason":"disk_quota"' "Host: 127.0.0.1" ||
    fail "${name}_stream/no_answer" "GET /api/sessions/$id/events did not answer"
  response="$(answer "${name}_stream")"
  expect_status "${name}_stream" "$response" 200
  expect_header "${name}_stream" "$response" content-type "text/event-stream"
  body="$(cat "$WORK/responses/${name}_stream.body")"
  case "$body" in
    *'"from":"idle","to":"stopped","step":null,"reason":"disk_quota"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stream/transition" "the cap's transition is not in the stream: $body"
      ;;
  esac

  # 3. The event: `error`, with the code, the measured size and the cap — the story's second bullet.
  fetch_sse_until "${name}_event" "/api/sessions/$id/events" '"code":"disk_quota"' "Host: 127.0.0.1" ||
    fail "${name}_event/no_answer" "GET /api/sessions/$id/events did not answer"
  body="$(cat "$WORK/responses/${name}_event.body")"
  # On the stream the kind is the SSE frame's own `event:` line and the payload is the `data:` line, so the four
  # needles are the frame's shape rather than one JSON object: `type` is a page's field, not the frame's.
  for needle in 'event: error' '"code":"disk_quota"' '"size_kib":15728640' '"limit_gb":10'; do
    printf '%s\n' "$body" | grep -qF -- "$needle" ||
      fail "${name}_event/payload" "the event does not carry $needle: $body"
    assertions=$((assertions + 1))
  done
  # …and the one log line per stop an operator reading journald sees (the idle stop's own fourth bullet).
  grep -q "holosmith::quota: the session's worktree is over the disk cap and was stopped session=$id" \
    "$controller_err" ||
    fail "${name}/log" \
      "the watchdog wrote no line for $id: $(grep 'holosmith::quota' "$controller_err" | sed -n '1,5p')"
  assertions=$((assertions + 1))

  # 4. Resumable after cleanup: the operator frees space and asks for the session back.
  fetch "${name}_resume" POST "/api/sessions/$id/resume" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$id/resume did not answer"
  response="$(answer "${name}_resume")"
  expect_status "${name}_resume" "$response" 202
  expect_header "${name}_resume" "$response" content-type "application/json"
  wait_for_idle_id "${name}_resume" "$id"

  # The machine as it was found: this case's row and its scratch root go, and the shared boot comes back
  # (`case_disk_floor`'s idiom — a case that stopped it and left `controller_pid` empty fails the *next* `stop_controller`). The
  # row is the stub's, so there is no container and no network to take: `gate_sweep` and the trap own those.
  docker_session_id=""
  export PATH="$saved_path"
  rm -rf "$root"
  stop_controller
  start_controller

  # The real arm: the same cap over an `idle` row a **container launch** made, so what is measured is a worktree the
  # provisioner recorded rather than one this case wrote.
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1 &&
    docker image inspect "$image" >/dev/null 2>&1; then
    disk_quota_on_a_daemon "$name" "$image"
  else
    printf 'note %s: no Docker daemon with %s answers, so a worktree a launch recorded (the candidate provenance) was not measured (the cap, the row, the stream, the event, the line and the resume were)\n' \
      "$name" "$image"
  fi
}

# The real arm: the same pass over a session whose `idle` row is a container launch's, so the path the watchdog
# measures is the one the provisioner wrote from `Provisioned::Worktree` — the one fact the sandbox arm writes instead.
disk_quota_on_a_daemon() {
  local name="$1" image="$2"
  local root="$repo_root/target/verify-quota-$$"
  local repo="$root/projects/holosmith" data="$root/data" saved_path
  local response body id worktree
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/bin" "$repo" || fail "$name/mkdir" "could not create $root"
  git -C "$repo" init --quiet -b main || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "the first commit" || fail "$name/git" "git commit did not work"

  # The stand-in: `du -sk -- <path>` answered with 15 GiB, and every question recorded. Everything on `PATH` except
  # `du` stays the machine's, which is what keeps the boot's other checks and git's work real.
  {
    printf '#!/bin/sh\n'
    printf 'printf "%%s\\n" "$*" >> "%s"\n' "$root/du.log"
    printf 'printf "15728640\\t%%s\\n" "$3"\n'
  } >"$root/bin/du" || fail "$name/stand_in" "could not write the du stand-in"
  chmod 0755 "$root/bin/du"

  # `session_disk_soft_gb` at the spec's own number (10, ADR-0069), and one the shim's 15 GiB is over, rather than a
  # case-specific one. It is deliberately *below* the shipped default of 40, because a cap above the stand-in's
  # answer would name a session that never crossed it (ADR-0107, ADR-0206). `min_free_gb = 1` because
  # the gate's `/tmp` is small and this case is not about the floor.
  printf 'owner = "%s"\nmax_live_sessions = 2\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\nsession_disk_soft_gb = 10\n' \
    "$owner" "$root/projects" "$data" "$image" >"$WORK/config-disk-quota.toml"

  saved_path="$PATH"
  export PATH="$root/bin:$PATH"
  start_controller "$WORK/config-disk-quota.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-disk-quota-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_create")"
  expect_status "${name}_create" "$response" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_idle_docker "${name}_create" "$id"

  # The worktree the row recorded: the shim's arguments have to name this, not a path of the case's choosing.
  fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
    fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
  body="$(cat "$WORK/responses/${name}_row.body")"
  worktree="$(printf '%s\n' "$body" | sed -n 's/.*"worktree":"\([^"]*\)".*/\1/p')"
  [ -n "$worktree" ] || fail "${name}_row/worktree" "the row names no worktree: $body"

  # The restart: the reconcile re-provisions the row and the watchdog's first pass waits for that and measures.
  stop_controller
  start_controller "$WORK/config-disk-quota.toml" "$data"
  wait_for_stopped_id "${name}_stopped" "$id"
  body="$(cat "$WORK/responses/${name}_stopped.body")"
  case "$body" in
    *'"status":"stopped"'*'"status_reason":"disk_quota"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stopped/reason" "the stopped row does not say why: $body"
      ;;
  esac

  # 1. The measurement: that session's own worktree, and not the data root.
  if grep -qF -- "-- $worktree" "$root/du.log" 2>/dev/null; then
    assertions=$((assertions + 1))
  else
    fail "${name}/measured" \
      "the watchdog did not measure $worktree: $(cat "$root/du.log" 2>/dev/null | sed -n '1,5p')"
  fi
  if grep -qF -- "-- $controller_data" "$root/du.log" 2>/dev/null ||
    { [ "$controller_data" != "$data" ] && grep -qF -- "-- $data" "$root/du.log" 2>/dev/null; }; then
    fail "${name}/data_root" "the watchdog measured the data root rather than the worktree: $(cat "$root/du.log")"
  fi
  assertions=$((assertions + 1))

  # 2. The transition, on the stream a client watches, with the reason the policy's own word.
  fetch_sse_until "${name}_stream" "/api/sessions/$id/events" '"reason":"disk_quota"' "Host: 127.0.0.1" ||
    fail "${name}_stream/no_answer" "GET /api/sessions/$id/events did not answer"
  response="$(answer "${name}_stream")"
  expect_status "${name}_stream" "$response" 200
  expect_header "${name}_stream" "$response" content-type "text/event-stream"
  body="$(cat "$WORK/responses/${name}_stream.body")"
  case "$body" in
    *'"from":"idle","to":"stopped","step":null,"reason":"disk_quota"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_stream/transition" "the cap's transition is not in the stream: $body"
      ;;
  esac

  # 3. The event: `error`, with the code, the measured size and the cap — the story's second bullet.
  fetch_sse_until "${name}_event" "/api/sessions/$id/events" '"code":"disk_quota"' "Host: 127.0.0.1" ||
    fail "${name}_event/no_answer" "GET /api/sessions/$id/events did not answer"
  body="$(cat "$WORK/responses/${name}_event.body")"
  # On the stream the kind is the SSE frame's own `event:` line and the payload is the `data:` line, so the four
  # needles are the frame's shape rather than one JSON object: `type` is a page's field, not the frame's.
  for needle in 'event: error' '"code":"disk_quota"' '"size_kib":15728640' '"limit_gb":10'; do
    printf '%s\n' "$body" | grep -qF -- "$needle" ||
      fail "${name}_event/payload" "the event does not carry $needle: $body"
    assertions=$((assertions + 1))
  done
  # …and the one log line per stop an operator reading journald sees (the idle stop's own fourth bullet).
  grep -q "holosmith::quota: the session's worktree is over the disk cap and was stopped session=$id" \
    "$controller_err" ||
    fail "${name}/log" \
      "the watchdog wrote no line for $id: $(grep 'holosmith::quota' "$controller_err" | sed -n '1,5p')"
  assertions=$((assertions + 1))

  # 4. Resumable after cleanup: the operator frees space and asks for the session back.
  fetch "${name}_resume" POST "/api/sessions/$id/resume" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_resume/no_answer" "POST /api/sessions/$id/resume did not answer"
  response="$(answer "${name}_resume")"
  expect_status "${name}_resume" "$response" 202
  expect_header "${name}_resume" "$response" content-type "application/json"
  wait_for_idle_docker "${name}_resume" "$id"

  # The machine as it was found: this case's container and its scratch root go, and the shared boot comes back
  # (`case_disk_floor`'s idiom — a case that stopped it and left `controller_pid` empty fails the *next* `stop_controller`).
  docker rm --force "$(session_container_name "$id")" >/dev/null 2>&1 || true
  for proxy in egress key mcp pinned; do
    docker network disconnect --force "$(session_network_name "$id")" "$(proxy_container_name "$proxy")" >/dev/null 2>&1 || true
  done
  docker network rm "$(session_network_name "$id")" >/dev/null 2>&1 || true
  docker_session_id=""
  export PATH="$saved_path"
  rm -rf "$root"
  stop_controller
  start_controller
}

# An image-build failure that is not a verdict about the tree, measured with **no daemon and no network**.
#
# `docker/Dockerfile` fetches its pinned musl cross toolchain from musl.cc while the image builds, so a minute of that host
# being away is a build that failed. Recorded as a `FAIL`, that is a gate run which exits 1 and says the tree failed when
# the tree was never judged. The classification lives where the build's log is (`images::unanswered_fetch`, one signature
# per pinned download), the code is an image build's (`images::FETCH_UNANSWERED`, 4), and this case measures the facts that
# make them worth having through a `docker` stand-in whose `build` prints musl.cc gone (ADR-0111; the base recipe's npm
# install is `case_base_image_fetch`, ADR-0167):
#
#   exit      the run answers 4, not 1 — the code `unreachable` above is about.
#   sentence  the image phase's line names the fetch, says the tree is not what failed, and says no new image was
#             tagged; an operator reads a host that did not answer rather than a broken recipe.
#   nothing   exactly one build was asked for — the proxy, which the proxies need — and the run stopped there, so the
#             two product tags are the absent state `case_images` wants rather than one built from a half answer.
#
# It needs python3 (one `_ping` socket and a port), the shipped artifact and nothing else: no daemon answers, nothing
# is fetched, and the `docker` on `PATH` is the stand-in. A machine without python3 prints one SKIP rather than
# passing quietly.
case_image_fetch() {
  local name=case_image_fetch root="$repo_root/target/verify-fetch-$$"
  local bin="$root/bin" config="$root/config.toml" version status asked out
  rm -rf "$root"
  mkdir -p "$bin" "$root/projects/fixture/docker" "$root/data" || fail "$name/mkdir" "could not create $root"
  version="$("$artifact" version 2>/dev/null | sed -n 's/^version //p')"
  [ -n "$version" ] || fail "$name/version" "the artifact does not report a version"
  printf 'FROM holosmith-base:%s\nRUN echo fixture\n' "$version" >"$root/projects/fixture/docker/Dockerfile"
  printf 'owner = "%s"\nbackend = "stub"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "pi-agent:local"\nmin_free_gb = 1\n' \
    "$owner" "$root/projects" "$root/data" >"$config"
  chmod 0644 "$config"
  fake_pinned_fetch "$bin"
  asked="$root/docker.argv"
  : >"$asked"
  status=0
  # build-status: this case's subject is the build's own exit code 4 and the sentence it prints.
  PATH="$bin:$PATH" HS_FETCH_LOG="$asked" "$artifact" --config "$config" image build fixture --force \
    >"$root/out" 2>&1 || status=$?
  check "$name/exit" 4 "$status"
  out="$(cat "$root/out")"
  for needle in 'https://musl.cc/' 'did not answer' 'not a recipe or a tree that is wrong' 'no new image was tagged hs-fixture:'; do
    case "$out" in
      *"$needle"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/sentence" "the build failure does not name '$needle': $out" ;;
    esac
  done
  check "$name/builds" 1 "$(grep -c '^docker build ' "$asked" || true)"
  grep -q '^docker build -t hs-fixture:' "$asked" ||
    fail "$name/tag" "the single build did not target hs-fixture:…: $(cat "$asked")"
  assertions=$((assertions + 1))
  local helper_status=0 helper_said
  helper_said="$(unreachable "$name" "the build answered 4" 2>&1)" || helper_status=$?
  check "$name/unreachable/exit" 4 "$helper_status"
  case "$helper_said" in
    "UNREACHABLE $name"*) assertions=$((assertions + 1)) ;;
    *) fail "$name/unreachable/line" "the marker is not at column 0: $helper_said" ;;
  esac
  rm -rf "$root"
}

# The base recipe's own pinned install, one recipe further in: `npm install -g --omit=dev
# "@earendil-works/pi-coding-agent@<compose.yaml's HOLOSMITH_PI_VERSION>"` reaches npm's registry while the image builds, so a registry that is
# away is a build that never happened — `images::FETCH_UNANSWERED` again, the gate's own line again, and the sentence
# naming **that** host and what it serves rather than musl.cc and a toolchain (ADR-0167).
#
# No daemon and no network: a `docker` stand-in answers the architecture question, refuses every `image inspect` so the
# `--force` build is the one measured, and prints the shape BuildKit prints when that install fails. Two arms, and the
# second is what keeps the first from excusing a broken recipe:
#
#   registry  the request never got an answer (`EAI_AGAIN`), so the verb answers **4**, the sentence names
#             `registry.npmjs.org` and the pinned pi package and says the tree is not what is wrong, and the
#             toolchain's host is nowhere in it — the signature is per fetch, and the wrong host in the sentence is
#             what one signature for every fetch would produce.
#   version   the registry answering for a pinned version it does not have (`ETARGET`): this tree's pin is wrong, so
#             the same command answers **1** and its sentence is an ordinary failed build — the exit 4 above must never
#             be an excuse for it.
#
# Nothing here needs python3 or a daemon, so nothing can skip it but a missing artifact.
case_base_image_fetch() {
  local name=case_base_image_fetch root="$repo_root/target/verify-base-fetch-$$"
  local bin="$root/bin" pin version status said
  rm -rf "$root"
  mkdir -p "$bin" "$root/data" "$root/projects" || fail "$name/mkdir" "could not create $root"
  pin="$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)"
  [ -n "$pin" ] || fail "$name/pin" "compose.yaml's HOLOSMITH_PI_VERSION holds no version, so the stand-in's install names none"
  version="$("$artifact" version 2>/dev/null | sed -n 's/^version //p')"
  [ -n "$version" ] || fail "$name/version" "the artifact does not report a version"
  # 0644, for the mode config fixtures use: a config a redirect writes under this shell's umask is 0664. `data_root` is
  # this case's own, so the build's log and lock land under it.
  printf 'owner = "%s"\nbackend = "stub"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "holosmith-base:%s"\nmin_free_gb = 1\n' \
    "$owner" "$root/projects" "$root/data" "$version" >"$WORK/config-base-fetch.toml"
  chmod 0644 "$WORK/config-base-fetch.toml"
  fake_pinned_package_fetch "$bin"
  export HS_PIN_PI="$pin"

  # 1. A registry that did not answer: the code, and the sentence naming the right host.
  export HS_FETCH_ARM=registry
  status=0
  # build-status: the 4 is what this arm asserts, so `run_build` here would end the run instead of measuring it.
  PATH="$bin:$PATH" "$artifact" --config "$WORK/config-base-fetch.toml" image build --base --force \
    >"$WORK/$name.registry.log" 2>&1 || status=$?
  check "$name/registry/exit" 4 "$status"
  said="$(cat "$WORK/$name.registry.log")"
  for needle in 'registry.npmjs.org' 'the pinned pi package' 'did not answer' \
    'not a recipe or a tree that is wrong' "no new image was tagged holosmith-base:$version"; do
    case "$said" in
      *"$needle"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/registry/sentence" "the failure does not name '$needle': $said" ;;
    esac
  done
  # The other fetch's host is not named: a sentence carrying both would be one signature for every fetch, and an
  # operator reading a failed base build would be pointed at a host that recipe never reaches.
  case "$said" in
    *musl.cc*) fail "$name/registry/host" "the registry's failure names the toolchain's host: $said" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  # The build kept its log under the data root this case's config names, which is where the sentence points, and the
  # log carries npm's own classification — the fact the signature is anchored on, and the one the sentence has no room
  # for: its tail is the build's last line.
  [ -f "$root/data/images/holosmith-base.log" ] ||
    fail "$name/registry/log" "the build kept no log under $root/data/images: $said"
  assertions=$((assertions + 1))
  grep -q 'npm error code EAI_AGAIN' "$root/data/images/holosmith-base.log" ||
    fail "$name/registry/code" \
      "the build's log does not carry npm's own code for the request: $(tail -5 "$root/data/images/holosmith-base.log")"
  assertions=$((assertions + 1))

  # 2. The registry answering for a version it does not have: the tree's own pin, and the same command answers 1.
  export HS_FETCH_ARM=version
  status=0
  # build-status: this arm's fact is that the same command answers 1 and not 4, so the code is read here.
  PATH="$bin:$PATH" "$artifact" --config "$WORK/config-base-fetch.toml" image build --base --force \
    >"$WORK/$name.version.log" 2>&1 || status=$?
  check "$name/version/exit" 1 "$status"
  said="$(cat "$WORK/$name.version.log")"
  for needle in 'no new image was tagged' "holosmith-base:$version"; do
    case "$said" in
      *"$needle"*) assertions=$((assertions + 1)) ;;
      *) fail "$name/version/sentence" "the failure does not name '$needle': $said" ;;
    esac
  done
  grep -q 'npm error code ETARGET' "$root/data/images/holosmith-base.log" ||
    fail "$name/version/code" \
      "the build's log does not carry npm's own code for the rejection: $(tail -5 "$root/data/images/holosmith-base.log")"
  assertions=$((assertions + 1))
  case "$said" in
    *'did not answer'*)
      fail "$name/version/excused" \
        "a version the registry does not have is reported as a host that did not answer: $said"
      ;;
    *) assertions=$((assertions + 1)) ;;
  esac

  printf '%s: exit 4 for a registry that did not answer, exit 1 for a pin it does not have, no daemon and no network\n' \
    "$name"

  unset HS_FETCH_ARM HS_PIN_PI
  rm -rf "$root"
}

# The base and project images, built from the Dockerfiles this tree owns: the generic session base
# (`holosmith-base:<version>`) and this repository's own project recipe (`docker/Dockerfile`) through the real CLI
# path. The base arm removes the tag first and rebuilds it with `image build --base`; the project arm resolves
# this checkout as the project `holosmith` and runs `image build holosmith --force`. Both leave their images behind
# for the cases after this one.
#
# **The base arm deliberately omits `--force`.** `--force` passes `--no-cache`, and a classic-builder `--no-cache`
# build leaves no cache for the next one: the absent-base rebuilds in `case_project_image`,
# `case_project_image_failure` and `case_base_image_lazy` then rerun the apt and pi installs, which is minutes on a
# cold machine and was longer than a create wait in a Sysbox session. `--base --force` is measured by
# `case_base_image_lazy` and `case_base_image_fetch`; this arm only needs the tag absent, the labels current and the
# contents right, and a normal build supplies all three while leaving layers the later cases reuse.
case_images() {
  # daemon-only: real docker build layers and a container from each image
  local name=case_images root="$repo_root/target/verify-images-$$"
  local version tag pin sha base config status out marker
  local base_holder project projects data existing project_force
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (tests/images.rs builds a test tag)\n' "$name"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  mkdir -p "$root/data" "$root/projects" || fail "$name/mkdir" "could not create $root"
  version="$("$artifact" version 2>/dev/null | sed -n 's/^version //p')"
  tag="$("$artifact" version 2>/dev/null | sed -n 's/^git_tag //p')"
  pin="$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)"
  sha="$(sha256sum "$artifact" | cut -d' ' -f1)"
  [ -n "$version" ] && [ -n "$pin" ] && [ -n "$sha" ] ||
    fail "$name/version" "the artifact's version report is incomplete"
  base="holosmith-base:$version"
  config="$WORK/config-images.toml"
  printf 'owner = "%s"\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$root/data" "$base" >"$config"
  chmod 0644 "$config"

  # ---- base image: absent, rebuilt, labels and contents ----
  base_holder="$(tag_held_by "$base")"
  if [ -n "$base_holder" ]; then
    printf 'note %s/base: a foreign container (%s) is built from %s, so the base arm was not measured (the project image and its contents below were)\n' \
      "$name" "$base_holder" "$base"
  else
    timeout 120 docker image rm -f "$base" >/dev/null 2>&1 || true
    docker image inspect "$base" >/dev/null 2>&1 &&
      fail "$name/base/absent" "$base survived its removal"
    assertions=$((assertions + 1))
    status=0
    run_build "$name" "$root/base.log" "$artifact" --config "$config" image build --base || status=$?
    check "$name/base/exit" 0 "$status"
    docker image inspect "$base" >/dev/null 2>&1 ||
      fail "$name/base/present" "image build --base left no $base: $(tail -10 "$root/base.log")"
    assertions=$((assertions + 1))
    out="$(cat "$root/base.log")"
    case "$out" in
      *"built "*) assertions=$((assertions + 1)) ;;
      *) fail "$name/base/sentence" "the base build said neither built nor why: $out" ;;
    esac
    labels="$(docker image inspect --format '{{json .Config.Labels}}' "$base" 2>/dev/null | tr -d '\r')"
    for need in "\"org.holosmith.version\":\"$version\"" "\"org.holosmith.git-tag\":\"$tag\"" \
      "\"org.holosmith.pi-version\":\"$pin\"" "\"org.holosmith.binary-sha256\":\"$sha\""; do
      case "$labels" in
        *"$need"*) assertions=$((assertions + 1)) ;;
        *) fail "$name/base/labels" "base labels miss $need: $labels" ;;
      esac
    done
    case "$labels" in
      *org.holosmith.toolchains*) fail "$name/base/toolchains_label" "a removed toolchains label is on the base: $labels" ;;
      *) assertions=$((assertions + 1)) ;;
    esac
    # Contents, as a non-root uid neither the image's node user nor 0: pi at the pin, git, the extension present,
    # fd and rg present and working offline, and no compiler/vendor/cache/binary from this tree.
    out="$(docker run --rm --network none --user 1000:1000 --entrypoint sh "$base" -c '
      echo "uid=$(id -u)"
      echo "pi=$(pi --version 2>/dev/null)"
      echo "git=$(git --version >/dev/null 2>&1 && echo yes || echo no)"
      test -d /usr/local/lib/node_modules/pi-subagents && echo subagents=yes || echo subagents=no
      echo "fd=$(fd --version >/dev/null 2>&1 && echo yes || echo no)"
      echo "rg=$(rg --version >/dev/null 2>&1 && echo yes || echo no)"
      test -L /usr/local/bin/fd && echo fd-link=yes || echo fd-link=no
      scratch="$(mktemp -d)"
      printf "needle\n" > "$scratch/a.txt"
      mkdir -p "$scratch/sub"
      printf "needle\n" > "$scratch/sub/b.txt"
      printf "other\n" > "$scratch/c.txt"
      if [ "$(cd "$scratch" && fd -t f a.txt 2>/dev/null)" = "a.txt" ]; then echo fd-works=yes; else echo fd-works=no; fi
      if [ "$(cd "$scratch" && fd -t f b.txt 2>/dev/null)" = "sub/b.txt" ]; then echo fd-nested=yes; else echo fd-nested=no; fi
      if [ "$(cd "$scratch" && rg -l needle 2>/dev/null | sort | tr "\n" " ")" = "a.txt sub/b.txt " ]; then echo rg-works=yes; else echo rg-works=no; fi
      rm -rf "$scratch"
      command -v cargo >/dev/null 2>&1 && echo cargo=yes || echo cargo=no
      command -v rustc >/dev/null 2>&1 && echo rustc=yes || echo rustc=no
      command -v x86_64-linux-musl-gcc >/dev/null 2>&1 && echo musl=yes || echo musl=no
      for p in /opt/cargo-vendor /opt/npm-cache /.cargo/config.toml /usr/local/bin/holosmith; do
        test -e "$p" && echo "present=$p" || true
      done
    ' 2>/dev/null)" || fail "$name/base/run" "could not run in $base"
    case "$out" in *'uid=0'*) fail "$name/base/uid" "the image runs its command as root: $out" ;; esac
    for line in "pi=$pin" 'git=yes' 'subagents=yes' 'fd=yes' 'rg=yes' 'fd-link=yes' 'fd-works=yes' 'fd-nested=yes' 'rg-works=yes' 'cargo=no' 'rustc=no' 'musl=no'; do
      printf '%s\n' "$out" | grep -qxF "$line" ||
        fail "$name/base/content" "base image content does not answer '$line': $out"
      assertions=$((assertions + 1))
    done
    for p in /opt/cargo-vendor /opt/npm-cache /.cargo/config.toml /usr/local/bin/holosmith; do
      if printf '%s\n' "$out" | grep -qF "present=$p"; then
        fail "$name/base/absent" "base image carries $p: $out"
      fi
      assertions=$((assertions + 1))
    done
  fi

  # ---- this repository's own project image through the CLI path ----
  ln -s "$repo_root" "$root/projects/holosmith" || fail "$name/project/link" "could not link the checkout as the project"
  # Build the project image through the cache-allowed path a session's first create uses rather than
  # `--force`'s `--no-cache`: `image build` answers "already there" on an existing tag, so the old
  # tag is removed first and the BuildKit layer cache stays. A tag a container of the machine's holds
  # cannot be removed, so that arm keeps `--force` rather than disturbing the container.
  project_force=0
  for existing in $(docker image ls --format '{{.Repository}}:{{.Tag}}' 2>/dev/null |
    grep -E '^hs-holosmith:'); do
    if [ -n "$(tag_held_by "$existing")" ]; then project_force=1; continue; fi
    timeout 120 docker image rm -f "$existing" >/dev/null 2>&1 || true
  done
  status=0
  if [ "$project_force" -eq 1 ]; then
    run_build "$name" "$root/project.log" "$artifact" --config "$config" image build holosmith --force || status=$?
  else
    run_build "$name" "$root/project.log" "$artifact" --config "$config" image build holosmith || status=$?
  fi
  check "$name/project/exit" 0 "$status"
  project="$(docker image ls --format '{{.Repository}}:{{.Tag}}' 2>/dev/null | sed -n 's/^\(hs-holosmith:[0-9a-f]*\)$/\1/p' | head -1)"
  if [ -z "$project" ]; then
    project="$(repo_project_image_tag)"
  fi
  [ -n "$project" ] || fail "$name/project/tag" "image build holosmith left no hs-holosmith: tag: $(tail -10 "$root/project.log")"
  holosmith_project_image="$project"
  docker image inspect "$project" >/dev/null 2>&1 ||
    fail "$name/project/present" "the reported project tag $project is not on the daemon"
  assertions=$((assertions + 1))
  out="$(docker run --rm --network none --user "$(id -u):$(id -g)" --entrypoint sh "$project" -c '
    echo "pi=$(pi --version 2>/dev/null)"
    echo "git=$(git --version >/dev/null 2>&1 && echo yes || echo no)"
    echo "python3=$(python3 --version >/dev/null 2>&1 && echo yes || echo no)"
    echo "fd=$(fd --version >/dev/null 2>&1 && echo yes || echo no)"
    echo "rg=$(rg --version >/dev/null 2>&1 && echo yes || echo no)"
    echo "uid=$(id -u)"
  ' 2>/dev/null)" || fail "$name/project/run" "could not run in $project"
  for line in "pi=$pin" 'git=yes' 'python3=yes' 'fd=yes' 'rg=yes' "uid=$(id -u)"; do
    printf '%s\n' "$out" | grep -qxF "$line" ||
      fail "$name/project/content" "project image content does not answer '$line': $out"
    assertions=$((assertions + 1))
  done
  rm -rf "$root"
  start_controller
}

# The tag's name is a digest and nothing else's, so the case reads it back rather than composing it: `projectimage`
# is the one thing that may compose `hs-<project>:<digest>`, and a case that spelled it itself would be a second
# spelling of the rule.
project_image_tag() {
  docker image ls --format '{{.Repository}}:{{.Tag}}' 2>/dev/null |
    sed -n 's/^\(hs-recipe:[0-9a-f]*\)$/\1/p' | head -1
}

# repo_project_image_tag: this repository's own project image tag, from the one case that builds it or from the
# daemon's own image list when that case ran earlier.
repo_project_image_tag() {
  if [ -n "${holosmith_project_image:-}" ]; then
    printf '%s' "$holosmith_project_image"
    return 0
  fi
  docker image ls --format '{{.Repository}}:{{.Tag}}' 2>/dev/null |
    sed -n 's/^\(hs-holosmith:[0-9a-f]*\)$/\1/p' | head -1
}

# tag_held_by <image>: the name of a container **of the machine's** built from <image>, or nothing.
#
# A container pins the image its tag names — `docker image rm` refuses while one exists, `-f` or not, and being stopped
# is not being gone — so a tag with a container of the machine's on it is a tag this run cannot take away and put back.
# That is the one question the four cases that assert an absent product tag have to ask before they assert, and it is
# asked of the daemon rather than assumed (ADR-0186 D3).
#
# **All states, not only running ones**: the question is whether the tag can be removed, and a stopped container refuses
# it just as a running one does — `docker ps -a` and never `docker ps`. **This run's own containers do not count**: one
# carrying this run's `org.holosmith.gate.run` label was made by a boot of this run from the tag, and `tag_held_by`
# skips it.
#
# The tag's own image id decides, not the filter's answer alone: `ancestor=` is documented over the image *and* what was
# built from it on some daemons, and only the image the tag names is what `docker image rm` refuses over — a session in
# this repository's project image is built from the base and does not hold the base's tag.
tag_held_by() {
  local image="$1" id container
  id="$(docker image inspect --format '{{.Id}}' "$image" 2>/dev/null | tr -d '\r' || true)"
  [ -n "$id" ] || return 0
  local label
  for container in $(docker ps -a --format '{{.Names}}' --filter "ancestor=$image" 2>/dev/null || true); do
    label="$(docker inspect --format '{{index .Config.Labels "org.holosmith.gate.run"}}' "$container" 2>/dev/null | tr -d '\r' || true)"
    [ -z "$label" ] || continue
    [ "$(docker inspect --format '{{.Image}}' "$container" 2>/dev/null | tr -d '\r' || true)" = "$id" ] ||
      continue
    printf '%s' "$container"
    return 0
  done
}

# the tag follows the recipe the **project's own file** names, with no daemon and no container (ADR-0189).
#
# Three projects with two recipes' bytes between them, and the assertion is a comparison rather than a digest composed
# here: `moved`'s file names `docker/Other.Dockerfile`, whose bytes are `plain`'s `docker/Dockerfile`; `unmoved` has those
# same bytes at the default path and no file at all. So `moved`'s and `plain`'s tags must carry one digest, and
# `unmoved`'s must differ from it — which is exactly "the file was read" and "the default beside it was not". The
# two arms after that are the two ways a file changes the answer instead of the path: a `dockerfile` that names nothing
# runs the base image, and a key this build does not have is refused with the file's own sentence and position.
#
# `doctor --quick` is the reader because it prints one line per project at **both** depths, and its project lines are
# the resolver's: with no daemon they are `unknown` naming the tag, with one they are `info` or `pass` naming it, so the
# tag is the fact in every shape and this case needs no daemon either way. Nothing is booted and nothing is served.
case_project_file() {
  local name=case_project_file root="$WORK/recipe-file" projects digest_moved digest_plain digest_unmoved
  rm -rf "$root"
  projects="$root/projects"
  mkdir -p "$projects"/{moved/docker,plain/docker,unmoved/docker,absent,broken} ||
    fail "$name/mkdir" "could not create $projects"
  # `install -d -m 0755` for the data root, and 0644 for the config, as the machine's own layout uses: this shell's
  # umask leaves a redirect at 0664 and `mkdir -p` at 0775.
  install -d -m 0755 "$root/data" || fail "$name/mkdir" "could not create $root/data"
  # Two recipes' bytes, and the file's own bytes are not in the digest: the same bytes at another path are one tag.
  printf 'FROM holosmith-base:0.1.0\n' >"$projects/plain/docker/Dockerfile" ||
    fail "$name/recipe" "could not write the recipe"
  printf 'FROM holosmith-base:0.1.0\nRUN apt-get install -y make\n' >"$projects/unmoved/docker/Dockerfile" ||
    fail "$name/recipe" "could not write the recipe"
  cp "$projects/plain/docker/Dockerfile" "$projects/moved/docker/Other.Dockerfile" ||
    fail "$name/recipe" "could not write the moved recipe"
  cp "$projects/unmoved/docker/Dockerfile" "$projects/moved/docker/Dockerfile" ||
    fail "$name/recipe" "could not write the default recipe beside it"
  printf 'name = "moved"\ndockerfile = "docker/Other.Dockerfile"\n' >"$projects/moved/holosmith.toml" ||
    fail "$name/file" "could not write the project's file"
  printf 'name = "absent"\ndockerfile = "docker/NotWritten.Dockerfile"\n' >"$projects/absent/holosmith.toml" ||
    fail "$name/file" "could not write the project's file"
  printf 'name = "broken"\nrecipe = "docker/Dockerfile"\n' >"$projects/broken/holosmith.toml" ||
    fail "$name/file" "could not write the project's file"
  printf 'backend = "stub"\ndata_root = "%s"\nprojects_root = "%s"\nmin_free_gb = 1\n' \
    "$root/data" "$projects" >"$WORK/config-project-file-case.toml"
  chmod 0644 "$WORK/config-project-file-case.toml" || fail "$name/chmod" "could not set the config to 0644"

  # The config's `data_root` and `projects_root` are what make the report read **this** fixture: `doctor` takes both roots
  # from the config it is handed (`Root::config`), and this case's tree is `<root>/data` and `<root>/projects`. Without
  # `--config` both roots would be the machine's own.
  #
  # The exit status is not asserted: with no daemon the docker check fails and the report says so, which is this
  # machine's state and not the tree's. What is asserted is the header and the four project lines.
  "$artifact" doctor --quick --config "$WORK/config-project-file-case.toml" \
    >"$WORK/$name.out" 2>"$WORK/$name.err" || true
  grep -qx 'doctor: quick' "$WORK/$name.out" ||
    fail "$name/header" "the report does not name its depth: $(cat "$WORK/$name.out" "$WORK/$name.err")"
  assertions=$((assertions + 1))

  # The digest half of one project's tag, as the report prints it.
  digest() {
    sed -n "s/.*hs-$1:\([0-9a-f]\{64\}\).*/\1/p" "$WORK/$name.out" | sed -n '1p'
  }
  digest_moved="$(digest moved)"
  digest_plain="$(digest plain)"
  digest_unmoved="$(digest unmoved)"
  for pair in "moved:$digest_moved" "plain:$digest_plain" "unmoved:$digest_unmoved"; do
    [ -n "${pair#*:}" ] ||
      fail "$name/${pair%%:*}" "the report names no tag for ${pair%%:*}: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  # The file was read: two projects, two names, the same recipe bytes at two paths.
  check "$name/named_recipe" "$digest_plain" "$digest_moved"
  # And the default beside it was not: `moved`'s own `docker/Dockerfile` holds the other bytes, so a resolver that
  # ignored the file would answer `unmoved`'s digest here.
  if [ "$digest_moved" = "$digest_unmoved" ]; then
    fail "$name/default_recipe" \
      "moved's tag is the one its default docker/Dockerfile gives, so the project's file was not read"
  fi
  assertions=$((assertions + 1))

  # A `dockerfile` that names nothing is the base image, and the sentence names the path that was looked for rather than
  # the default: the project that states its own path is the one the report reads.
  grep -qF "absent has no $projects/absent/docker/NotWritten.Dockerfile, so its sessions run the base image" \
    "$WORK/$name.out" ||
    fail "$name/absent" \
      "a project naming a recipe that is not there is not reported as the base image, or not by its own path: $(cat "$WORK/$name.out")"
  assertions=$((assertions + 1))
  # A file this build will not take is the file's own sentence, with the line that has to be edited.
  grep -q 'holosmith.toml:2:1: recipe: unknown key' "$WORK/$name.out" ||
    fail "$name/broken" "the report does not carry the file's sentence and position: $(cat "$WORK/$name.out")"
  assertions=$((assertions + 1))

  rm -rf "$root" "$WORK/config-project-file-case.toml" "$WORK/$name.out" "$WORK/$name.err"
  return 0
}

# The image a project's sessions run, built by the first session that needs it (ADR-0124).
#
# The recipe is two lines over the base `case_images` built and left in place, so what this case costs is one
# layer and one container start. Four claims, and each is the one a Rust test cannot make — they are facts about a real
# `docker build`:
#
#   built     the first create's container step built the base **and then** `hs-<project>:<digest>`, both before
#             `docker run`: `holosmith-base` is removed first and asserted absent, the row reached `idle` — which is
#             only possible from an image that existed — and both logs are under `<data>/images`. That the project's
#             build succeeded at all is the order: its recipe is `FROM holosmith-base`, so a project image built before
#             the base is not a thing that can happen. A container of the machine's can hold the base's tag — a live
#             session in a project without a recipe runs exactly it — and then the absence, the rebuild and the log are
#             the one arm this case says it could not measure (`tag_held_by`, ADR-0186 D3).
#   again     a second create of the same project does not rebuild it. Measured by the image's `Created`, and with
#             teeth: the case rewrites a file the recipe `COPY`s and the digest cannot see (ADR-0123's excluded case),
#             so a rebuild would produce a different image and a later `Created`.
#   locked    the tag is removed, two creates are issued back to back with neither awaited, and exactly **one**
#             `docker build` of the project's image runs — counted through a `docker` stand-in on `PATH`, because a
#             `Created` comparison cannot tell one build from two. The count alone is the machine, though, not the
#             project: the machine's lock serialises the two creates whether or not the project has one, and the second
#             create's existence check is inside that lock either way. What the project's own lock adds is the file, so
#             the assertion that fails without it is the stand-in's second column — `<data>/images/locks/hs-recipe.lock`
#             held at the moment the build was spawned, which is `Lock::acquire` in `project_image` and nothing else.
#             Both sessions reach `idle` and both containers run the one image that build tagged.
#   forced    `holosmith image build <project>` is idempotent on the tag's existence and `--force` rebuilds it, measured
#             by `Created` in both directions. This is the one way to rebuild a tag the digest says is current — and
#             the verb is handed a config with `data_root` in it, so the log its own build keeps is asserted under
#             `$data/images` rather than the machine's real data root.
#
# It leaves no image behind: the tag is removed at the end, and the base is `case_images`'s to keep.
#
case_project_image() {
  # daemon-only: hs-<project> is built by the first create that needs it and found current after
  local name=case_project_image root="$repo_root/target/verify-project-image-$$"
  local projects="$root/projects" repo="$root/projects/recipe" data="$root/data"
  local version base first second third fourth fifth created again forced body status image image_id
  local plain which id real saved_path builds base_holder got container
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (tests/image_cli.rs covers the verb'"'"'s refusals)\n' "$name"
    return 0
  fi
  plain="$("$artifact" version 2>/dev/null)" || fail "$name/version" "the artifact does not report a version"
  version="$(sed -n 's/^version //p' <<<"$plain")"
  base="holosmith-base:$version"
  [ -n "$version" ] || fail "$name/version" "the artifact's version report is incomplete: $plain"
  if ! docker image inspect "$base" >/dev/null 2>&1; then
    skip 'SKIP %s: no %s (case_images builds it and runs first)\n' "$name" "$base"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  # A prior failed gate run leaves the fixture project tag behind; the next create would treat that tag as current
  # and never rebuild the absent base. Remove the fixture tags by repository name and no others.
  for image in $(docker image ls --format '{{.Repository}}:{{.Tag}}' 2>/dev/null |
    grep -E '^hs-(recipe|broken):'); do
    timeout 120 docker image rm -f "$image" >/dev/null 2>&1 || true
  done
  # The absent base is this case's first half: the container step asks about it before it asks about the project's own
  # tag, and a project's recipe is `FROM` it. The layer cache stays, so the rebuild answers every RUN `CACHED`.
  #
  # **A container of the machine's can hold that tag, and then it is not this run's to take away.** A session in a
  # project with no recipe runs exactly this image, so a serving machine with one live session has a container built from
  # `holosmith-base:<version>`: `tag_held_by` names it, `docker image rm` refuses the tag while it exists, and neither the
  # absence nor the rebuild the absent state measures is this case's to have (ADR-0186 D3). One `SKIP` names what could
  # not be measured, and every other arm below runs.
  base_holder="$(tag_held_by "$base")"
  if [ -n "$base_holder" ]; then
    skip "SKIP %s/absent_base: a container of the machine's (%s) is built from %s, so the base cannot be made absent and neither its rebuild nor its log is measured below\n" \
      "$name" "$base_holder" "$base"
  else
    timeout 120 docker image rm -f "$base" >/dev/null 2>&1 || true
    if docker image inspect "$base" >/dev/null 2>&1; then
      fail "$name/absent_base" "$base survived its removal, so the rebuild below would not be measured"
    fi
    assertions=$((assertions + 1))
  fi
  mkdir -p "$repo/docker" || fail "$name/mkdir" "could not create $repo/docker"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  # The context is the project root, not a worktree (ADR-0123), so `stamp` is copied from the checkout and an
  # uncommitted edit to it is what a second build would see.
  printf 'one\n' >"$repo/stamp"
  printf 'FROM %s\nCOPY stamp /opt/stamp\n' "$base" >"$repo/docker/Dockerfile"
  git -C "$repo" add . || fail "$name/git" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    -m "the project's recipe" || fail "$name/git" "git commit did not work in $repo"
  printf 'owner = "%s"\nmax_live_sessions = 3\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$data" "$base" >"$WORK/config-project-image.toml"
  # The fixture machine holds the default provider's key. With an empty store `models.json` names no provider,
  # and the pinned pi exits on a model it cannot resolve; `--rm` then removes the container right after `idle`.
  # The pinned pi resolves the bare `claude-sonnet-4.5` on no provider this fixture holds a key for, so the
  # creates name `opencode-go/deepseek-v4.1-flash`.
  printf 'sk-opencode-go-verify\n' |
    "$artifact" --config "$WORK/config-project-image.toml" key set opencode-go >/dev/null ||
    fail "$name/key" "could not seed the fixture's opencode-go provider key"

  # The stand-in `docker` below counts builds and reads the lock, so it has to be on the boot's `PATH` and not only on
  # this case's: it `exec`s the machine's own docker with the same argv, which is what makes everything else here real.
  # The three facts it appends are a file's — a build's tag and whether that project's lock file was held when the
  # daemon was asked — because `Created` cannot tell one build from two and nothing reads a lock but its holder.
  real="$(command -v docker)"
  mkdir -p "$root/bin" || fail "$name/mkdir" "could not create $root/bin"
  cat >"$root/bin/docker" <<'SHIM'
#!/bin/sh
if [ "${1:-}" = "-H" ]; then shift 2; fi
if [ "${1:-}" = "build" ] && [ "${2:-}" = "-t" ]; then
  if [ -f "$HS_IMAGE_LOCK" ]; then held=held; else held=absent; fi
  printf '%s %s\n' "$3" "$held" >>"$HS_IMAGE_BUILD_LOG"
fi
exec "$HS_IMAGE_REAL_DOCKER" "$@"
SHIM
  chmod 0755 "$root/bin/docker" || fail "$name/mkdir" "could not make $root/bin/docker executable"
  saved_path="$PATH"
  export PATH="$root/bin:$PATH"
  export HS_IMAGE_REAL_DOCKER="$real"
  export HS_IMAGE_BUILD_LOG="$root/builds.log"
  export HS_IMAGE_LOCK="$data/images/locks/hs-recipe.lock"
  start_controller "$WORK/config-project-image.toml" "$data"

  fetch_body "${name}_create1" POST /api/sessions \
    '{"project":"recipe","model":"opencode-go/deepseek-v4.1-flash","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-project-image-1" ||
    fail "${name}_create1/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create1" "$(answer "${name}_create1")" 202
  body="$(cat "$WORK/responses/${name}_create1.body")"
  first="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$first" ] || fail "${name}_create1/id" "the response names no id: $body"
  docker_session_id="$first"
  wait_for_idle_docker "${name}_idle1" "$first"
  # The image exists, and its name is the repository the case looked for: an `hs-recipe` with no digest would mean
  # `projectimage` composed something else.
  image="$(project_image_tag)"
  [ -n "$image" ] ||
    fail "$name/tag" "no hs-recipe image was built: $(docker image ls --format '{{.Repository}}:{{.Tag}}' | head -20)"
  assertions=$((assertions + 1))
  # The base is back, built by the same step and before the project's image: one log each, and the base's is what
  # proves the order the decision names rather than a machine that happened to have it. **Both halves are the skipped
  # arm when a container of the machine's held the tag**: a pinned base is there and the step never saw it absent, so
  # neither its rebuild nor its log is a fact this run can have.
  if [ -z "$base_holder" ]; then
    docker image inspect "$base" >/dev/null 2>&1 ||
      fail "$name/base" "$base was not rebuilt before the project's image"
    assertions=$((assertions + 1))
  fi
  # The whole log is where the decision says, and it is the file the failure's sentence names: its presence is what
  # proves the container step built this image rather than finding it.
  for log in holosmith-base hs-recipe; do
    if [ "$log" = holosmith-base ] && [ -n "$base_holder" ]; then
      continue
    fi
    [ -f "$data/images/$log.log" ] ||
      fail "$name/log" "no $data/images/$log.log: the build kept no log"
    assertions=$((assertions + 1))
  done
  created="$(docker image inspect --format '{{.Created}}' "$image" 2>/dev/null)"
  [ -n "$created" ] || fail "$name/inspect" "$image could not be inspected"
  image_id="$(docker image inspect --format '{{.Id}}' "$image" 2>/dev/null)"

  # A file the recipe copies and the digest cannot see: a rebuild would make a different image, so `Created` below is
  # a measurement rather than a coincidence.
  printf 'two\n' >"$repo/stamp"

  # Two more creates with the tag already there: nothing is rebuilt, and both containers run the image the first
  # build tagged. This is the free half of "a second create asks the tag and finds it".
  for which in 2 3; do
    fetch_body "${name}_create$which" POST /api/sessions \
      '{"project":"recipe","model":"opencode-go/deepseek-v4.1-flash","thinking":"high"}' \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-project-image-$which" ||
      fail "${name}_create$which/no_answer" "POST /api/sessions did not answer"
    expect_status "${name}_create$which" "$(answer "${name}_create$which")" 202
    body="$(cat "$WORK/responses/${name}_create$which.body")"
    id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
    [ -n "$id" ] || fail "${name}_create$which/id" "the response names no id: $body"
    case "$which" in
      2) second="$id" ; docker_second_session_id="$id" ;;
      3) third="$id" ;;
    esac
  done
  wait_for_idle_docker "${name}_idle2" "$second"
  wait_for_idle_docker "${name}_idle3" "$third"
  again="$(docker image inspect --format '{{.Created}}' "$(project_image_tag)" 2>/dev/null)"
  [ "$again" = "$created" ] ||
    fail "$name/rebuild" "the tag was rebuilt by a later create: $created then $again"
  assertions=$((assertions + 1))
  for id in "$first" "$second"; do
    container="$(session_container_name "$id")"
    got="$(docker inspect --format '{{.Image}}' "$container" 2>/dev/null)" || got=""
    [ -n "$got" ] ||
      fail "$name/same_image" "session $id has no container $container to inspect; its log is $data/sessions/$id/session.log"
    [ "$got" = "$image_id" ] ||
      fail "$name/same_image" "session $id runs image $got, not the build's $image_id"
    assertions=$((assertions + 1))
  done

  # The lock, which is the one acceptance no assertion above can fail: with the tag there, every create is a bare
  # existence check and nothing contends. So the tag is removed — after the three containers holding it are gone,
  # because a tag a live container uses cannot be deleted — and two creates are issued back to back with neither
  # awaited, so the second meets the first mid-build.
  remove_session "${name}_delete1" "$first" force
  remove_session "${name}_delete2" "$second" force
  remove_session "${name}_delete3" "$third" force
  : >"$root/builds.log"
  timeout 120 docker image rm -f "$(project_image_tag)" >/dev/null 2>&1 || true
  if docker image inspect "$image" >/dev/null 2>&1; then
    fail "$name/lock/absent" "$image survived its removal, so the two creates below would build nothing"
  fi
  assertions=$((assertions + 1))
  for which in 4 5; do
    fetch_body "${name}_create$which" POST /api/sessions \
      '{"project":"recipe","model":"opencode-go/deepseek-v4.1-flash","thinking":"high"}' \
      "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
      "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-project-image-$which" ||
      fail "${name}_create$which/no_answer" "POST /api/sessions did not answer"
    expect_status "${name}_create$which" "$(answer "${name}_create$which")" 202
    body="$(cat "$WORK/responses/${name}_create$which.body")"
    id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
    [ -n "$id" ] || fail "${name}_create$which/id" "the response names no id: $body"
    case "$which" in
      4) fourth="$id" ; docker_session_id="$id" ;;
      5) fifth="$id" ; docker_second_session_id="$id" ;;
    esac
  done
  wait_for_idle_docker "${name}_idle4" "$fourth"
  wait_for_idle_docker "${name}_idle5" "$fifth"
  # One build, from the stand-in's first column: two would mean both creates met an absent tag and neither found the
  # other's build. This is the machine's fact — the machine's lock serialises the two creates either way.
  builds="$(grep -c '^hs-recipe:' "$root/builds.log" 2>/dev/null || true)"
  [ "$builds" = "1" ] ||
    fail "$name/lock/builds" "the two creates ran $builds docker builds of hs-recipe, not one: $(cat "$root/builds.log")"
  assertions=$((assertions + 1))
  # And it ran with the project's lock held, which is the one assertion here that fails when `project_image` stops
  # taking it: the machine's lock gives one build and one image id whatever the project's lock does. The stand-in
  # answers at the moment `docker build` was spawned, and the holder's `Drop` is later still.
  grep -q '^hs-recipe:[0-9a-f]* held$' "$root/builds.log" ||
    fail "$name/lock/held" \
      "the build ran without $HS_IMAGE_LOCK held, so the per-project lock was not taken: $(cat "$root/builds.log")"
  assertions=$((assertions + 1))
  # Both sessions run the one image that build tagged.
  image_id="$(docker image inspect --format '{{.Id}}' "$(project_image_tag)" 2>/dev/null)"
  [ -n "$image_id" ] || fail "$name/lock/inspect" "the rebuild left no $image to inspect"
  for id in "$fourth" "$fifth"; do
    container="$(session_container_name "$id")"
    got="$(docker inspect --format '{{.Image}}' "$container" 2>/dev/null)" || got=""
    [ -n "$got" ] ||
      fail "$name/lock/same_image" "session $id has no container $container to inspect; its log is $data/sessions/$id/session.log"
    [ "$got" = "$image_id" ] ||
      fail "$name/lock/same_image" "session $id runs image $got, not the one build's image $image_id"
    assertions=$((assertions + 1))
  done
  # The tag was rebuilt above, so the `Created` the verb's idempotency is compared against is that build's.
  created="$(docker image inspect --format '{{.Created}}' "$(project_image_tag)" 2>/dev/null)"
  [ -n "$created" ] || fail "$name/inspect" "$(project_image_tag) could not be inspected after its rebuild"

  # The verb: idempotent on the tag's existence, and `--force` the one way to rebuild it. The log is removed first and
  # asserted back under `$data/images`, which is what proves the verb took its data root from the config it was handed:
  # without `data_root` in that file it would lock and log under the machine's real data root instead.
  rm -f "$data/images/hs-recipe.log"
  status=0
  run_build "$name/verb" "$WORK/$name.verb.log" \
    "$artifact" image build recipe --config "$WORK/config-project-image.toml" || status=$?
  [ "$status" -eq 0 ] ||
    fail "$name/verb/exit" "image build exited $status: $(cat "$WORK/$name.verb.log")"
  assertions=$((assertions + 1))
  grep -q 'already there' "$WORK/$name.verb.log" ||
    fail "$name/verb/idempotent" "image build did not say the tag was already there: $(cat "$WORK/$name.verb.log")"
  assertions=$((assertions + 1))
  [ "$(docker image inspect --format '{{.Created}}' "$(project_image_tag)" 2>/dev/null)" = "$created" ] ||
    fail "$name/verb/rebuilt" "image build rebuilt a tag the digest says is current"
  assertions=$((assertions + 1))
  status=0
  run_build "$name/force" "$WORK/$name.force.log" \
    "$artifact" image build recipe --force --config "$WORK/config-project-image.toml" || status=$?
  [ "$status" -eq 0 ] ||
    fail "$name/force/exit" "image build --force exited $status: $(cat "$WORK/$name.force.log")"
  grep -q '^built hs-recipe:' "$WORK/$name.force.log" ||
    fail "$name/force/sentence" "--force did not build the project's image: $(cat "$WORK/$name.force.log")"
  assertions=$((assertions + 1))
  [ -f "$data/images/hs-recipe.log" ] ||
    fail "$name/verb/log" \
      "the verb's build kept no log under $data/images, so it took its data root from somewhere other than the config"
  assertions=$((assertions + 1))
  forced="$(docker image inspect --format '{{.Created}}' "$(project_image_tag)" 2>/dev/null)"
  [ "$forced" != "$created" ] ||
    fail "$name/force/rebuilt" "--force rebuilt nothing: the image is still $created"
  assertions=$((assertions + 1))

  remove_session "${name}_delete4" "$fourth" force
  remove_session "${name}_delete5" "$fifth" force
  # The tag goes once its containers are gone, so a later run of this case measures its own build and the machine does
  # not accumulate one image per gate run.
  timeout 120 docker image rm -f "$(project_image_tag)" >/dev/null 2>&1 || true
  docker_session_id=""
  docker_second_session_id=""
  # The machine as it was found: its own `docker` first again, and the stand-in's variables gone, because a case after
  # this one boots the same shell.
  export PATH="$saved_path"
  unset HS_IMAGE_REAL_DOCKER HS_IMAGE_BUILD_LOG HS_IMAGE_LOCK
  rm -rf "$root"
}

# A recipe that does not build is a failed session with a readable tail and a path to the whole log — never a
# container started from a tag nothing wrote (ADR-0124).
#
# Four facts. The row says what it is building while it is still `starting` — `building hs-broken:…` is the progress
# line the app's badge reads, and the recipe sleeps so that the window is observable rather than raced. It then leaves
# `starting` for `error` rather than sitting there, its `status_reason` carries the failing instruction (so an operator
# sees *which* `RUN` without hunting), and the log that sentence names exists and holds the child's own output. A fifth
# is an absence: no container is left behind, because the step fails before `docker run`. The base's absence is the
# instrument the row's progress line is read with, and a container of the machine's holding that tag is one `SKIP`
# rather than a `FAIL` (`tag_held_by`, ADR-0186 D3) — the broken recipe fails over the base as it stands either way.
case_project_image_failure() {
  # daemon-only: a recipe that does not build leaves its tail on the row and its log on disk
  local name=case_project_image_failure root="$repo_root/target/verify-image-failure-$$"
  local projects="$root/projects" repo="$root/projects/broken" data="$root/data"
  local version base id body log saw base_holder deadline
  local plain
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  plain="$("$artifact" version 2>/dev/null)" || fail "$name/version" "the artifact does not report a version"
  version="$(sed -n 's/^version //p' <<<"$plain")"
  base="holosmith-base:$version"
  if ! docker image inspect "$base" >/dev/null 2>&1; then
    skip 'SKIP %s: no %s (case_images builds it and runs first)\n' "$name" "$base"
    return 0
  fi
  stop_controller
  rm -rf "$root"
  # The absent base is this case's first half: the container step asks about it before it asks about the project's own
  # tag, and a project's recipe is `FROM` it. The layer cache stays, so the rebuild answers every RUN `CACHED`.
  #
  # **A container of the machine's can hold that tag**, a live session in a recipe-less project being the one that does,
  # and then `docker image rm` refuses it and this case cannot make the base absent at all (`tag_held_by`, ADR-0186
  # D3). The broken recipe below fails over the base whether that step rebuilt it or found it, so that arm is the only
  # one the held tag costs, and it is named rather than asserted.
  base_holder="$(tag_held_by "$base")"
  if [ -n "$base_holder" ]; then
    skip "SKIP %s/absent_base: a container of the machine's (%s) is built from %s, so the base cannot be made absent and the row below is measured over the base as it is\n" \
      "$name" "$base_holder" "$base"
  else
    timeout 120 docker image rm -f "$base" >/dev/null 2>&1 || true
    if docker image inspect "$base" >/dev/null 2>&1; then
      fail "$name/absent_base" "$base survived its removal, so the rebuild below would not be measured"
    fi
    assertions=$((assertions + 1))
  fi
  mkdir -p "$repo/docker" || fail "$name/mkdir" "could not create $repo/docker"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  # The failing instruction is one line, so the sentence has something to name and the log has something to hold. It
  # sleeps first, and that is what makes the row's own progress line observable: `building hs-broken:…` is written
  # before the build starts, so a build that took a tenth of a second would be a race this case lost rather than a
  # fact it measured.
  printf 'FROM %s\nRUN sleep 3 && echo the recipe failed on purpose >&2 && exit 7\n' "$base" >"$repo/docker/Dockerfile"
  git -C "$repo" add . || fail "$name/git" "git add did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    -m "a recipe that does not build" || fail "$name/git" "git commit did not work in $repo"
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$base" >"$WORK/config-image-failure.toml"
  start_controller "$WORK/config-image-failure.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"broken","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-image-failure-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  # The failure is the row's, and the wait is the same create patience a successful create gets: a build that has to
  # fail still has to reach the daemon, and this one may first rebuild the absent base. The same loop is where the
  # progress line is caught — `building hs-broken:…` on a row that is still `starting` is the sentence the app's badge
  # reads while a build runs, and it is the thing this case exists to prove is not silence.
  body=""
  saw=""
  deadline=$((SECONDS + DOCKER_CREATE_WAIT))
  while [ "$SECONDS" -lt "$deadline" ]; do
    fetch "${name}_row" GET "/api/sessions/$id" "Host: 127.0.0.1" ||
      fail "${name}_row/no_answer" "GET /api/sessions/$id did not answer"
    body="$(cat "$WORK/responses/${name}_row.body")"
    case "$body" in
      *'"status":"starting"'*)
        case "$body" in *'building hs-broken:'*) saw=1 ;; esac
        sleep 0.1
        ;;
      *) break ;;
    esac
  done
  [ -n "$saw" ] ||
    fail "$name/progress" "the row never said what it was building while it was starting: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF '"status":"error"' ||
    fail "$name/status" "a recipe that does not build did not leave an error row: $body"
  assertions=$((assertions + 1))
  # The reason is read out of the whole row rather than out of a `sed` for the field: the sentence quotes the failing
  # instruction, which carries `"` in it, and a field-level match would stop at the first one.
  printf '%s\n' "$body" | grep -qF 'the recipe failed on purpose' ||
    fail "$name/tail" "the row does not carry the failing RUN's own words: $body"
  assertions=$((assertions + 1))
  printf '%s\n' "$body" | grep -qF 'hs-broken.log' ||
    fail "$name/log_path" "the failure's sentence does not name the log: $body"
  assertions=$((assertions + 1))
  log="$data/images/hs-broken.log"
  [ -f "$log" ] || fail "$name/log" "the log the sentence names is not there: $log"
  assertions=$((assertions + 1))
  grep -qF 'the recipe failed on purpose' "$log" ||
    fail "$name/log_content" "the log does not hold the failing RUN's output: $(tail -5 "$log")"
  assertions=$((assertions + 1))
  # Nothing was started: a failed build leaves no container, which is the "never a container from a torn-down tag"
  # half of the acceptance.
  if docker container inspect "$(session_container_name "$id")" >/dev/null 2>&1; then
    fail "$name/container" "a failed build left a container behind"
  fi
  assertions=$((assertions + 1))
  # And no tag: `docker build -t` on a failed build writes nothing, so the project's image is absent and the next
  # create tries again rather than running a half-built image.
  if docker image ls --format '{{.Repository}}' | grep -qx 'hs-broken'; then
    fail "$name/tag" "a failed build left an hs-broken tag behind"
  fi
  assertions=$((assertions + 1))

  remove_session "${name}_delete" "$id" force
  docker_session_id=""
  rm -rf "$root"
}

# base_lazy_create_under_fetch <case> <arm> <config> <data>: one session create whose **image build is the stand-in's**,
# stopped and its failed row left in `$failed_create_row` for the caller to end.
#
# **`PATH` is the caller's to set, and it must be exported.** `PATH` is a boot's: the *server process* is what runs the
# build, so a per-command `PATH="$bin:$PATH" "$artifact" …` (the shape `case_base_image_fetch` uses for a verb) would
# hand the daemon's own `docker` to the create and the base would build for real. The stand-in's `docker` is first on
# `PATH` for the whole arm, which is why `HS_PASSTHROUGH` has to be resolved before it goes on.
#
# **The ending is the caller's**, and that is the whole shape: `create_failed_ending` exits, and a create's server has to
# be one the EXIT trap knows about, so the rule runs in a command substitution *after* this returns — the status it
# answers is then the ending, and the server is already stopped.
#
# A server of its own, because no running one can be handed a different `docker`. The config and data root are the
# case's own, so the build's log and lock land where its other arms read them, and the daemon is the machine's —
# `HS_PASSTHROUGH` names its `docker` — so the worktree, the session's network and the undo of a failed step are real
# calls. `image inspect` stays refused by the stand-in, which is what makes the create build the base at all.
base_lazy_create_under_fetch() {
  local case_name="$1" arm="$2" config="$3" data="$4" body id code
  # Cleared first, so a caller can never read the previous arm's row: this arm either leaves its own row here or ends the
  # run through `fail` (`wait_for_failed_id`'s assertion is the one that says the build failed at all).
  failed_create_row=""
  # The arm's build writes this log, and the previous arm's is removed so the assertion below is this arm's build. The
  # expected code is npm's for the answer this arm stands in for: the shim prints it, `images::unanswered_fetch` reads it,
  # and the file is what says the *stand-in* built and the daemon did not.
  case "$arm" in
    version) code=ETARGET ;;
    *) code=EAI_AGAIN ;;
  esac
  rm -f "$data/images/holosmith-base.log"
  export HS_FETCH_ARM="$arm"
  start_controller "$config" "$data"
  fetch_body "${case_name}_${arm}_create" POST /api/sessions \
    '{"project":"plain","model":"claude-sonnet-4.5","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-base-lazy-$arm" ||
    fail "${case_name}_${arm}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${case_name}_${arm}_create" "$(answer "${case_name}_${arm}_create")" 202
  body="$(cat "$WORK/responses/${case_name}_${arm}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${case_name}_${arm}_create/id" "the response names no id: $body"
  wait_for_failed_id "${case_name}_${arm}_row" "$id"
  body="$(cat "$WORK/responses/${case_name}_${arm}_row.body")"
  # The build was the stand-in's and not the daemon's: this arm's own npm code is in the base's kept log, and a real
  # build on this machine could not have printed it. Without this the arms would pass on a host whose stand-in never ran
  # — the base would build from the layer cache, the create would settle `idle`, and the row would say nothing.
  grep -qF "npm error code $code" "$data/images/holosmith-base.log" 2>/dev/null ||
    fail "${case_name}_${arm}_log" \
      "the create's build did not stop at npm code $code, so the stand-in was not the docker the create ran — the log \
it left is: $(tail -5 "$data/images/holosmith-base.log" 2>/dev/null || printf 'not there, so no build ran')"
  assertions=$((assertions + 1))
  stop_controller
  failed_create_row="$body"
}

# The base image is ensured by the same step, before a project's — and it is rebuilt from the embedded bytes when a
# `docker rmi` (or the gate's own image case) removed it (ADR-0124).
#
# This is the machine-wide half of the story, and it is the case a machine that never built the base meets: the project
# carries **no** recipe, so its sessions run `holosmith-base:<version>`, and the only thing that can make that
# image is the container step. The tag is removed and asserted absent first, then one create has to bring it back and
# run in it. A container of the machine's can hold that tag — a live session in a recipe-less project runs exactly this
# image — and a pinned tag is not one this case can make absent, so the absence, the rebuild and the log are the three
# arms it names in one `SKIP` and the rest of the case runs (`tag_held_by`, ADR-0186 D3).
#
# The verb's `--base` arm is here too, because it is executed by nothing else: `holosmith image build --base` says
# `already there` on the tag the session just made, and `--base --force` rebuilds it — measured by `Created` in both
# directions — with its log under this case's `$data/images`, which is what pins the verb to the config's `data_root`.
#
# **The create's failed build is classified, and that is the arm ADR-0167's D3 left unconverted.** A verb answers 4 on
# stdout; a create answers 202 before its build runs, so the class is the row's `status_fetch` and
# `create_failed_ending` turns it into the ending the case acts on — `UNREACHABLE` and 4 when a pinned download did not
# answer, the case's own red when nothing did. The first create above is the real one; `base_lazy_create_under_fetch`
# then measures both answers deterministically, under `fake_pinned_package_fetch`'s build, because a host that has a bad
# day is not something a case can wait for.
case_base_image_lazy() {
  # daemon-only: the base's two RUNs are its recipe's network work, and the cache answers them or it does not
  local name=case_base_image_lazy root="$repo_root/target/verify-base-lazy-$$"
  local projects="$root/projects" repo="$root/projects/plain" data="$root/data"
  local version base id body container_image forced status created base_holder
  local plain bin real_path
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  plain="$("$artifact" version 2>/dev/null)" || fail "$name/version" "the artifact does not report a version"
  version="$(sed -n 's/^version //p' <<<"$plain")"
  base="holosmith-base:$version"
  [ -n "$version" ] || fail "$name/version" "the artifact's version report is incomplete: $plain"
  stop_controller
  rm -rf "$root"
  mkdir -p "$repo" || fail "$name/mkdir" "could not create $repo"
  git -C "$repo" init --quiet . || fail "$name/git" "git init did not work in $repo"
  git -C "$repo" -c user.name=verify -c user.email=verify@example commit --quiet \
    --allow-empty -m "a project with no recipe" || fail "$name/git" "git commit did not work in $repo"
  # The absent state is this case's, and it is asserted: "the image was already there" is exactly what it exists to
  # rule out. The layer cache stays, so the rebuild below answers every RUN `CACHED` (ADR-0115). The two project tags
  # the cases above this one make are removed with it, by their own repository names and no others — a `grep '^hs-'`
  # would remove a real project's image on a machine that runs this gate over its own projects.
  #
  # **A container of the machine's can hold the base's tag, and it owns this case's absent state then**: a live session
  # in a project with no recipe runs exactly this image, so `docker image rm` refuses the tag, and the three arms that
  # read the absent state — the tag's absence, the create's rebuild of it and the log that rebuild keeps — are not
  # measurable here (`tag_held_by`, ADR-0186 D3). They are named in one `SKIP`, and every other arm still runs: the
  # session's container still runs the tag, the verb's `--base` arm still finds it current, and `--force` still rebuilds
  # it, which is a `docker build -t` over a tag a running container can only survive (only `image rm` refuses).
  base_holder="$(tag_held_by "$base")"
  for image in $(docker image ls --format '{{.Repository}}:{{.Tag}}' 2>/dev/null |
    grep -E '^hs-(recipe|broken):'); do
    timeout 120 docker image rm -f "$image" >/dev/null 2>&1 || true
  done
  if [ -n "$base_holder" ]; then
    skip "SKIP %s/absent: a container of the machine's (%s) is built from %s, so the base cannot be made absent and neither the create's rebuild nor its log is measured below\n" \
      "$name" "$base_holder" "$base"
  else
    timeout 120 docker image rm -f "$base" >/dev/null 2>&1 || true
    if docker image inspect "$base" >/dev/null 2>&1; then
      fail "$name/absent" "$base survived its removal, so the rebuild below would not be measured"
    fi
    assertions=$((assertions + 1))
  fi
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$projects" "$data" "$base" >"$WORK/config-base-lazy.toml"
  # The fixture machine holds the default provider's key: an empty store leaves `models.json` without a provider, the
  # pinned pi exits on the bare model, and `--rm` removes the container right after `idle`. The pinned pi resolves the
  # bare `claude-sonnet-4.5` on no provider this fixture holds a key for, so the create names
  # `opencode-go/deepseek-v4.1-flash`.
  printf 'sk-opencode-go-verify\n' |
    "$artifact" --config "$WORK/config-base-lazy.toml" key set opencode-go >/dev/null ||
    fail "$name/key" "could not seed the fixture's opencode-go provider key"
  start_controller "$WORK/config-base-lazy.toml" "$data"

  fetch_body "${name}_create" POST /api/sessions \
    '{"project":"plain","model":"opencode-go/deepseek-v4.1-flash","thinking":"high"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-base-lazy-1" ||
    fail "${name}_create/no_answer" "POST /api/sessions did not answer"
  expect_status "${name}_create" "$(answer "${name}_create")" 202
  body="$(cat "$WORK/responses/${name}_create.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_create/id" "the response names no id: $body"
  docker_session_id="$id"
  wait_for_create_settled "${name}_settled" "$id"
  body="$(cat "$WORK/responses/${name}_settled.body")"
  # A create's build is not a verb's: it runs after the request was answered `202`, so a build that could not answer a
  # pinned fetch is a row and never an exit status — and `create_failed_ending` is what turns that row into the ending
  # it earns. So the arm this case reported as `expected '0', got '1'` is now the same `UNREACHABLE` a `run_build` arm
  # prints, and a base that is genuinely broken still fails the case (ADR-0167's D3, which named this arm unconverted).
  case "$body" in
    *'"status":"error"'*) create_failed_ending "$name/create" "$body" ;;
  esac
  # The base is back, built by the step, and its log is where a failure's sentence would have pointed — **unless a
  # container of the machine's held the tag**, because a pinned base was already there and the create had nothing to
  # build: those two arms are the ones the `SKIP` above named, and the session's own container is still this case's fact.
  if [ -z "$base_holder" ]; then
    docker image inspect "$base" >/dev/null 2>&1 ||
      fail "$name/rebuilt" "$base was not rebuilt by the session that needed it"
    assertions=$((assertions + 1))
    [ -f "$data/images/holosmith-base.log" ] ||
      fail "$name/log" "no $data/images/holosmith-base.log: the lazy base build kept no log"
    assertions=$((assertions + 1))
  fi
  # And the session ran **in** it: a container whose image is the base tag is the fact that the rebuild was for this
  # session rather than for something else on the machine.
  container_image="$(docker inspect --format '{{.Config.Image}}' "$(session_container_name "$id")" 2>/dev/null)" || container_image=""
  [ -n "$container_image" ] ||
    fail "$name/image" "session $id has no container $(session_container_name "$id") to inspect; its log is $data/sessions/$id/session.log"
  [ "$container_image" = "$base" ] ||
    fail "$name/image" "the session's container runs $container_image, not $base"
  assertions=$((assertions + 1))

  # The verb's `--base` arm, which nothing else runs: idempotent on the tag the session just made, and `--force` the
  # one way to rebuild it. The log is removed before the forced build, so its reappearing under `$data/images` is what
  # proves the verb read `data_root` out of the config it was handed rather than the machine's default.
  created="$(docker image inspect --format '{{.Created}}' "$base" 2>/dev/null)"
  [ -n "$created" ] || fail "$name/base/inspect" "$base could not be inspected"
  # Both verb arms go through `run_build`: a base whose own `RUN`s could not be answered — the apt line and pi's npm
  # install are this recipe's network work — is a run that measured nothing rather than this case's failure, and the
  # reported shape of that defect was exactly the `--force` arm below answering 4 and being read as a tree (ADR-0167).
  status=0
  run_build "$name/base" "$WORK/$name.base.log" \
    "$artifact" image build --base --config "$WORK/config-base-lazy.toml" || status=$?
  [ "$status" -eq 0 ] ||
    fail "$name/base/exit" "image build --base exited $status: $(cat "$WORK/$name.base.log")"
  assertions=$((assertions + 1))
  grep -q 'already there' "$WORK/$name.base.log" ||
    fail "$name/base/idempotent" \
      "image build --base did not say the tag was already there: $(cat "$WORK/$name.base.log")"
  assertions=$((assertions + 1))
  [ "$(docker image inspect --format '{{.Created}}' "$base" 2>/dev/null)" = "$created" ] ||
    fail "$name/base/rebuilt" "image build --base rebuilt a tag the existence check says is current"
  assertions=$((assertions + 1))
  rm -f "$data/images/holosmith-base.log"
  status=0
  run_build "$name/base/force" "$WORK/$name.base-force.log" \
    "$artifact" image build --base --force --config "$WORK/config-base-lazy.toml" || status=$?
  [ "$status" -eq 0 ] ||
    fail "$name/base/force/exit" "image build --base --force exited $status: $(cat "$WORK/$name.base-force.log")"
  grep -q '^built holosmith-base:' "$WORK/$name.base-force.log" ||
    fail "$name/base/force/sentence" \
      "--force did not build the base image: $(cat "$WORK/$name.base-force.log")"
  assertions=$((assertions + 1))
  forced="$(docker image inspect --format '{{.Created}}' "$base" 2>/dev/null)"
  [ "$forced" != "$created" ] ||
    fail "$name/base/force/rebuilt" "--force rebuilt nothing: the base is still $created"
  assertions=$((assertions + 1))
  [ -f "$data/images/holosmith-base.log" ] ||
    fail "$name/base/force/log" \
      "the verb's build kept no log under $data/images, so it took its data root from somewhere other than the config"
  assertions=$((assertions + 1))

  remove_session "${name}_delete" "$id" force
  docker_session_id=""

  # ---- the same rule, measured for both answers a build can leave -------------------------------------------------
  #
  # The arm above reads the class a *real* build left, which only happens when a host really is away. These two measure
  # the rule itself, deterministically, with the stand-in `fake_pinned_package_fetch`: its `build` prints the shape
  # BuildKit prints when the base recipe's pi install fails, and every other call is the machine's own daemon
  # (`HS_PASSTHROUGH`), so a create reaches its build with real steps around it. Each is run in a subshell whose status
  # is read — `case_base_image_fetch`'s shape — because the ending is the fact here: nothing measured the tree, and the
  # run goes on to say what each answer earns. **`PATH` carries `$bin` here** (`base_lazy_create_under_fetch`'s own
  # comment says why it must be exported and not a prefix), and `$bin` is taken back off after the second arm.
  #
  # `version` first, because it is the arm that keeps the other honest. `ETARGET` is a pin the registry does not have —
  # this tree's defect — so its row carries no class and the create ends the way a case fails everywhere: 1. `EAI_AGAIN`
  # is a registry that is away: the row carries the class and the create ends `UNREACHABLE` and 4, which is the pair
  # `case_base_image_fetch` measures for the verb.
  stop_controller
  bin="$WORK/$name/bin"
  real_path="$PATH"
  fake_pinned_package_fetch "$bin"
  export HS_PIN_PI="$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)"
  # **`HS_PASSTHROUGH` before `PATH`, and that order is load-bearing**: it is the machine's own `docker` resolved while
  # the shim is not yet on `PATH`, so `command -v docker` here answers the daemon's binary and not the shim. Reversed,
  # every passthrough call would exec the shim again.
  export HS_PASSTHROUGH="$(command -v docker)"
  # Exported, not a per-command prefix: the *server process* runs the build, so it has to inherit the stand-in's `PATH`
  # from this shell. `fake_pinned_package_fetch` writes `$bin/docker`, and without this export the create would find the
  # daemon's `docker`, build the base for real from the layer cache, settle `idle` — and the arms would measure nothing.
  export PATH="$bin:$PATH"

  base_lazy_create_under_fetch "$name" version "$WORK/config-base-lazy.toml" "$data"
  status=0
  # The parentheses are the point: the rule **exits** — `unreachable` with 4 and `fail` with 1 — so it has to be a
  # subshell whose status is read, which is what makes its ending a fact this case asserts instead of the run's. `trap -
  # EXIT` first: bash resets traps in a subshell, so `cleanup` does not run here on this shell (measured on 5.2.21), and
  # clearing the trap says the arm's ending is a status on any bash rather than leaving it to that reset — `cleanup`
  # would print the run's `work dir kept:` line into the arm's own log and do the teardown a second time.
  (trap - EXIT; create_failed_ending "$name/version" "$failed_create_row") \
    >"$WORK/$name.version.log" 2>&1 || status=$?
  [ "$status" -eq 1 ] ||
    fail "$name/version/exit" \
      "a pin the registry does not have ended the create $status rather than failing the case: $(cat "$WORK/$name.version.log")"
  assertions=$((assertions + 1))

  base_lazy_create_under_fetch "$name" registry "$WORK/config-base-lazy.toml" "$data"
  # The row names the host and what it serves, which is what an operator reads and what makes the marker's detail worth
  # printing: the class alone says a fetch, and this says which.
  printf '%s\n' "$failed_create_row" | grep -q 'registry.npmjs.org' ||
    fail "$name/create/host" "the failed create's row does not name the host: $failed_create_row"
  assertions=$((assertions + 1))
  status=0
  (trap - EXIT; create_failed_ending "$name/create" "$failed_create_row") \
    >"$WORK/$name.registry.log" 2>&1 || status=$?
  [ "$status" -eq 4 ] ||
    fail "$name/create/exit" \
      "a registry that did not answer ended the create $status rather than UNREACHABLE: $(cat "$WORK/$name.registry.log")"
  assertions=$((assertions + 1))
  # The marker at column 0 and the host in its detail: a reader greps the marker for a host that did not answer, so the
  # class has to reach it rather than only the row.
  grep -q "^UNREACHABLE $name/create" "$WORK/$name.registry.log" ||
    fail "$name/create/marker" \
      "the create's fetch arm printed no marker line: $(cat "$WORK/$name.registry.log")"
  assertions=$((assertions + 1))
  grep -q 'registry.npmjs.org' "$WORK/$name.registry.log" ||
    fail "$name/create/detail" \
      "the marker's detail does not carry the row's sentence, which names the host: $(cat "$WORK/$name.registry.log")"
  assertions=$((assertions + 1))
  export PATH="$real_path"
  unset HS_FETCH_ARM HS_PASSTHROUGH HS_PIN_PI
  start_controller

  rm -rf "$root"
}

# A build in a session's shape: the **container** a build runs in, not the toolchain it builds with (ADR-0128).
#
# This repository's tree compiling in this repository's image is **this project's own claim, out of tree**: a project
# owns its recipe and the toolchain that recipe installs (ADR-0123, ADR-0126), and two cases measured it until
# `docs/adr/0129-what-the-two-deleted-cases-leave.md` (ADR-0129) deleted them. No case does now, and that record names
# what owns each half of it. What is Holosmith's, and measured nowhere else, is the shape a session's build runs in —
# four facts, and each one fails a build that leans on something a session does not have:
#
#   identity  the run is the invoking uid (`--user "$(id -u):$(id -g)"` — the data root's owner, which is what
#             `container.rs` passes), not root and not the image's own user. That uid may have **no passwd entry**
#             inside the image at all, which leaves `$HOME` as `/` and unwritable, so a recipe or a build that reads
#             `~/.cargo` or `~/.npm` works for root and fails for a session.
#   readable  everything the build reads out of the image is readable by that stranger: `a+rX`, not a file a root `RUN`
#             left at 0600. Here that is the recorded cache — chmod it 0700 in the fixture and the install below exits
#             with npm's EACCES instead of installing — and it stays root-owned and read-only for the run, which the case
#             asserts on the image after the installs and which is why the recipe moves npm's log to `/tmp`.
#   offline   `--network none` holds and the dependencies really are the image's, so nothing in the shape could have
#             fetched what the install resolved.
#   fast      a dependency the image does not hold answers with npm's own sentence, in the time a successful install
#             takes — not a download, and not a hang.
#
# Every run also takes a session's limits (`--cpus 2 --memory 4096m`) so the shape measured is the product's and not a
# generous one.
#
# The four facts are toolchain-agnostic, so the subject is **node**: the one toolchain every session has, because pi is
# a node CLI and the boot's isolation probe is `node -e` in the base image (ADR-0044). The subject **image** is a
# fixture project — `FROM holosmith-base:<version>`, one `COPY` of a recorded npm cache into `/opt/npm-cache`, and the
# three `npm_config_*` values that point npm at it — built by this case's own `docker build`, which is also the claim
# that a project's image is a two-line recipe over the base. A compiler fixture is deliberately refused (ADR-0128 D2):
# it would be a mini session image kept alive as test furniture, it costs a build-time fetch and a minute of build, and
# ADR-0127 makes a project's crate set the project's own check.
#
# Nothing here calls a `holosmith` verb and nothing boots a `serve`. `case_project_image` and `case_images` are
# where the program's own build path is measured; a case that proved this shape **through** our own verb would be
# partly testing itself, and booting a server to reach the same `docker run` would make one cause fail twice.
#
# The furniture is `crates/holosmith-controller/tests/fixtures/node-project/`: `package.json` and `package-lock.json` for
# `inherits@2.0.4` — one package, one tarball — the `npm-cache/` that pair resolves to, and `missing/`, a pair asking
# for `is-buffer@2.0.5`, which the cache does not hold. Byte for byte a recording, like the pi turns beside them, and
# `COPY`'d rather than filled by a `RUN`, so no gate run fetches anything: the layer is content-addressed and answers
# `CACHED` until the recorded bytes move. **To re-record the cache** when the lock moves, with the base image's own npm
# so the two versions agree by construction, and network on. The command carries `npm_config_offline=false` for a
# recording made *inside the fixture image*, where the recipe's `true` would otherwise win; `holosmith-base` sets no
# `npm_config_*` at all, so against the base it is inert rather than load-bearing (`missing/` the same way with
# `--package-lock-only`, into a cache of its own that is then thrown away):
#
#   dir=crates/holosmith-controller/tests/fixtures/node-project
#   mkdir -p target/npm-record target/npm-cache && cp "$dir/package.json" target/npm-record/
#   docker run --rm -v "$PWD/target/npm-record:/work" -v "$PWD/target/npm-cache:/cache" -w /work \
#     --user "$(id -u):$(id -g)" -e npm_config_cache=/cache -e npm_config_offline=false \
#     -e npm_config_logs_dir=/tmp/npm-logs --entrypoint npm holosmith-base:<version> install
#   cp target/npm-record/package-lock.json "$dir/"
#   rm -rf "$dir/npm-cache" && cp -a target/npm-cache "$dir/npm-cache"
#
# **Which identity measures which fact.** The invoking uid's arm is the identity fact's own subject. The second arm runs
# the same install as `60123`, an identity `holosmith-base` has no passwd entry for, in a tree `chmod -R a+rwX`'d for
# it: that is the only way the passwd-less `$HOME=/` half is measurable on a host whose own uid *is* the image's
# (`node`, 1000, on this one), and it is what makes a run as the image's own user fail here instead of passing by
# coincidence. It costs one more `docker run` and no more than that.
#
# Measured on this host (Docker 29.9.2, npm 11.19.1), the layer cache warm: the fixture build 0.45 s (0.67 s when the
# `COPY` layer is new), the invoking uid's install 0.68 s, the stranger's 0.67 s, the missing dependency 0.64 s, the
# cache's modes 0.28 s and the probe 0.35 s — **3.1 s** of containers — plus 0.5 s of housekeeping the shape costs (four
# container removals, the stranger's tree taken back from inside the image, and the tag removed): the case is **3.6 s**
# from its first `docker build` to the scratch tree's removal — 3.6–4.8 s over the runs measured here, the slow end this
# host under load. It needs `holosmith-base:<version>` on the machine, which `case_images` builds and leaves in
# place before this case runs; an absent base is that build failing and a `FAIL` here, because a `SKIP` would be a green
# run over four facts nothing measured.
case_session_build() {
  # daemon-only: the invoking uid, --network none and a cache that uid reads and cannot write
  local name=case_session_build root="$repo_root/target/verify-session-build-$$"
  local fixture="$repo_root/crates/holosmith-controller/tests/fixtures/node-project" tag logs code owner
  local version base
  local plain
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers\n' "$name"
    return 0
  fi
  plain="$("$artifact" version 2>/dev/null)" || fail "$name/version" "the artifact does not report a version"
  version="$(sed -n 's/^version //p' <<<"$plain")"
  [ -n "$version" ] || fail "$name/version" "the artifact's version report is incomplete: $plain"
  base="holosmith-base:$version"
  # The tag is this case's own, with this run's pid in it: two gate runs on one machine (two worktrees) would otherwise
  # remove each other's image, and no `hs-<project>:<digest>` or product tag is this case's to touch.
  tag="holosmith-session-build:$$"
  logs="$root/logs"

  rm -rf "$root"
  # The context and the work trees live under `$repo_root/target/`, not `$WORK`: one is a `docker build` context and the
  # others are mount sources, and a `mktemp -d` on a tmpfs `/tmp` is a directory the daemon may not be able to see —
  # which is a session's own rule for its worktree (ADR-0035) as well as this case's.
  mkdir -p "$root/context" "$root/invoking" "$root/stranger" "$root/missing" "$logs" ||
    fail "$name/mkdir" "could not make this case's scratch tree under $root"
  cp -a "$fixture/npm-cache" "$root/context/npm-cache" ||
    fail "$name/fixture" "could not copy $fixture/npm-cache into the build context, so the image would carry no cache"
  cp "$fixture/package.json" "$fixture/package-lock.json" "$root/invoking/" ||
    fail "$name/fixture" "could not copy the fixture project's lock pair into $root/invoking"
  cp "$fixture/package.json" "$fixture/package-lock.json" "$root/stranger/" ||
    fail "$name/fixture" "could not copy the fixture project's lock pair into $root/stranger"
  cp "$fixture/missing/package.json" "$fixture/missing/package-lock.json" "$root/missing/" ||
    fail "$name/fixture" "could not copy the unmatched lock pair into $root/missing"
  # A tree owned by a uid the run is not is a second failure that reads like the image's: `npm ci` cannot write
  # `/work/node_modules` and says EACCES in under a second (ADR-0128 measured it). The plain arm needs nothing — the
  # scratch tree is the invoking uid's — and the stranger's is made writable for it here.
  chmod -R a+rwX "$root/stranger" || fail "$name/chmod" "could not make $root/stranger writable for uid 60123"

  # The recipe is two instructions over the base and its whole text is here rather than in a tracked file: the `FROM`
  # interpolates the tag the artifact reports, the way `case_project_image` writes its fixture project's (ADR-0128 D1).
  # `npm_config_logs_dir` is load-bearing — npm's default is `<cache>/_logs`, which this uid cannot create, and that
  # failure puts two permission lines in front of the sentence a missing dependency is supposed to say.
  printf 'FROM %s\nCOPY npm-cache /opt/npm-cache\nENV npm_config_cache=/opt/npm-cache npm_config_offline=true npm_config_logs_dir=/tmp/npm-logs\n' \
    "$base" >"$root/context/Dockerfile" || fail "$name/recipe" "could not write the fixture project's recipe"
  code=0
  timeout 300 docker build -t "$tag" "$root/context" >"$WORK/$name.build.out" 2>&1 || code=$?
  [ "$code" -eq 0 ] ||
    fail "$name/build" \
      "the fixture project's recipe did not build (exit $code), so the base tag or the recipe is what failed and nothing below was measured: $(tail -20 "$WORK/$name.build.out")"
  assertions=$((assertions + 1))

  # The shape every run of this case takes, in **one** place: the install arms and the network probe below both go through
  # it, so a change that gave the installs a route out cannot leave the probe at `--network none` and pass over the run it
  # is supposed to speak for. `--user` stays at each call site, because which identity runs is the one thing an arm differs
  # from its sibling in.
  shape=(--network none --cpus 2 --memory 4096m)

  # <arm> <user> <tree> <bound> [docker run args…]: one `npm ci` in a session's shape, its output at
  # `$WORK/<name>.<arm>.out` and its exit status as the return value. The container is named and removed, because a
  # `timeout` kills the CLI and not the container — and one of the arms below expects a non-zero exit, so a bare
  # `|| fail` at a call site could not tell that from a docker that never ran.
  npm_ci() {
    local arm="$1" user="$2" tree="$3" bound="$4" status=0
    shift 4
    timeout "$bound" docker run --rm --name "hs_session_build_$$_$arm" --user "$user" "${shape[@]}" \
      -v "$tree:/work" -w /work "$@" \
      --entrypoint npm "$tag" ci >"$WORK/$name.$arm.out" 2>&1 || status=$?
    timeout 60 docker rm -f "hs_session_build_$$_$arm" >/dev/null 2>&1 || true
    return "$status"
  }

  # The invoking uid, with npm's log directory mounted so the one place npm may write is observable from here. A bare
  # `npm ci` — no flag, no mount over the cache — because the image's own `npm_config_*` environment is the fact.
  code=0
  npm_ci invoking "$(id -u):$(id -g)" "$root/invoking" 120 -v "$logs:/tmp/npm-logs" || code=$?
  [ "$code" -eq 0 ] ||
    fail "$name/invoking" \
      "a bare npm ci exited $code as the invoking uid with --network none, so the install did not come out of the image: $(tail -20 "$WORK/$name.invoking.out")"
  assertions=$((assertions + 1))
  # The install wrote as that uid and not as root and not as the image's own user: `node_modules` is the tree a session's
  # build writes, and whose it is is the whole of the first fact.
  [ "$(stat -c '%u:%g' "$root/invoking/node_modules" 2>/dev/null)" = "$(id -u):$(id -g)" ] ||
    fail "$name/invoking/owner" \
      "the install left node_modules owned by $(stat -c '%u:%g' "$root/invoking/node_modules" 2>/dev/null || printf 'nothing'), not by the invoking uid $(id -u):$(id -g)"
  assertions=$((assertions + 1))
  # And nothing else was written: the cache in the image is root's and read-only for this uid, so the log the recipe moves
  # to `/tmp` is the whole of what npm writes, and it landed there.
  [ -n "$(find "$logs" -name '*-debug-0.log' -print -quit)" ] ||
    fail "$name/invoking/log" \
      "npm wrote no debug log under the mount at /tmp/npm-logs, so its writes did not land where the recipe sends them: $(ls -a "$logs")"
  assertions=$((assertions + 1))
  # The other half of `readable`: a cache this uid can read is not a cache it may write. "Read-only" here is that this
  # run cannot write it — find's `-writable`, asked as the run's own identity — not a claim about the group or other
  # bits, which are the checkout's umask rather than the repository's: git records no mode beyond a file's exec bit, and
  # a `-perm /022` arm measured the shell that made the worktree. Which is why the recipe moves npm's log to `/tmp`,
  # since npm's default is `<cache>/_logs` and it would have to create that inside the cache. The log assertion above
  # cannot see a recipe that loosened the cache, because the mount answers the log wherever the cache allows a write
  # too; this one names every entry that broke either half, after the installs that could have moved it.
  code=0
  timeout 60 docker run --rm --user "$(id -u):$(id -g)" "${shape[@]}" --entrypoint find "$tag" \
    /opt/npm-cache \( ! -user 0 -o ! -group 0 -o -writable \) -printf '%u:%g %m %p\n' \
    >"$WORK/$name.cache.out" 2>&1 || code=$?
  [ "$code" -eq 0 ] && [ ! -s "$WORK/$name.cache.out" ] ||
    fail "$name/cache/mode" \
      "the image's cache is not root's read-only tree (exit $code), so the run could write into it: $(head -3 "$WORK/$name.cache.out")"
  assertions=$((assertions + 1))

  # The stranger: an identity the image has never heard of, whose `$HOME` is `/` and unwritable. The same install has to
  # work, from the same cache, in a tree that uid can write — and this is the arm a run as the image's own user fails,
  # which a uid comparison alone cannot do on a host where the two are one identity.
  code=0
  npm_ci stranger 60123:60123 "$root/stranger" 120 || code=$?
  # The tree is taken back from **inside** the image before either assertion below can fail, and that order is the
  # point: npm made `node_modules` 0755 for uid 60123, so `rm -rf` as this uid cannot unlink inside it and `chmod`
  # cannot take what it does not own — and a `target/verify-*` tree the invoking uid cannot remove is one the gate's own
  # sweep fails on for every later run. `--user 0:0` because the base's own user is `node`, the identity this line
  # exists to undo; `/scratch` itself stays, as the mount it is, and only this arm's tree is under it.
  owner="$(stat -c '%u:%g' "$root/stranger/node_modules" 2>/dev/null || printf 'nothing')"
  timeout 60 docker run --rm --user 0:0 -v "$root/stranger:/scratch" --entrypoint sh "$tag" \
    -c 'rm -rf /scratch/*' >/dev/null 2>&1 || true
  [ "$code" -eq 0 ] ||
    fail "$name/stranger" \
      "a bare npm ci exited $code as 60123, an identity the image has no passwd entry for whose HOME is /, so the build needed a home: $(tail -20 "$WORK/$name.stranger.out")"
  assertions=$((assertions + 1))
  [ "$owner" = "60123:60123" ] ||
    fail "$name/stranger/owner" \
      "the install for 60123 left node_modules owned by $owner, so the run was not that identity"
  assertions=$((assertions + 1))

  # A dependency the image does not hold: npm's own sentence, in the time a successful install takes, because the recipe
  # sets `npm_config_offline`. Without it the same run is a registry complaint — `EAI_AGAIN`, and 70 s of getaddrinfo
  # retries on this host — which is what the bound below turns into a named failure instead of a slow one.
  code=0
  npm_ci missing "$(id -u):$(id -g)" "$root/missing" 20 || code=$?
  [ "$code" -ne 0 ] ||
    fail "$name/missing/exit" \
      "npm ci exited 0 on a lock the cache does not hold, so the package came from somewhere other than the image"
  [ "$code" -ne 124 ] ||
    fail "$name/missing/hang" \
      "a cache miss did not answer inside 20 s, so it tried the network instead of saying so: $(tail -5 "$WORK/$name.missing.out")"
  assertions=$((assertions + 1))
  if ! grep -q 'npm error code ENOTCACHED' "$WORK/$name.missing.out" ||
    ! grep -q 'is-buffer' "$WORK/$name.missing.out"; then
    fail "$name/missing/sentence" \
      "a lock the cache does not hold did not answer with npm's ENOTCACHED sentence naming the package: $(tail -6 "$WORK/$name.missing.out")"
  fi
  assertions=$((assertions + 1))

  # The network is not there, which is the other half of `offline`: an address outside the container has no route, so
  # nothing above could have resolved a dependency. Under a bridge network the same probe answers `answered` or
  # `TimeoutError` (this host's sandbox lets the SYN out and never answers), and the case fails by name instead of
  # passing over a run that had a way to fetch.
  code=0
  timeout 60 docker run --rm --name "hs_session_build_$$_network" --user "$(id -u):$(id -g)" "${shape[@]}" \
    --entrypoint node "$tag" \
    -e 'fetch("http://192.0.2.1/", { signal: AbortSignal.timeout(3000) }).then(() => console.log("answered"), (e) => console.log((e.cause && e.cause.code) || e.name))' \
    >"$WORK/$name.network.out" 2>&1 || code=$?
  timeout 60 docker rm -f "hs_session_build_$$_network" >/dev/null 2>&1 || true
  [ "$code" -eq 0 ] && [ "$(tr -d '[:space:]' <"$WORK/$name.network.out")" = "ENETUNREACH" ] ||
    fail "$name/network" \
      "a fetch from the build's own container answered '$(tr -d '[:space:]' <"$WORK/$name.network.out" || true)' (exit $code), so this run had a route out and nothing here measured a session's network"
  assertions=$((assertions + 1))

  # The image is this case's alone and goes on a green run, with the scratch tree the arms wrote into.
  timeout 120 docker image rm -f "$tag" >/dev/null 2>&1 || true
  rm -rf "$root"
}

# `holosmith image run <project> -- <cmd>`: one command in a project's image, in a session's shape.
#
# The verb exists because a project that wants to check its image in its own CI would otherwise reproduce a session's
# container by hand, and the one flag every hand-written copy gets wrong is `--user` (ADR-0087): root passes, the
# image's own user passes, and the invoking uid — the one a session actually uses, which may have no passwd entry
# inside the image — is the only one that shows whether the image can write the tree it is given. The line the verb
# prints is the whole shape, so a pipeline that cannot have holosmith is handed that line instead (ADR-0130).
#
# **This case uses the verb, and `case_session_build` may not**: a case that proved the shape through our own verb
# would be partly testing itself. This one's subject *is* the verb, so what it asserts is the line and the three facts
# the line is about — the command's own exit status, the identity it ran as, and the directory it ran in.
#
# `case_image_run` is separate from `case_session_build` for that reason, and it is seconds: one `docker build` of a
# two-line recipe over the base `case_images` leaves in place — answered from the layer cache on every run
# after the first — and three `docker run`s at about 0.7 s each. The base is a fixture project's `FROM` and nothing
# else, so no gate run fetches anything.
case_image_run() {
  # daemon-only: one docker run in the session's shape, and the image it builds over the base
  local name=case_image_run root="$repo_root/target/verify-image-run-$$"
  local projects="$root/projects" repo="$root/projects/tagged" data="$root/data"
  local version base plain code line image work
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (tests/image_cli.rs covers the verb'"'"'s refusals)\n' "$name"
    return 0
  fi
  plain="$("$artifact" version 2>/dev/null)" || fail "$name/version" "the artifact does not report a version"
  version="$(sed -n 's/^version //p' <<<"$plain")"
  [ -n "$version" ] || fail "$name/version" "the artifact's version report is incomplete: $plain"
  base="holosmith-base:$version"
  # The base is what `case_images` builds earlier in this same run, so its absence is this run failing rather
  # than a fact about the machine: a `SKIP` here would be a green gate over the facts below, nothing measured.
  docker image inspect "$base" >/dev/null 2>&1 ||
    fail "$name/base" "no $base, so nothing here was measured: case_images builds it and runs first"
  # The scratch tree is under `target/` and not `$WORK`, because its projects root is a **mount source**: a
  # `mktemp -d` on a tmpfs `/tmp` is a directory the daemon creates empty rather than mounts (ADR-0035).
  rm -rf "$root"
  mkdir -p "$repo/docker" "$data" "$root/elsewhere" ||
    fail "$name/mkdir" "could not make this case's scratch tree under $root"
  # The recipe's first line is this run's id: `hs-tagged:<digest>` is a content address over the recipe's bytes, so
  # two gate runs on one machine — two worktrees — would otherwise share one tag and each remove the other's image.
  printf '# gate run %s\nFROM %s\n' "$$" "$base" >"$repo/docker/Dockerfile" ||
    fail "$name/recipe" "could not write the fixture project's recipe"
  # The three limits are the file's, and not left at their defaults: the line below asserts what they say, so a verb
  # that read the numbers from somewhere other than this config would fail here.
  printf 'owner = "%s"\nbackend = "stub"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\ncontainer_cpus = 1\ncontainer_memory_mb = 512\ncontainer_pids = 128\nmin_free_gb = 1\n' \
    "$owner" "$projects" "$data" "$base" >"$WORK/config-image-run.toml"

  # One command as the data root's owner: the uid it ran as, the directory it started in, and a file it wrote, whose
  # owner is the identity fact — the tree is the invoking uid's, so anything else is a container that could not write
  # the tree it was given.
  code=0
  # build-status: `image run`'s own build is a `FROM` over the base, so no pinned fetch can answer 4 through it.
  "$artifact" image run tagged --config "$WORK/config-image-run.toml" -- \
    sh -c 'id -u; pwd; touch /work/probe && stat -c "%u" /work/probe' \
    >"$WORK/$name.ok.out" 2>"$WORK/$name.ok.err" || code=$?
  [ "$code" -eq 0 ] ||
    fail "$name/run" "image run exited $code: $(tail -5 "$WORK/$name.ok.err")"
  assertions=$((assertions + 1))
  check "$name/run/uid" "$(id -u)" "$(sed -n '1p' "$WORK/$name.ok.out")"
  check "$name/run/workdir" "/work" "$(sed -n '2p' "$WORK/$name.ok.out")"
  check "$name/run/owner" "$(id -u)" "$(sed -n '3p' "$WORK/$name.ok.out")"
  # The project's checkout is where the run started, which is the default the verb promises.
  [ -f "$repo/probe" ] ||
    fail "$name/run/checkout" "the run wrote no probe into the project's checkout, so /work was not $repo"
  assertions=$((assertions + 1))
  # The build's whole log is under the data root the config named, which is what proves the verb took its roots from
  # that file and used the same build a create does rather than a second one.
  [ -f "$data/images/hs-tagged.log" ] ||
    fail "$name/log" "no $data/images/hs-tagged.log: the verb's build kept no log under the config's data root"
  assertions=$((assertions + 1))

  # The line: the whole shape in one place, which is what a project pastes into a pipeline that cannot have holosmith.
  # It is parsed **before** the image, because the image is the line's own word: `projectimage` is the one composer of
  # `hs-<project>:<digest>`, so a case that spelled the tag here would be a second composer, and a listing of the
  # daemon's `hs-tagged:*` is every gate run's — two runs on one machine would each read, and later remove, the
  # other's image.
  line="$(sed -n 's/^holosmith: image run: \(docker run .*\)$/\1/p' "$WORK/$name.ok.err")"
  [ -n "$line" ] || fail "$name/line" "the verb printed no \`docker run\` line: $(cat "$WORK/$name.ok.err")"
  image="$(tr ' ' '\n' <<<"$line" | sed -n 's/^\(hs-tagged:[0-9a-f]\{1,\}\)$/\1/p' | head -1)"
  [ -n "$image" ] || fail "$name/line/image" "the printed line names no hs-tagged image: $line"
  docker image inspect "$image" >/dev/null 2>&1 ||
    fail "$name/line/image" "the printed line names $image and this daemon has no such image: $line"
  assertions=$((assertions + 1))
  for want in \
    " -i " " --rm " " --init " " --cap-drop ALL " " --security-opt no-new-privileges " \
    " --workdir /work " " --cpus 1 " " --memory 512m " " --pids-limit 128 " \
    " --user $(id -u):$(id -g) " " --network none " " -v $repo:/work "; do
    case " $line " in
      *"$want"*) ;;
      *) fail "$name/line/flags" "the printed line is missing '$want': $line" ;;
    esac
    assertions=$((assertions + 1))
  done

  # The command's own status is the verb's: 7 here, handed back rather than translated, and the verb adds no code of its
  # own to it.
  code=0
  # build-status: this arm's fact is that 7 is handed back, and the build behind the run fetches nothing.
  "$artifact" image run tagged --config "$WORK/config-image-run.toml" -- sh -c 'exit 7' \
    >/dev/null 2>"$WORK/$name.exit.err" || code=$?
  [ "$code" -eq 7 ] ||
    fail "$name/exit" "image run exited $code for a command that exits 7: $(tail -2 "$WORK/$name.exit.err")"
  assertions=$((assertions + 1))

  # `--work` overrides the checkout: the same run, in a directory the case made, finds the file only that directory
  # has. Without the flag this run would see the checkout and not this marker.
  printf 'elsewhere\n' >"$root/elsewhere/marker"
  code=0
  # build-status: the same build as the two runs above, and the code read here is the substitution's own.
  work="$("$artifact" image run tagged --config "$WORK/config-image-run.toml" --work "$root/elsewhere" -- \
    sh -c 'pwd; cat /work/marker' 2>"$WORK/$name.work.err")" || code=$?
  [ "$code" -eq 0 ] ||
    fail "$name/work/exit" "image run --work exited $code: $(tail -3 "$WORK/$name.work.err")"
  check "$name/work/pwd" "$(printf '/work\nelsewhere')" "$work"
  assertions=$((assertions + 1))

  # The image is this case's alone and goes on a green run, with the scratch tree the runs wrote into.
  timeout 120 docker image rm -f "$image" >/dev/null 2>&1 || true
  rm -rf "$root"
}

# A host build imports and exports its machine build cache scope, and `--force` rebuilds without importing it.
#
# The recipe is one `RUN` over the base `case_images` leaves in place, so nothing here fetches. The `docker` stand-in
# records each invocation's argv: the first build exports the project scope and imports nothing (there is no index),
# the second imports and exports after the tag is removed, and the third `--force` passes `--no-cache` with the export
# and without the import. The build log the product writes under `<data>/images/hs-cacheprobe.log` proves reuse
# (`CACHED`) and that `--force` bypassed it. The artifact runs with `HOLOSMITH_BUILD_CACHE` unset because this case
# measures host mode even when the gate runs inside a cache-mounted Sysbox session.
case_build_cache() {
  # daemon-only: a real docker build writes and imports the host cache scopes
  local name=case_build_cache root="$repo_root/target/verify-build-cache-$$"
  local projects="$root/projects" repo="$root/projects/cacheprobe" data="$root/data"
  local plain version base real status image argv1 argv2 argv3
  local scope build_log
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (tests/image_cli.rs covers the verb'"'"'s refusals)\n' "$name"
    return 0
  fi
  plain="$("$artifact" version 2>/dev/null)" || fail "$name/version" "the artifact does not report a version"
  version="$(sed -n 's/^version //p' <<<"$plain")"
  base="holosmith-base:$version"
  [ -n "$version" ] || fail "$name/version" "the artifact's version report is incomplete: $plain"
  if ! docker image inspect "$base" >/dev/null 2>&1; then
    skip 'SKIP %s: no %s (case_images builds it and runs first)\n' "$name" "$base"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$repo/docker" "$data" "$root/bin" ||
    fail "$name/mkdir" "could not create $root"
  # The recipe's first line is this run's id: `hs-cacheprobe:<digest>` is a content address over the recipe's bytes, so
  # two gate runs on one machine — two worktrees — would otherwise share one tag and each remove the other's image.
  printf '# gate run %s\nFROM %s\nRUN echo holosmith-cache-probe > /tmp/hs-cache-probe\n' "$$" "$base" \
    >"$repo/docker/Dockerfile" || fail "$name/recipe" "could not write the fixture recipe"
  printf 'owner = "%s"\nbackend = "docker"\nprojects_root = "%s"\ndata_root = "%s"\nbase_image = "%s"\nmin_free_gb = 1\nmachine_build_cache_gb = 10\n' \
    "$owner" "$projects" "$data" "$base" >"$WORK/config-build-cache.toml"
  chmod 0644 "$WORK/config-build-cache.toml" || fail "$name/config" "could not set the config to 0644"
  real="$(command -v docker)"
  cat >"$root/bin/docker" <<'SHIM'
#!/bin/sh
if [ "${1:-}" = "-H" ]; then shift 2; fi
if [ "${1:-}" = "build" ]; then
  printf '%s\n' "$*" >> "$HS_BUILD_CACHE_ARGV_LOG"
fi
exec "$HS_BUILD_CACHE_REAL_DOCKER" "$@"
SHIM
  chmod 0755 "$root/bin/docker" || fail "$name/bin" "could not make the docker stand-in executable"
  scope="$data/cache/buildkit/projects/cacheprobe"
  build_log="$data/images/hs-cacheprobe.log"

  status=0
  # build-status: the fixture recipe only copies from the existing base and fetches nothing, so the status is the build's own.
  env -u HOLOSMITH_BUILD_CACHE DOCKER_BUILDKIT=1 PATH="$root/bin:$PATH" HS_BUILD_CACHE_REAL_DOCKER="$real" HS_BUILD_CACHE_ARGV_LOG="$root/build1.argv" \
    "$artifact" --config "$WORK/config-build-cache.toml" image build cacheprobe \
    >"$root/build1.log" 2>&1 || status=$?
  check "$name/build1/exit" 0 "$status"
  # `image build` answers `built <tag>` on stdout: this run's own content-addressed tag, never another run's.
  image="$(sed -n 's/^built \(hs-cacheprobe:[0-9a-f]\{1,\}\)$/\1/p' "$root/build1.log" | head -1)"
  [ -n "$image" ] ||
    fail "$name/build1/tag" "image build cacheprobe left no hs-cacheprobe tag: $(tail -10 "$root/build1.log")"
  scratch_image="$image"
  assertions=$((assertions + 1))
  [ -f "$scope/index.json" ] ||
    fail "$name/build1/index" "the first build exported no cache index at $scope"
  assertions=$((assertions + 1))
  argv1="$(cat "$root/build1.argv" 2>/dev/null || true)"
  case " $argv1 " in
    *" --cache-to type=local,dest=$scope,mode=max "*) assertions=$((assertions + 1)) ;;
    *) fail "$name/build1/cache-to" "the first build did not export the project scope: $argv1" ;;
  esac
  case " $argv1 " in
    *" --cache-from "*) fail "$name/build1/cache-from" "the first build imported a cache with no index: $argv1" ;;
    *) assertions=$((assertions + 1)) ;;
  esac

  timeout 120 docker image rm -f "$image" >/dev/null 2>&1 || true
  if docker image inspect "$image" >/dev/null 2>&1; then
    fail "$name/build1/removed" "$image survived its removal before the cache reuse build"
  fi
  assertions=$((assertions + 1))

  status=0
  # build-status: the fixture recipe only copies from the existing base and fetches nothing, so the status is the build's own.
  env -u HOLOSMITH_BUILD_CACHE DOCKER_BUILDKIT=1 PATH="$root/bin:$PATH" HS_BUILD_CACHE_REAL_DOCKER="$real" HS_BUILD_CACHE_ARGV_LOG="$root/build2.argv" \
    "$artifact" --config "$WORK/config-build-cache.toml" image build cacheprobe \
    >"$root/build2.log" 2>&1 || status=$?
  check "$name/build2/exit" 0 "$status"
  [ -f "$scope/index.json" ] ||
    fail "$name/build2/index" "the second build lost the cache index at $scope"
  assertions=$((assertions + 1))
  [ -f "$build_log" ] ||
    fail "$name/build2/log" "the second build wrote no image build log at $build_log"
  assertions=$((assertions + 1))
  argv2="$(cat "$root/build2.argv" 2>/dev/null || true)"
  case " $argv2 " in
    *" --cache-from type=local,src=$scope "*) assertions=$((assertions + 1)) ;;
    *) fail "$name/build2/cache-from" "the second build did not import the project scope: $argv2" ;;
  esac
  case " $argv2 " in
    *" --cache-to type=local,dest=$scope,mode=max "*) assertions=$((assertions + 1)) ;;
    *) fail "$name/build2/cache-to" "the second build did not export the project scope: $argv2" ;;
  esac
  if grep -qF 'RUN echo holosmith-cache-probe' "$build_log" &&
    awk '/RUN echo holosmith-cache-probe/ { id=$1; looking=1; next }
      looking { if (index($0, id) == 1) { if ($0 ~ /CACHED/) cached=1; if ($0 ~ /DONE|CACHED/) looking=0 } else looking=0 }
      END { exit cached ? 0 : 1 }' "$build_log"; then
    assertions=$((assertions + 1))
  else
    fail "$name/build2/reuse" "the second build did not reuse the cache: $(cat "$build_log")"
  fi

  status=0
  # build-status: the fixture recipe only copies from the existing base and fetches nothing, so the status is the build's own.
  env -u HOLOSMITH_BUILD_CACHE DOCKER_BUILDKIT=1 PATH="$root/bin:$PATH" HS_BUILD_CACHE_REAL_DOCKER="$real" HS_BUILD_CACHE_ARGV_LOG="$root/build3.argv" \
    "$artifact" --config "$WORK/config-build-cache.toml" image build cacheprobe --force \
    >"$root/build3.log" 2>&1 || status=$?
  check "$name/build3/exit" 0 "$status"
  [ -f "$build_log" ] ||
    fail "$name/build3/log" "the forced build wrote no image build log at $build_log"
  assertions=$((assertions + 1))
  docker image inspect "$image" >/dev/null 2>&1 ||
    fail "$name/build3/tag" "the forced build left no $image"
  assertions=$((assertions + 1))
  argv3="$(cat "$root/build3.argv" 2>/dev/null || true)"
  case " $argv3 " in
    *" --no-cache "*) assertions=$((assertions + 1)) ;;
    *) fail "$name/build3/no-cache" "--force did not pass --no-cache: $argv3" ;;
  esac
  case " $argv3 " in
    *" --cache-to type=local,dest=$scope,mode=max "*) assertions=$((assertions + 1)) ;;
    *) fail "$name/build3/cache-to" "the forced build did not keep its export: $argv3" ;;
  esac
  case " $argv3 " in
    *" --cache-from "*) fail "$name/build3/cache-from" "the forced build imported a cache: $argv3" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  if grep -qF 'RUN echo holosmith-cache-probe' "$build_log" &&
    awk '/RUN echo holosmith-cache-probe/ { id=$1; looking=1; next }
      looking { if (index($0, id) == 1) { if ($0 ~ /CACHED/) cached=1; if ($0 ~ /DONE|CACHED/) looking=0 } else looking=0 }
      END { exit cached ? 1 : 0 }' "$build_log"; then
    assertions=$((assertions + 1))
  else
    fail "$name/build3/rebuild" "the forced build answered its recipe step from the cache: $(cat "$build_log")"
  fi

  timeout 120 docker image rm -f "$image" >/dev/null 2>&1 || true
  scratch_image=""
  rm -rf "$root" "$WORK/config-build-cache.toml"
}

# A root invocation is refused with one sentence, before any verb or flag is read (ADR-0090). The gate runs as the
# operator and may not become root, so the container is what supplies uid 0: a root filesystem imported from this
# case's own directory holds the shipped artifact and nothing else, and the container runs it as root — the one uid
# the decision is about — on the same kernel and the same procfs the guard reads. A static artifact needs no image,
# no base and no network, and the daemon is the only thing this case needs that the gate does not already have.
#
# What it does **not** measure is written where it belongs: `tests/root_refusal.rs` covers the decision for every verb
# clap knows, and the host run below is the complement this case can state — the same binary as this account is not
# refused.
case_root_refusal() {
  # daemon-only: a uid the image has no passwd entry for, which only a real run shows
  local name=case_root_refusal root="$repo_root/target/verify-root-refusal-$$" status answer
  if ! command -v docker >/dev/null 2>&1; then
    skip 'SKIP %s: no docker CLI (tests/root_refusal.rs covers the decision for every verb)\n' "$name"
    return 0
  fi
  if ! docker info >/dev/null 2>&1; then
    skip 'SKIP %s: no Docker daemon answers (tests/root_refusal.rs covers the decision for every verb)\n' "$name"
    return 0
  fi
  rm -rf "$root"
  mkdir -p "$root/rootfs"
  install -m 0755 "$artifact" "$root/rootfs/holosmith" ||
    fail "$name/copy" "could not put the artifact in the image root"
  tar -C "$root/rootfs" -cf "$root/rootfs.tar" . ||
    fail "$name/tar" "could not make the image root"
  root_refusal_image="holosmith-gate-root-refusal:$$"
  docker image rm -f "$root_refusal_image" >/dev/null 2>&1 || true
  docker import - "$root_refusal_image" <"$root/rootfs.tar" >/dev/null 2>"$root/import.err" ||
    fail "$name/import" "docker could not import the image root: $(cat "$root/import.err")"
  status=0
  # Explicit root: a session's Docker CLI shim defaults `run` to the session uid when no `--user` is given, and
  # this arm's subject is what the binary does when a container really runs it as root.
  answer="$(docker run --rm --user 0:0 "$root_refusal_image" /holosmith version 2>"$root/err")" || status=$?
  check "$name/exit" 1 "$status"
  check "$name/stdout" "" "$answer"
  check "$name/sentence" "this runs as you, drop the sudo: holosmith version" "$(cat "$root/err")"
  # The other half: the same binary, and an ordinary account, gets its version rather than the sentence.
  status=0
  "$artifact" version >/dev/null 2>&1 || status=$?
  check "$name/ordinary" 0 "$status"
  docker image rm -f "$root_refusal_image" >/dev/null 2>&1 || true
  root_refusal_image=""
  rm -rf "$root"
}

# the `--full` from the shipped artifact, at **item 10 §7's moment**: the machine is already serving, which
# is what makes the four additions meaningful — the self-test has a daemon to run in, all four proxies exist because
# `serve`'s boot started them, the ports are held by this machine's own server (the pass `--quick` fails on), and
# the image's pi version is a fact about the image the config names.
#
# **The report is measured here with no daemon at all, and that arm is the case's** (ADR-0188). The 20 findings this
# machine's report carries divide by what answering one needs. **One** is an HTTP question — the pre-flight's `GET
# /_ping`, the only place this build speaks the daemon's API, which `fake_docker_ping` answers — and it is the report's
# `docker: pass`. **Four** are a container's existence read by name, which the ledger `fake_docker_bookkeeping`
# answers, and they are the four `proxy` lines. **Two** have a container's *process* as their subject: the isolation
# probe, and the image's `pi --version`, a `docker run` whose label read (`docker image inspect`) is only reached once
# that run has answered. A stand-in that runs nothing answers neither, so both lines are reported with the stand-in's
# own sentence rather than a measurement — `network: unknown` and `image: fail` — and measuring them is the real arm's.
# The rest are this machine's files and programs, and this arm measures them.
#
# Each arm stops the shared boot, serves its own machine, and then puts the **shared boot back** before it returns.
# That closing boot is not tidying: `case_project_create` is appended after this case and addresses the phase's own
# boot through `$port` and `$WORK/config.toml`, so an arm that left its own machine listening failed the next case on
# a refused connection rather than on anything it measured. The arm that runs no container has always put the shared
# boot back; the arm over a daemon that runs containers did not, and a machine with a daemon is the one every
# promotion's gate runs on. The proxies outlive the last server, as they outlive every server (`serve` starts them;
# nothing stops them), so they are read here and not removed — `broker_daemon` is the one cargo test that minds, and it
# skips rather than replacing a live proxy.
#
# `tests/doctor.rs` is where the decision is proven for the machines this one cannot be: the arms its fake `Machine`
# produces are the ones a run cannot otherwise reach.
case_doctor_full() {
  local name=case_doctor_full image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
  local root="$repo_root/target/verify-doctor-full-$$"
  local data="$root/data" control status=0 pinned proxy bin state sock saved_path
  if ! command -v python3 >/dev/null 2>&1; then
    skip 'SKIP %s: no python3 to answer `_ping` (tests/doctor.rs covers the arms)\n' "$name"
    return 0
  fi
  sock="$WORK/docker-doctor-full.sock"
  unix_socket_fits "$name" "$sock" || return 0
  stop_controller
  rm -rf "$root"
  install -d -m 0755 "$data" "$root/projects" "$root/bin" || fail "$name/mkdir" "could not create fixture tree"
  bin="$root/bin"
  control="$(free_port)" || fail "$name/port" "could not ask the kernel for a port"
  printf 'owner = "%s"\nbackend = "docker"\nmax_live_sessions = 1\nprojects_root = "%s"\nbase_image = "%s"\ndata_root = "%s"\ncontrol_listen = "127.0.0.1:%s"\ndocker_host = "unix://%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$image" "$data" "$control" "$sock" >"$WORK/config-doctor-full.toml"
  chmod 0644 "$WORK/config-doctor-full.toml"
  socket_pid="$(fake_docker_ping "$sock")"
  for _ in $(seq 1 100); do [ -S "$sock" ] && break; sleep 0.05; done
  [ -S "$sock" ] || fail "$name/socket" "the fake daemon socket never appeared"
  state="$root/docker"
  fake_docker_bookkeeping "$bin" "$state"
  for proxy in egress key mcp pinned; do
    fake_docker_container "$state" "$(proxy_container_name "$proxy")" running >/dev/null
  done
  saved_path="$PATH"
  export PATH="$bin:$PATH" HS_FAKE_DOCKER="$state"
  controller_err="$WORK/$name.controller.err"
  local boot_data
  boot_data="$(boot_data_dir "$data")"
  start_broker_for "$WORK/config-doctor-full.toml" "$boot_data" "$name" broker_pid
  : >"$WORK/$name.controller.out"
  : >"$controller_err"
  "${artifact%/*}/holosmith-controller" --config "$WORK/config-doctor-full.toml" --data-dir "$boot_data" \
    --admin-dir "$WORK/data/run" >"$WORK/$name.controller.out" 2>"$controller_err" &
  controller_pid=$!
  wait_for_banner "$controller_pid" "$controller_err" "$name/controller" controller
  grep -q '^control_listen 127.0.0.1:' "$controller_err" ||
    fail "$name/controller" "the controller did not bind: $(cat "$controller_err")"
  assertions=$((assertions + 1))

  "$artifact" doctor --full --config "$WORK/config-doctor-full.toml" \
    >"$WORK/$name.out" 2>"$WORK/$name.err" || status=$?
  grep -qx 'doctor: full' "$WORK/$name.out" ||
    fail "$name/header" "the report does not name its depth: $(cat "$WORK/$name.out")"
  grep -q "^docker: pass: " "$WORK/$name.out" ||
    fail "$name/docker" "the fake daemon is not a pass: $(cat "$WORK/$name.out")"
  for check in git merge disk database archive; do
    grep -q "^$check: pass: " "$WORK/$name.out" ||
      fail "$name/$check" "$check did not pass: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  for proxy in egress key mcp pinned; do
    local pname; pname="$(proxy_container_name "$proxy")"
    grep -q "^proxy: pass: .*$pname" "$WORK/$name.out" ||
      fail "$name/proxy/$proxy" "no proxy pass line for $pname: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  grep -q '^controller: pass: ' "$WORK/$name.out" ||
    fail "$name/controller/pass" "the running controller is not a pass: $(cat "$WORK/$name.out")"
  for check in openssl network image tool-key linear; do
    grep -q "^$check: " "$WORK/$name.out" ||
      fail "$name/$check" "$check has no line: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  for check in ports perms sysbox tailscale; do
    if grep -q "^$check: " "$WORK/$name.out"; then
      fail "$name/absent/$check" "full printed a removed check '$check': $(cat "$WORK/$name.out")"
    fi
    assertions=$((assertions + 1))
  done
  grep -q '^doctor: [0-9]* findings: [0-9]* pass, [0-9]* fail, ' "$WORK/$name.out" ||
    fail "$name/tally" "the report has no tally: $(cat "$WORK/$name.out")"
  assertions=$((assertions + 1))

  export PATH="$saved_path"
  unset HS_FAKE_DOCKER
  stop_controller
  kill "$socket_pid" 2>/dev/null || true
  wait "$socket_pid" 2>/dev/null || true
  socket_pid=""
  rm -rf "$root"
  start_controller

  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1 &&
    docker image inspect "$image" >/dev/null 2>&1; then
    doctor_full_on_a_daemon "$name" "$image"
  else
    printf 'note %s: no Docker daemon with %s answers, so the real full arm was not measured\n' "$name" "$image"
  fi
}

# The real arm: `doctor --full` over a daemon and an image, where the two container questions are answered and the
# report's tally is zero failures.
doctor_full_on_a_daemon() {
  local name="$1" image="$2"
  local root="$repo_root/target/verify-doctor-real-$$"
  local data="$root/data" control status=0 pinned proxy
  stop_controller
  rm -rf "$root"
  install -d -m 0755 "$data" "$root/projects" || fail "$name/mkdir" "could not create fixture tree"
  control="$(free_port)" || fail "$name/port" "could not ask the kernel for a port"
  printf 'owner = "%s"\nbackend = "docker"\nmax_live_sessions = 1\nprojects_root = "%s"\nbase_image = "%s"\ndata_root = "%s"\ncontrol_listen = "127.0.0.1:%s"\nmin_free_gb = 1\nidle_stop_min = 0\n' \
    "$owner" "$root/projects" "$image" "$data" "$control" >"$WORK/config-doctor-full.toml"
  chmod 0644 "$WORK/config-doctor-full.toml"
  if ! ensure_gate_proxies; then
    printf 'note %s: the fixed proxy fixtures are unavailable (%s), so the real full arm was not measured\n' "$name" "${gate_proxy_state:-unavailable}"
    start_controller
    return 0
  fi
  controller_err="$WORK/$name.controller.err"
  local boot_data
  boot_data="$(boot_data_dir "$data")"
  start_broker_for "$WORK/config-doctor-full.toml" "$boot_data" "$name" broker_pid
  : >"$WORK/$name.controller.out"
  : >"$controller_err"
  "${artifact%/*}/holosmith-controller" --config "$WORK/config-doctor-full.toml" --data-dir "$boot_data" \
    --admin-dir "$WORK/data/run" >"$WORK/$name.controller.out" 2>"$controller_err" &
  controller_pid=$!
  wait_for_banner "$controller_pid" "$controller_err" "$name/controller" controller
  "$artifact" doctor --full --config "$WORK/config-doctor-full.toml" \
    >"$WORK/$name.out" 2>"$WORK/$name.err" || status=$?
  [ "$status" -eq 0 ] ||
    fail "$name/exit" "doctor --full exited $status on a serving machine: $(cat "$WORK/$name.out" "$WORK/$name.err")"
  grep -qx 'doctor: full' "$WORK/$name.out" || fail "$name/header" "the report does not name full: $(cat "$WORK/$name.out")"
  for check in network image controller; do
    grep -q "^$check: pass: " "$WORK/$name.out" ||
      fail "$name/$check" "$check did not pass while the machine serves: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  for proxy in egress key mcp pinned; do
    local pname; pname="$(proxy_container_name "$proxy")"
    grep -q "^proxy: pass: .*$pname" "$WORK/$name.out" ||
      fail "$name/proxy/$proxy" "$pname is not reported up: $(cat "$WORK/$name.out")"
    assertions=$((assertions + 1))
  done
  pinned="$(compose_build_arg "$repo_root" HOLOSMITH_PI_VERSION)"
  grep -q "^image: pass: .*pi $pinned" "$WORK/$name.out" ||
    fail "$name/image" "the image pass does not name the pinned pi: $(cat "$WORK/$name.out")"
  assertions=$((assertions + 1))
  grep -q '^doctor: [0-9]* findings: [0-9]* pass, 0 fail, ' "$WORK/$name.out" ||
    fail "$name/tally" "the tally is not zero failures: $(cat "$WORK/$name.out")"
  assertions=$((assertions + 1))
  if docker network ls --format '{{.Name}}' 2>/dev/null | grep -qxF "$(probe_network_name)"; then
    fail "$name/network_left" "the self-test's network outlived doctor"
  fi
  assertions=$((assertions + 1))
  stop_controller
  start_controller
}

# the app's New project press, end to end from the artifact: `POST /api/projects` makes a project on `master` holding
# its own `holosmith.toml` in one commit, a second press is refused, `GET /api/projects` names it, and a create in it is
# accepted — a project with no recipe runs the base image (ADR-0189).
#
# **The create's image is `doctor`'s line and not a container's.** The shared boot is a stub backend, so nothing starts a
# container here: what "runs the base image" means for this project is that the resolver answers the base tag, which is
# what `doctor --quick` prints for it — a daemon-free report over the shared boot's own config, one project line naming
# the image. Whether a container then runs that image is `case_project_image`'s subject and the daemon's.
#
# It is **last among the controller cases** because it leaves a project in the shared projects root and, for the length of the
# case, a live session in a machine whose cap is one: a session left behind would make every later create evict instead
# of finding room, which is why the case deletes it before it returns.
case_project_create() {
  local name=case_project_create response body id projects_root project tree
  local create_body='{"project":"gate-created","model":"claude-sonnet-4.5","thinking":"high"}'
  # The shared boot's projects root, read from the file that named it rather than composed here: `ensure_projects_root`
  # puts it beside the data dir, and a case that spelled that rule again would be a second spelling of it.
  projects_root="$(sed -n 's/^projects_root = "\(.*\)"$/\1/p' "$WORK/config.toml" | sed -n '1p')"
  [ -n "$projects_root" ] ||
    fail "$name/config" "the shared boot's config names no projects_root: $(cat "$WORK/config.toml")"
  project="$projects_root/gate-created"

  fetch_body "$name" POST /api/projects '{"name":"gate-created"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "$name/no_answer" "POST /api/projects did not answer"
  response="$(answer "$name")"
  expect_status "$name" "$response" 201
  body="$(cat "$WORK/responses/$name.body")"
  case "$body" in
    *'"name":"gate-created"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "$name/name" "the 201 does not answer with the project's name: $body"
      ;;
  esac

  # `master` explicitly, one commit, and one file: nothing else is written into a new project.
  check "$name/branch" master "$(git -C "$project" symbolic-ref --short HEAD)"
  check "$name/commits" 1 "$(git -C "$project" rev-list --count HEAD)"
  check "$name/tree" holosmith.toml "$(git -C "$project" ls-tree -r --name-only HEAD)"
  check "$name/message" "Add holosmith.toml" "$(git -C "$project" log -1 --format=%s)"
  grep -qx 'dockerfile = "docker/Dockerfile"' "$project/holosmith.toml" ||
    fail "$name/file" "the project's file does not name the default recipe: $(cat "$project/holosmith.toml")"
  assertions=$((assertions + 1))
  grep -q '^name = "gate-created"' "$project/holosmith.toml" ||
    fail "$name/file_name" "the project's file does not carry its generated name: $(cat "$project/holosmith.toml")"
  assertions=$((assertions + 1))

  # A second press names the same project, which is a `409` and not a second tree.
  fetch_body "${name}_again" POST /api/projects '{"name":"gate-created"}' \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" ||
    fail "${name}_again/no_answer" "POST /api/projects did not answer"
  response="$(answer "${name}_again")"
  expect_status "${name}_again" "$response" 409
  expect_code "${name}_again" "$response" project_exists

  # And the list the new-session sheet offers: the name is in it, which is the whole reason the read exists — a project
  # with no sessions is in no row.
  fetch "${name}_list" GET /api/projects "Host: 127.0.0.1" ||
    fail "${name}_list/no_answer" "GET /api/projects did not answer"
  response="$(answer "${name}_list")"
  expect_status "${name}_list" "$response" 200
  body="$(cat "$WORK/responses/${name}_list.body")"
  case "$body" in
    *'"projects":['*'"gate-created"'*)
      assertions=$((assertions + 1))
      ;;
    *)
      fail "${name}_list/names" "the project list does not name the project that was just made: $body"
      ;;
  esac

  # A create in it: accepted, and the resolver's image for a project with no recipe is the base image — printed by
  # `doctor` over the shared boot's config rather than asserted of a container that a stub backend never starts.
  fetch_body "${name}_session" POST /api/sessions "$create_body" \
    "Host: 127.0.0.1" "Origin: $control_origin" "Content-Type: application/json" \
    "X-Holosmith-Client: 1" "Tailscale-User-Login: $owner" "Idempotency-Key: verify-project-create-1" ||
    fail "${name}_session/no_answer" "POST /api/sessions did not answer"
  response="$(answer "${name}_session")"
  expect_status "${name}_session" "$response" 202
  body="$(cat "$WORK/responses/${name}_session.body")"
  id="$(printf '%s\n' "$body" | sed -n 's/.*"id":"\([0-9a-f]\{16\}\)".*/\1/p')"
  [ -n "$id" ] || fail "${name}_session/id" "the create names no id: $body"
  assertions=$((assertions + 1))
  # The report's two roots are the install tree's rather than the config's (`Root::config`), so the tree it is handed is
  # **this boot's**, by two links: `<tree>/data` and `<tree>/projects` are the shared boot's data root and projects root,
  # and the project this case just made is in the second. Nothing is copied and nothing is written into the machine's
  # own root.
  "$artifact" doctor --quick --config "$WORK/config.toml" >"$WORK/$name.doctor" 2>&1 || true
  grep -qF "gate-created has no $projects_root/gate-created/docker/Dockerfile, so its sessions run the base image" \
    "$WORK/$name.doctor" ||
    fail "$name/base_image" \
      "the new project does not resolve to the base image: $(cat "$WORK/$name.doctor")"
  assertions=$((assertions + 1))

  # The machine as the next case would want it: no live session of this case's, and the project left where it was made
  # (this is the last case; the run's scratch is `$WORK`).
  remove_session "${name}_cleanup" "$id"
  rm -f "$WORK/$name.doctor"
  return 0
}

# Box 4, over every answer the cases above saved: none of them carries a CORS header, and none
# carries a `Vary` that would imply one. Runs after the case loop rather than as a member of it,
# so nothing answered above is missed and a case appended later is covered automatically.
case_no_cors_header() {
  local file label
  for file in "$WORK"/responses/*.http; do
    label="$(basename "$file" .http)"
    # The header block alone, read from the file rather than the whole answer: `expect_no_cors` pipes its
    # argument through `sed '/^\r$/q'`, which quits at the blank line, so a body of any size in a shell
    # variable leaves the writer with SIGPIPE — and `set -o pipefail` makes that exit the run at 141 instead
    # of failing an assertion (measured, with 's two-megabyte tool output).
    expect_no_cors "$label" "$(sed '/^\r$/q' "$file")"
  done
}

# Every boot gets a projects root of its own when its config names none: a fixture must not inherit a fact from the
# machine it runs on.
#
# The fact here is the account's default `projects_root`, `<home>/.local/share/holosmith/projects`. A case's
# `--data-dir` is the case's own directory under this repository's `target/`, and a gate run whose tree was cloned
# **inside** that default — which is exactly what a machine running Holosmith over its own project looks like — has
# its `data_root` refused as `must not be inside projects_root`. That refusal is right and is ADR-0006's rule; what
# was wrong was a case leaving one half of a pair of roots to a default while pinning the other.
#
# The root sits beside the data dir (`<data>-projects`) and is created here, so a case that provisions nothing in it
# still boots; a fixture that names its own `projects_root` — the ones that provision a project — keeps it. A fixture
# that pins its own data root and never boots keeps its own projects root beside it.
ensure_projects_root() {
  local config="$1" data="$2" root="$data-projects"
  if grep -qE '^[[:space:]]*projects_root[[:space:]]*=' "$config"; then
    return 0
  fi
  mkdir -p "$root" || fail "serve/config" "could not create the projects root $root"
  sed -i "1i projects_root = \"$root\"" "$config" ||
    fail "serve/config" "could not give $config a projects root of its own"
  chmod 0644 "$config" || fail "serve/config" "could not set $config to 0644"
}

# BANNER_WAIT: how long a boot gets to print its banner, in **seconds of wall time**.
#
# A duration and not a count of `sleep 0.05`s, which is what these waits used to be: every iteration forks `grep` and
# `kill -0`, so 200 iterations is not the 10 s it reads as — the budget a boot is actually given is the machine's own
# process latency times the count, a number nobody wrote and nobody can predict from this script. On a starved host it
# came up short for a boot whose pre-flight was still running (`case_reconcile_orphans`'s restart after a `kill -9`, a
# broker-backed backend, under a daemon busy with other cases' images). Thirty seconds is the half-minute `case_doctor_full`
# counted as 600 iterations for the container probe a Docker boot runs before its banner, and every boot here that reads
# a banner now takes that number from this one place. The clock is `SECONDS`, which is whole seconds, so the wait can
# fall up to a second short of this number and never past it. `scripts/check-static.sh` is a separate script with no
# access to this one and carries the same number of its own.
BANNER_WAIT=30

# banner_ready <file>: the two lines every caller of wait_for_banner is about to read, each present.
#
# Both, and not just the first: `control_listen` and `control_origin` are two `eprintln!`s, so a boot the machine
# preempts between them has the first line written and the second not — and a caller that then read the second would be
# checking a value that races a write, which is one of the three reds ADR-0165 fixes, in that fix's own helper.
banner_ready() {
  grep -q '^control_listen ' "$1" 2>/dev/null && grep -q '^control_origin ' "$1" 2>/dev/null
}

# banner_next_step <line>: what `serve` does after the startup line it printed last, as one clause a failure can say.
#
# The map is `serve.rs`'s own order and its split (ADR-0168): `log`, `holosmith`, `config` and `data_root` are written
# before the pre-flight, so the step after the last of them is the pre-flight, the backend's start and the self-test a
# Docker boot runs; `control_listen` and `control_origin` are the pair this wait asks for, so the step after the first
# is the second. There is no arm for `control_origin`, and none is missing: `banner_ready` asks for `control_listen` too
# and `banner` writes it first, so a file whose last line is `control_origin` never reaches this helper — and the only
# line after it is `database … schema …`, which reports a database `serve` opened and migrated **before** it bound.
#
# The fallback is therefore reached by a line that is none of the seven, and every line that can reach it is written
# *inside* the startup sequence rather than past it: a refusal (`holosmith: serve: …`, or the config problems printed
# before the first line) at the step that refused, or a `tracing` line wherever it fired. So the clause claims no step,
# and says the line itself is the only word on where the boot stopped.
banner_next_step() {
  local step
  case "$1" in
    "log "*) step='the rest of that header: the holosmith build line, then config and data_root' ;;
    "holosmith "*) step='the config line, then data_root' ;;
    "config "*) step='data_root' ;;
    "data_root "*)
      step='the pre-flight (docker, git, the disk), the backend start, and the self-test a Docker boot runs'
      ;;
    "control_listen "*) step='control_origin, the other half of the pair this wait asks for' ;;
    *)
      step='not a step this map knows, because that line is none of the seven — a refusal or a log line, written inside the startup sequence — so that line is the only word on where the boot stopped'
      ;;
  esac
  printf '%s' "$step"
}

# wait_for_banner <pid> <file> <assertion> <subject>: wait for the banner lines in `<file>`, and when they do not come,
# fail in a sentence that says which of the four ways this boot ended it was.
#
# The four are different facts about the machine and used to read the same: "printed no control_listen line: " with an
# **empty** capture is a boot that printed nothing at all, and nothing at all means it did not get past **reading its
# config, applying its overrides and creating its data root** — `serve` prints `log`, `holosmith`, `config` and
# `data_root` first, before the pre-flight (`docker`, `git`, the disk), the backend and the self-test a Docker boot runs
# (ADR-0168), so no wait by this helper's clock can be in one of those steps with an empty capture — while a boot that
# printed lines and no banner got past its config and stopped somewhere else. Reading the first as the second is a claim
# about the tree where the machine was only busy saying nothing yet.
#
# **A boot that printed lines gets the step after the line it printed last.** "printed lines …" said nothing about
# where the boot was, and a refusal at the pre-flight is exactly that boot: `banner_next_step` names what `serve` does
# after the line it printed last, so the sentence says which step the boot stopped in rather than only that it stopped.
#
# **No sentence here may say more than this function measured.** The two arms a wait by the clock produces say `within
# ${BANNER_WAIT}s`, because the clock is what they measured, and a boot the shell found gone gets its own arms rather
# than being reported as one that sat out the whole budget. And `kill -0` is the whole of what "not gone" is: a zombie
# this shell has not reaped answers it too, so the arm for a boot that printed nothing says it has not exited *as far as
# this shell can see* and never that it is running.
wait_for_banner() {
  local pid="$1" file="$2" assertion="$3" subject="$4"
  local deadline=$((SECONDS + BANNER_WAIT)) lines status=0 last step
  while [ "$SECONDS" -lt "$deadline" ]; do
    if banner_ready "$file"; then
      break
    fi
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.05
  done
  if banner_ready "$file"; then
    return 0
  fi
  lines="$(cat "$file" 2>/dev/null || true)"
  if [ -n "$lines" ]; then
    last="$(printf '%s\n' "$lines" | tail -n 1)"
    step="$(banner_next_step "$last")"
  fi
  if ! kill -0 "$pid" 2>/dev/null; then
    # `wait` is what turns "not there as far as this shell can see" into the status these two sentences need, and it
    # reaps the boot here so the shell's own "Killed" line is this silenced `wait`'s rather than the gate's output
    # (the reason `stop_peer`'s precedent is silenced too).
    wait "$pid" 2>/dev/null || status=$?
    if [ -n "$lines" ]; then
      fail "$assertion" \
        "$subject printed these lines and then exited $status without a control_listen and control_origin pair; the last \
line it printed was '$last', and what serve does next is $step:
$lines"
    fi
    fail "$assertion" \
      "$subject printed nothing at all and exited $status before its first line: it did not get past reading its config, \
applying its overrides and creating its data root — the four lines that come before the pre-flight (ADR-0168) — and said \
nothing about why"
  fi
  if [ -n "$lines" ]; then
    fail "$assertion" \
      "$subject printed lines but no control_listen and control_origin pair within ${BANNER_WAIT}s; the last line it \
printed was '$last', and what serve does next is $step. These are the lines it did print:
$lines"
  fi
  fail "$assertion" \
    "$subject printed nothing at all within ${BANNER_WAIT}s — not one of the four header lines it prints before its \
pre-flight — and has not exited as far as this shell can see (pid $pid): it did not get past reading its config, applying \
its overrides and creating its data root, so no banner was written for this gate to fail to read"
}

# stop_broker_pid <variable>: stop a broker process this gate started.
stop_broker_pid() {
  local var="$1" pid=""
  eval "pid=\${$var:-}"
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill -TERM "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  printf -v "$var" '%s' ""
}

# boot_data_dir <data>: the data root a controller and its broker should be given. A long checkout path would overrun
# AF_UNIX's 107-byte cap for `<data>/run/broker.sock`, so a symlink with a short name under the work dir points at the
# same directory and both processes read the same database and sessions.
boot_data_dir() {
  local data="$1" link
  if [ $(( ${#data} + 18 )) -le 100 ]; then
    printf '%s' "$data"
    return 0
  fi
  mkdir -p "$data"
  link="$WORK/data-$(printf '%s' "$data" | sha256sum | cut -c1-10)"
  ln -sfn "$data" "$link"
  printf '%s' "$link"
}

# start_broker_for <config> <data> <tag> <pid variable>: start the broker beside the artifact for a Docker-backed
# controller boot, or reuse the one already answering that data root's socket.
start_broker_for() {
  local config="$1" data="$2" tag="$3" var="$4" broker socket existing=""
  eval "existing=\${$var:-}"
  socket="$data/run/broker.sock"
  if [ -n "$existing" ] && kill -0 "$existing" 2>/dev/null && [ -S "$socket" ]; then
    return 0
  fi
  stop_broker_pid "$var"
  if grep -qE '^[[:space:]]*backend[[:space:]]*=[[:space:]]*"stub"' "$config"; then
    return 0
  fi
  broker="${artifact%/*}/holosmith-broker"
  [ -x "$broker" ] ||
    fail "$tag/broker" "the broker $broker is not beside the artifact $artifact"
  # A direct spawn has no Compose `/deployment` mount, so the broker validates the fallback `HOLOSMITH_DEPLOYMENT_ROOT`
  # path: a scratch checkout with a `compose.yaml` and `.git`, plus an absolute `HOME`, never the operator's checkout.
  # Caveat: the broker still prefers an existing `/deployment` directory over `HOLOSMITH_DEPLOYMENT_ROOT` (it checks
  # `deployment_mount.is_dir()` first), so a host that carries `/deployment` makes the broker validate that path
  # instead of this fixture; such a host must provide a valid checkout there or the broker refuses to start, and no
  # environment variable in this function can override that precedence.
  local deployment="$WORK/gate-deployment" home="$WORK/gate-home"
  mkdir -p "$deployment/.git" "$home" ||
    fail "$tag/broker" "could not create the broker's update environment fixture under $WORK"
  printf 'name: holosmith-gate\n' >"$deployment/compose.yaml"
  : >"$WORK/$tag.broker.out"
  : >"$WORK/$tag.broker.err"
  HOLOSMITH_DEPLOYMENT_ROOT="$deployment" HOME="$home" \
    "$broker" --config "$config" --data-dir "$data" \
    --helper "$artifact" --product-binary "$artifact" \
    >"$WORK/$tag.broker.out" 2>"$WORK/$tag.broker.err" &
  local pid=$!
  printf -v "$var" '%s' "$pid"
  local waited=0
  while [ "$waited" -lt 200 ]; do
    [ -S "$socket" ] && break
    if ! kill -0 "$pid" 2>/dev/null; then
      fail "$tag/broker" "the broker exited before binding $socket: $(tail -n 5 "$WORK/$tag.broker.err" 2>/dev/null | tr '\n' ' ')"
    fi
    sleep 0.05
    waited=$((waited + 1))
  done
  [ -S "$socket" ] || fail "$tag/broker" "the broker did not bind $socket within 10s"
  sleep 0.15
  kill -0 "$pid" 2>/dev/null ||
    fail "$tag/broker" "the broker exited after binding $socket: $(tail -n 5 "$WORK/$tag.broker.err" 2>/dev/null | tr '\n' ' ')"
  return 0
}

# ensure_gate_proxies: make the four fixed proxy fixtures (`egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`)
# exist for a case that measures a session against them. A foreign container under a fixed name is never touched: the
# state becomes `foreign` and callers skip. Created objects carry the run's gate label and are removed by
# `stop_gate_proxies`.
ensure_gate_proxies() {
  local label image="" fallback="" names=(egress-proxy key-proxy mcp-proxy pinned-proxy) name existing
  local root="$repo_root/target/verify-gate-proxies-$$" cli=0 mode port uid gid
  [ -n "$gate_proxy_state" ] && { [ "$gate_proxy_state" = running ]; }
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    gate_proxy_state=unavailable
    return 1
  fi
  label="$(gate_run_label)"
  [ -n "$label" ] || label="verify-run-$$"
  existing=0
  for name in "${names[@]}"; do
    if docker container inspect "$name" >/dev/null 2>&1; then
      existing=$((existing + 1))
      if [ "$(docker inspect --format '{{index .Config.Labels "org.holosmith.gate.run"}}' "$name" 2>/dev/null | tr -d '\r')" != "$label" ]; then
        gate_proxy_state=foreign
        return 1
      fi
    fi
  done
  if [ "$existing" -eq 4 ]; then
    gate_proxy_state=running
    gate_proxy_ids="$(docker ps -aq --filter "label=org.holosmith.gate.run=$label" --filter 'name=proxy' 2>/dev/null | tr '\n' ' ')"
    gate_proxy_network="$(docker network ls -q --filter "label=org.holosmith.gate.run=$label" 2>/dev/null | head -1)"
    return 0
  elif [ "$existing" -gt 0 ]; then
    gate_proxy_state=foreign
    return 1
  fi
  if docker image inspect holosmith-proxy:local >/dev/null 2>&1; then
    image="holosmith-proxy:local"
  else
    image="${HOLOSMITH_TEST_IMAGE:-pi-agent:local}"
    if ! docker image inspect "$image" >/dev/null 2>&1; then
      gate_proxy_state=unavailable
      return 1
    fi
    gate_proxy_image="holosmith-proxy:gate-fixture-$$"
    mkdir -p "$root/ctx"
    cp "$artifact" "$root/ctx/holosmith" || { gate_proxy_state=unavailable; return 1; }
    printf 'FROM %s\nCOPY holosmith /usr/local/bin/holosmith\nENTRYPOINT ["/usr/local/bin/holosmith"]\n' "$image" >"$root/ctx/Dockerfile"
    if ! docker build -q -t "$gate_proxy_image" "$root/ctx" >/dev/null 2>&1; then
      gate_proxy_state=unavailable
      docker image rm -f "$gate_proxy_image" >/dev/null 2>&1 || true
      gate_proxy_image=""
      return 1
    fi
    image="$gate_proxy_image"
    cli=1
  fi
  mkdir -p "$root/lib/data/secrets"
  cat >"$root/lib/config.toml" <<EOF
owner = "$owner"
backend = "stub"
data_root = "/var/lib/holosmith/data"
projects_root = "/var/lib/holosmith/projects"
min_free_gb = 1

[egress]
allow = ["crates.io"]
EOF
  chmod 0644 "$root/lib/config.toml"
  printf '[providers]\n\n[sessions]\n' >"$root/lib/data/secrets/keys.toml"
  chmod 0600 "$root/lib/data/secrets/keys.toml"
  mkdir -p "$root/lib/projects"
  gate_proxy_run_root="$root"
  gate_proxy_network="verify-gate-proxies-$$"
  docker network create --label "org.holosmith.gate.run=$label" "$gate_proxy_network" >/dev/null 2>&1 || {
    gate_proxy_network=""
    return 1
  }
  uid="$(id -u)"; gid="$(id -g)"
  local -a run_args
  for mode in egress key mcp pinned; do
    name="$(proxy_container_name "$mode")"
    case "$mode" in
      egress) port=3128 ;;
      key) port=8080 ;;
      mcp) port=8090 ;;
      pinned) port=3129 ;;
    esac
    run_args=(run -d --name "$name" --label "org.holosmith.gate.run=$label" --network "$gate_proxy_network"
      --cap-drop ALL --security-opt no-new-privileges --restart unless-stopped
      -v "$root/lib/config.toml:/var/lib/holosmith/config.toml:ro")
    case "$mode" in
      key | mcp)
        run_args+=(--user "$uid:$gid" -v "$root/lib/data/secrets:/var/lib/holosmith/data/secrets:ro") ;;
    esac
    if [ "$cli" -eq 1 ]; then
      run_args+=("$image" --config /var/lib/holosmith/config.toml proxy "$mode" --listen "0.0.0.0:$port")
    else
      run_args+=("$image" --config /var/lib/holosmith/config.toml "$mode" --listen "0.0.0.0:$port")
    fi
    local id
    id="$(docker "${run_args[@]}" 2>/dev/null)" || {
      stop_gate_proxies
      gate_proxy_state=unavailable
      return 1
    }
    gate_proxy_ids="${gate_proxy_ids:+$gate_proxy_ids }$id"
  done
  sleep 0.5
  gate_proxy_state=running
}

# start_controller [config] [data dir] [port]: boot the shipped controller role binary and read the values the cases
# need from its banner.
start_controller() {
  local config="${1:-$WORK/config.toml}" data="${2:-$WORK/data}" listen="${3:-0}" tag=controller
  local controller="${artifact%/*}/holosmith-controller"
  [ "$data" = "$WORK/data" ] || tag="controller-$(basename "$data")"
  [ -x "$controller" ] ||
    fail "controller/binary" "missing $controller beside the artifact: run scripts/build.sh"
  ensure_projects_root "$config" "$data"
  local boot_data
  boot_data="$(boot_data_dir "$data")"
  controller_data="$boot_data"
  controller_err="$WORK/$tag.err"
  start_broker_for "$config" "$boot_data" "$tag" broker_pid
  # Truncate before the background launch: the shell opens a background redirection in the child, so a
  # waiter that reads a path from a previous boot can otherwise see its old banner before this boot
  # truncates it.
  : >"$WORK/$tag.out"
  : >"$controller_err"
  "$controller" --config "$config" --port "$listen" --data-dir "$boot_data" --admin-dir "$WORK/data/run" \
    >"$WORK/$tag.out" 2>"$controller_err" &
  controller_pid=$!
  wait_for_banner "$controller_pid" "$controller_err" controller/banner controller

  control_listen="$(sed -n 's/^control_listen //p' "$controller_err" | sed -n '1p')"
  port="${control_listen##*:}"
  control_origin="$(sed -n 's/^control_origin //p' "$controller_err" | sed -n '1p')"
  [ -n "$control_origin" ] ||
    fail "controller/banner" "the banner's control_origin line names no origin: $(cat "$controller_err")"
  printf 'ok controller/banner: listening on %s, control origin %s\n' \
    "$control_listen" "$control_origin"
}

# SIGTERM is the stop signal systemd sends, and the controller exits 0 on it.
stop_controller() {
  kill -TERM "$controller_pid" 2>/dev/null ||
    fail "controller/sigterm" "could not signal the controller (pid $controller_pid)"
  local status=0
  wait "$controller_pid" || status=$?
  controller_pid=""
  stop_broker_pid broker_pid
  check "controller/exit" 0 "$status"
}

# The worker gate's own contract (`scripts/gate-quick.sh`): the names it accepts, the invocations it refuses, the
# toolchain it demands, the crate set it refuses to run a stale image against, and — in one end-to-end run of it whose
# engine is a stand-in — the footer. That footer is the whole contract with a worker: it counts the test binaries that
# did **not** run, so an under-named change is visible in the run's own last line instead of hidden behind a green.
# `--list` is compared against the directory rather than against a literal list, so a renamed or added test binary
# lands here instead of drifting past.
#
# Every arm that runs a phase is answered by a `cargo` stand-in on `PATH`, and the arms that reach phases need two of
# them for two different reasons. The toolchain refusal and the `--lib-only` footer name the wrong compiler and agree
# with everything else, because neither arm is about what cargo does and two more real builds inside a half-hour gate
# are what they must not cost. The arm that runs the script end to end gets one that records what each phase asked it,
# so what that arm measures stays the script's own phases and their order; what the record adds is at that arm
# (ADR-0172). The crate set's arms move the marker with `HOLOSMITH_CRATE_SET` for the same reason — `/opt` is not
# writable and a case cannot build an image — and they cost nothing, because the check runs before the first phase.
case_gate_quick() {
  local name=case_gate_quick root="$repo_root/target/verify-gate-quick-$$"
  local bin="$root/bin" engine="$root/engine" argv_log="$root/cargo-argv"
  local out="$root/out" err="$root/err" rc expected total footer label file expected_cargo
  local pinned_rust pinned_line off_version web_line lib_line
  rm -rf "$root"
  mkdir -p "$bin"

  # present <snippet> <file> <assertion>: the snippet is in the file, and it is one assertion.
  present() {
    grep -qF -- "$1" "$2" || fail "$3" "'$1' is not in: $(cat "$2")"
    assertions=$((assertions + 1))
  }

  expected="$(cd "$repo_root" && for file in crates/*/tests/*.rs; do
    [ -f "$file" ] || continue
    file="${file##*/}"
    printf '%s\n' "${file%.rs}"
  done | sort)"
  total="$(printf '%s\n' "$expected" | wc -l | tr -d ' ')"

  # 1. --list is that directory, in the same words: the one place "which names exist" is answered.
  rc=0
  "$repo_root/scripts/gate-quick.sh" --list >"$out" 2>"$err" || rc=$?
  check "$name/list/exit" 0 "$rc"
  check "$name/list" "$expected" "$(cat "$out")"

  # 2. No name is misuse, not a guess: exit 2, which cannot be read as a pass.
  rc=0
  "$repo_root/scripts/gate-quick.sh" >"$out" 2>"$err" || rc=$?
  check "$name/noargs/exit" 2 "$rc"
  present 'usage: scripts/gate-quick.sh' "$err" "$name/noargs/usage"

  # 3. A name that is not a binary fails before cargo is asked anything, and the error carries the names.
  rc=0
  "$repo_root/scripts/gate-quick.sh" not_a_test_binary >"$out" 2>"$err" || rc=$?
  check "$name/unknown/exit" 2 "$rc"
  present '  config_cli' "$err" "$name/unknown/names"

  # 4. The two exclusive modes, refused in the same breath rather than one of them silently winning.
  rc=0
  "$repo_root/scripts/gate-quick.sh" --lib-only config_cli >"$out" 2>"$err" || rc=$?
  check "$name/libonly/named/exit" 2 "$rc"
  rc=0
  "$repo_root/scripts/gate-quick.sh" --list config_cli >"$out" 2>"$err" || rc=$?
  check "$name/list/named/exit" 2 "$rc"

  # The wrong-compiler stand-in (the first of this case's two): a cargo that answers the version question with the wrong
  # line and agrees with everything else. Its version is the pin's minor with one added, read from compose.yaml's
  # `HOLOSMITH_RUST_IMAGE` through `compose_build_arg` exactly as `gate-quick.sh` reads it, so the next rust bump moves
  # the stand-in and the footer expectation below with it — a literal here would be a compiler the gate had started
  # accepting, and arm 5 would then measure a run that should have passed.
  pinned_rust="$(compose_build_arg "$repo_root" HOLOSMITH_RUST_IMAGE)"
  pinned_rust="${pinned_rust%%-*}"
  pinned_line="${pinned_rust%.*}"
  case "$pinned_line" in
    '' | *[!0-9.]*) fail "$name/standin" "compose.yaml's HOLOSMITH_RUST_IMAGE names no version to take the off-pin one from: $pinned_rust" ;;
  esac
  off_version="$(awk -F. '{ printf "%s.%d.0", $1, $2 + 1 }' <<<"$pinned_rust")"
  cat >"$bin/cargo" <<SHIM
#!/bin/sh
case "\$1" in
  --version) printf 'cargo $off_version (stand-in)\n' ;;
esac
exit 0
SHIM
  chmod +x "$bin/cargo"

  # 5. The wrong toolchain is refused, with the sentence that fixes it...
  rc=0
  PATH="$bin:$PATH" "$repo_root/scripts/gate-quick.sh" config_cli >"$out" 2>"$err" || rc=$?
  check "$name/toolchain/exit" 2 "$rc"
  present '~/.pi/toolchains/env.sh' "$err" "$name/toolchain/sentence"

  # ...and the override runs, says so in the footer, and counts zero binaries: `--lib-only`'s whole promise.
  rc=0
  PATH="$bin:$PATH" GATE_QUICK_ALLOW_TOOLCHAIN=1 "$repo_root/scripts/gate-quick.sh" --lib-only \
    >"$out" 2>"$err" || rc=$?
  check "$name/libonly/exit" 0 "$rc"
  footer="$(tail -n 1 "$out")"
  case "$footer" in
    *"cargo $off_version is not $pinned_line (GATE_QUICK_ALLOW_TOOLCHAIN=1), lib (0 of $total test binaries run) - the tree is not proven; the parent runs scripts/verify.sh.") ;;
    *) fail "$name/libonly/footer" "the last line was: $footer" ;;
  esac
  assertions=$((assertions + 1))

  # The engine stand-in (the second of this case's two): the compiler it answers for is the **pin's**, so that arm is an
  # ordinary run rather than one behind `GATE_QUICK_ALLOW_TOOLCHAIN=1`, and every argv it is asked for is appended to
  # `$argv_log` before it answers. It is **strict**: `--version`, the two lint phases, the lib phase and a named test
  # binary are the whole of what `scripts/gate-quick.sh` asks cargo for, and an argv outside that set is recorded and
  # answered 1, so a phase added to that script is a red line in arm 6 rather than a phase the arm never noticed. The
  # `test result: ok` blocks are cargo's shape and not a count of anything: this stand-in runs no test, which is the
  # point of it.
  mkdir -p "$engine"
  : >"$argv_log"
  cat >"$engine/cargo" <<SHIM
#!/bin/sh
printf '%s\n' "\$*" >>"$argv_log"
case "\$*" in
  --version) printf 'cargo $pinned_rust (stand-in)\n' ;;
  'fmt --check' | 'clippy --all-targets -- -D warnings') ;;
  'test --lib' | 'test -p '*' --test '*)
    printf 'running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
    ;;
  *)
    printf 'cargo (stand-in): unexpected argv: %s\n' "\$*" >&2
    exit 1
    ;;
  esac
exit 0
SHIM
  chmod +x "$engine/cargo"

  # 6. One end-to-end run: the script runs for real, and the engine behind its phases is the stand-in above. The phases
  # are named in the output and the footer counts one binary of `total`. The `web` phase is asserted by its **order**
  # rather than by its label alone, because the order is the whole fact it exists for: an app rebuilt after the tests
  # that assert it would leave them staring at whatever `web/dist` was there. Either spelling of the label is a fact
  # about this tree and both must sit above `ok lib:` — `ok web:` when `web/dist` exists (the run reconciles the app),
  # `SKIP web:` when it does not (a tree with no app serves a placeholder on purpose, and the `build` phase later in
  # this run is what produces one; the next run of this gate in a built tree measures the other half). So the loop below
  # keeps the four unconditional labels and the phase's own line is checked separately.
  #
  # **What the stand-in buys, and what it costs.** This arm reaches the suite no longer: `cargo test --lib` here would be
  # the whole lib suite's second run in one gate, and this case is about a script's phase order, so a race in a unit
  # test could refuse a promotion through it (ADR-0172). What replaces that is the record below — the five argvs the run
  # asked for, in order, with **one** `test --lib` and **one** `test -p holosmith-cli --test config_cli` among them — which is also the
  # shape of the fact this arm cannot make directly: a full run has no log of its own output to grep (`scripts/verify.sh`
  # keeps none, which its summary site says), so "one real `cargo test --lib` per run" is the gate's own `test` phase
  # plus no case reaching cargo for a test, and the second half is this record. The record is asserted before the exit
  # status on purpose: a phase added to `gate-quick.sh` shows up there as the argv that is not in the five, where the
  # status alone would say only that the run was not green.
  rc=0
  PATH="$engine:$PATH" "$repo_root/scripts/gate-quick.sh" config_cli >"$out" 2>"$err" || rc=$?
  expected_cargo="$(printf '%s\n' '--version' 'fmt --check' 'clippy --all-targets -- -D warnings' 'test --lib' \
    'test -p holosmith-cli --test config_cli')"
  # Compared as **one line**: `fail` prints a detail once under a five-space indent, so a multi-line record would split
  # that one detail across lines in the log. `|` rather than a space, because an argv carries spaces of its own; the
  # shim and this `printf` both end the last line with a break, so the trailing `|` is compared too and a record that
  # merely stops early still differs.
  check "$name/real/cargo" "$(printf '%s\n' "$expected_cargo" | tr '\n' '|')" "$(tr '\n' '|' <"$argv_log")"
  check "$name/real/exit" 0 "$rc"
  for label in fmt clippy lib config_cli; do
    present "ok $label:" "$out" "$name/real/ok/$label"
  done
  web_line="$(awk '/^(ok|SKIP) web:/ { print NR; exit }' "$out")"
  lib_line="$(awk '/^ok lib:/ { print NR; exit }' "$out")"
  if [ -z "$web_line" ] || [ -z "$lib_line" ] || [ "$web_line" -ge "$lib_line" ]; then
    fail "$name/real/web-before-lib" \
      "the web phase is not above the lib phase (web ${web_line:-absent}, lib ${lib_line:-absent}); the run's own output is $out"
  fi
  assertions=$((assertions + 1))
  footer="$(tail -n 1 "$out")"
  case "$footer" in
    *", lib + config_cli (1 of $total test binaries run) - the tree is not proven; the parent runs scripts/verify.sh.") ;;
    *) fail "$name/real/footer" "the last line was: $footer" ;;
  esac
  assertions=$((assertions + 1))

  # 6b. The same end-to-end run naming the core crate's integration binary: the names list includes it and the
  # command carries the package selection, which is what makes a worker touching core able to name a real binary
  # rather than falling back to `--lib-only`. The stand-in records the argv and the footer counts one binary again.
  : >"$argv_log"
  rc=0
  PATH="$engine:$PATH" "$repo_root/scripts/gate-quick.sh" version_pin_single_source >"$out" 2>"$err" || rc=$?
  expected_cargo="$(printf '%s\n' '--version' 'fmt --check' 'clippy --all-targets -- -D warnings' 'test --lib' \
    'test -p holosmith-core --test version_pin_single_source')"
  check "$name/core/cargo" "$(printf '%s\n' "$expected_cargo" | tr '\n' '|')" "$(tr '\n' '|' <"$argv_log")"
  check "$name/core/exit" 0 "$rc"
  for label in fmt clippy lib version_pin_single_source; do
    present "ok $label:" "$out" "$name/core/ok/$label"
  done
  present 'ok version_pin_single_source: cargo test -p holosmith-core --test version_pin_single_source' "$out" \
    "$name/core/ok/command"
  footer="$(tail -n 1 "$out")"
  case "$footer" in
    *", lib + version_pin_single_source (1 of $total test binaries run) - the tree is not proven; the parent runs scripts/verify.sh.") ;;
    *) fail "$name/core/footer" "the last line was: $footer" ;;
  esac
  assertions=$((assertions + 1))

  # 7. The lock-set preflight, all three shapes and for both sets. A host has no marker, which is not a session and so
  # not a failure; a marker naming another lock is a stale image and exits **3**, a code neither of this script's other
  # endings can produce (1 not proven, 2 misuse); a marker naming *this* tree's lock is the answer every correctly imaged
  # session gets on every run, and it is the one worth pinning because a regression that inverted the comparison would
  # leave the absent and stale arms green while every session's gate-quick refused with the stale-image sentence. The
  # markers' paths move through `HOLOSMITH_CRATE_SET` and `HOLOSMITH_WEB_LOCK`, because /opt is not writable here and the
  # gate cannot build the image inside a case; the second set is driven too, because the one script answers about the
  # crate set and the npm cache and a second set with no arm of its own is a set nothing measures. The real toolchain is
  # on PATH for the gate-quick arm: its toolchain check comes first, and this must be the refusal that answers.
  rc=0
  HOLOSMITH_CRATE_SET="$root/no-marker" "$repo_root/scripts/check-crate-set.sh" >"$out" 2>"$err" || rc=$?
  check "$name/crateset/absent/exit" 0 "$rc"
  check "$name/crateset/absent/silent" "" "$(cat "$out" "$err")"
  rc=0
  HOLOSMITH_WEB_LOCK="$root/no-marker" "$repo_root/scripts/check-crate-set.sh" >"$out" 2>"$err" || rc=$?
  check "$name/webset/absent/exit" 0 "$rc"
  check "$name/webset/absent/silent" "" "$(cat "$out" "$err")"
  printf '0000000000000000000000000000000000000000000000000000000000000000\n' >"$root/stale-marker"
  rc=0
  HOLOSMITH_CRATE_SET="$root/stale-marker" "$repo_root/scripts/check-crate-set.sh" >"$out" 2>"$err" || rc=$?
  check "$name/crateset/stale/exit" 3 "$rc"
  present 'names a different Cargo.lock' "$err" "$name/crateset/stale/cause"
  present 'rebuild this project image on this host' "$err" "$name/crateset/stale/fix"
  rc=0
  HOLOSMITH_WEB_LOCK="$root/stale-marker" "$repo_root/scripts/check-crate-set.sh" >"$out" 2>"$err" || rc=$?
  check "$name/webset/stale/exit" 3 "$rc"
  present 'names a different web/package-lock.json' "$err" "$name/webset/stale/cause"
  present 'not found in the offline cache' "$err" "$name/webset/stale/symptom"
  present 'rebuild this project image on this host' "$err" "$name/webset/stale/fix"
  # The digests are taken from `$repo_root`'s locks and not from this case's working directory: the script hashes its
  # own repository root's files, and the two must be the same file for a match to mean anything.
  printf '%s\n' "$(sha256sum "$repo_root/Cargo.lock" | cut -d' ' -f1)" >"$root/matching-marker"
  printf '%s\n' "$(sha256sum "$repo_root/web/package-lock.json" | cut -d' ' -f1)" >"$root/matching-web-marker"
  rc=0
  HOLOSMITH_CRATE_SET="$root/matching-marker" "$repo_root/scripts/check-crate-set.sh" >"$out" 2>"$err" || rc=$?
  check "$name/crateset/matching/exit" 0 "$rc"
  check "$name/crateset/matching/silent" "" "$(cat "$out" "$err")"
  rc=0
  HOLOSMITH_WEB_LOCK="$root/matching-web-marker" "$repo_root/scripts/check-crate-set.sh" >"$out" 2>"$err" || rc=$?
  check "$name/webset/matching/exit" 0 "$rc"
  check "$name/webset/matching/silent" "" "$(cat "$out" "$err")"
  rc=0
  HOLOSMITH_CRATE_SET="$root/stale-marker" "$repo_root/scripts/gate-quick.sh" --lib-only >"$out" 2>"$err" || rc=$?
  check "$name/crateset/preflight/exit" 3 "$rc"
  present 'rebuild this project image on this host' "$err" "$name/crateset/preflight/sentence"
}

# The gate's own last line (`gate_summary`, in `scripts/gates.sh`) in its four spellings, the count it is built from,
# and the build sites every case has.
#
# Four last lines, three claims: a run of every phase on a host — or in a Sysbox session whose inner Docker daemon
# answers (`gate_daemon_answers`) — claims the tree and ends `verify: <n> assertions, ok`; a daemon-free session's run
# claims the daemon-free half, adds the clause that says so and withholds `ok` whatever it selected (ADR-0171); and a
# selected run claims what it dispatched, adds the sentence above the line and counts its cases — which is a host's
# shape or a daemon-free session's, so the fourth line is the second one with the cases clause in it (ADR-0173,
# ADR-0200).
#
# It is a phase rather than three lines of `case_gate_quick` because the sentence is the thing this change is about: a
# session's run must not end `ok`, and a line nobody asserts is a line a later edit can turn back into one. It needs no
# daemon, no cargo and no artifact — every arm below is a function call, a `tail` and a few `grep`s over this tree's own
# script — so it costs milliseconds in every run, on every machine, which is why it sits beside the worker gate's
# contract rather than in the serve phase.
#
# What it cannot measure: that a **real** session's run prints that line, because a case cannot be a run of the gate it
# is a phase of. The parent's full run in a session is that measurement, and the sentence it ends with is the one this
# case pins. What it does measure is both shapes word for word, the call the script actually makes and the counts it
# passes, the signal the mode is read from, the count's honesty — `skip` really counts (measured on a log of this case's
# own), and the sites left spelling a skip's own line past the helper are exactly the ones that are not a case's skip —
# and the build sites: every `image build` and `image run` in this script goes through `run_build` or carries a
# `# build-status:` line, with the floor on the ones that do go through it.
case_gate_summary() {
  local name=case_gate_summary script="$repo_root/scripts/verify.sh" root="$repo_root/target/verify-gate-summary-$$"
  local host_line="verify: 7 assertions, ok" line others sites expected existed=0 before after
  local total session_line="verify: 7 assertions, 3 checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven"
  # The cases this gate has, from the list itself: a literal here would be a second count to keep true.
  total="$(listed_cases | wc -l | tr -d '[:space:]')"

  # shows <snippet> <text> <assertion>: the text carries the snippet, and it is one assertion.
  shows() {
    case "$2" in
      *"$1"*) ;;
      *) fail "$3" "'$1' is not in: $2" ;;
    esac
    assertions=$((assertions + 1))
  }
  # has <snippet> <assertion>: the script carries the snippet, and it is one assertion.
  has() {
    grep -qF -- "$1" "$script" || fail "$2" "'$1' is not in $script"
    assertions=$((assertions + 1))
  }

  # 1. A full-gate line is today's line, byte for byte, and it does not move when the run skipped: the sentinel
  # `prompts/orchestrate.md` polls for and `docs/gate.md` records green runs by is not a function of this machine's
  # daemon (ADR-0171 D1). A Sysbox session whose inner daemon answers reaches this shape too (ADR-0200).
  check "$name/host" "$host_line" "$(gate_summary 7 0 0)"
  check "$name/host/after-skips" "$host_line" "$(gate_summary 7 3 0)"

  # 2. A daemon-free session's line, in full: the count, whose skips it counts, the reason and the half it is.
  # Comparing the whole sentence is what makes a word moved a red line here rather than a sentence nobody reads — and
  # `by this gate's own cases` is asserted with it, because the count is this script's own `skip` calls and not the
  # log's every `SKIP` line (`cargo test`'s daemon-shaped binaries and the build print ones this run never counts,
  # ADR-0171 D2).
  check "$name/session" "$session_line" "$(gate_summary 7 3 1)"
  shows "3 checks named above as not measurable here by this gate's own cases: " "$(gate_summary 7 3 1)" \
    "$name/session/count"

  # 3. And `ok` is absent however the count reads: a session that measured every fact it can measure has still not
  # proven the tree a host's run proves, so the word is not a function of the number either.
  line="$(gate_summary 7 3 1)"
  case "$line" in
    *ok) fail "$name/session/withholds-ok" "the session line still says ok: $line" ;;
  esac
  assertions=$((assertions + 1))
  shows 'the tree is not proven' "$line" "$name/session/not-proven"
  case "$(gate_summary 7 0 1)" in
    *ok) fail "$name/session/no-skips/withholds-ok" "the session line with no skips still says ok: $(gate_summary 7 0 1)" ;;
  esac
  assertions=$((assertions + 1))

  # 4. The mode is the product's own session signal plus a working daemon, not a flag (ADR-0156 D1, ADR-0200): a second
  # variable or a `--session` flag would have to be set by hand in an image that already knows its session id, and the
  # last line would then be a thing the tree can disagree about. A session with no answering daemon is daemon-free; a
  # host is never in that mode; and a Sysbox session whose inner daemon answers is not either — it runs the daemon
  # cases and ends `ok`. The call the script ends with is asserted in 7, with the selection's two counts in it.
  has 'in_session=0' "$name/signal/default"
  if ! tail -n 20 "$script" | grep -qF 'if gate_daemon_free_session; then'; then
    fail "$name/signal/read" "the script's tail does not read gate_daemon_free_session"
  fi
  assertions=$((assertions + 1))
  if tail -n 20 "$script" | grep -qF 'HS_SESSION_ID'; then
    fail "$name/signal/no-session-alone" "the script's tail still reads HS_SESSION_ID instead of the daemon predicate"
  fi
  assertions=$((assertions + 1))
  # The predicate is measured directly over a stand-in `docker` on PATH: a session with an answering daemon is not
  # daemon-free, a session without one is, and a host is not either way.
  mkdir -p "$root/bin" "$root/empty"
  cat >"$root/bin/docker" <<'FIXTURE'
#!/bin/sh
[ "${FAKE_DOCKER_ANSWERS:-0}" = 1 ] || exit 1
[ "${1:-}" = info ] || exit 1
exit 0
FIXTURE
  chmod 0755 "$root/bin/docker"
  if ( PATH="$root/bin:${PATH:-/usr/bin:/bin}"; unset HS_SESSION_ID FAKE_DOCKER_ANSWERS; gate_daemon_free_session ); then
    fail "$name/signal/host" "a host with no daemon was read as a daemon-free session"
  fi
  assertions=$((assertions + 1))
  if ( PATH="$root/bin:${PATH:-/usr/bin:/bin}"; HS_SESSION_ID=0123456789abcdef FAKE_DOCKER_ANSWERS=1; export HS_SESSION_ID FAKE_DOCKER_ANSWERS; gate_daemon_free_session ); then
    fail "$name/signal/session-daemon" "a session whose inner daemon answers was read as daemon-free"
  fi
  assertions=$((assertions + 1))
  if ! ( PATH="$root/bin:${PATH:-/usr/bin:/bin}"; HS_SESSION_ID=0123456789abcdef FAKE_DOCKER_ANSWERS=0; export HS_SESSION_ID FAKE_DOCKER_ANSWERS; gate_daemon_free_session ); then
    fail "$name/signal/session-no-daemon" "a session with no answering daemon was not read as daemon-free"
  fi
  assertions=$((assertions + 1))
  if ! ( PATH="$root/empty"; HS_SESSION_ID=0123456789abcdef; export HS_SESSION_ID; gate_daemon_free_session ); then
    fail "$name/signal/session-no-cli" "a session with no docker CLI was not read as daemon-free"
  fi
  assertions=$((assertions + 1))
  if ! ( PATH="$root/bin:${PATH:-/usr/bin:/bin}"; FAKE_DOCKER_ANSWERS=1; export FAKE_DOCKER_ANSWERS; gate_daemon_answers ); then
    fail "$name/signal/daemon-answers" "an answering docker info was not read as a working daemon"
  fi
  assertions=$((assertions + 1))
  has 'checks_not_measured="$(wc -l <"$skip_log"' "$name/count/source"

  # 5. The count is real. Measured on a log of this case's own — a `local` that shadows the run's, because `skip` reads
  # the name dynamically — so proving the helper cannot move the number the run ends with: `skip` prints the caller's
  # line unchanged and adds exactly one line to the count.
  rm -rf "$root"
  mkdir -p "$root"
  local skip_log="$root/skips"
  [ ! -f "$skip_log" ] || existed=1
  check "$name/count/absent" 0 "$existed"
  check "$name/skip/prints" "SKIP $name: a stand-in for one skip" \
    "$(skip 'SKIP %s: a stand-in for one skip\n' "$name")"
  before=0
  [ ! -f "$skip_log" ] || before="$(wc -l <"$skip_log" | tr -d '[:space:]')"
  skip 'SKIP %s: a second one\n' "$name" >/dev/null
  after="$(wc -l <"$skip_log" | tr -d '[:space:]')"
  check "$name/count/increments" 2 "$after"
  check "$name/count/first" 1 "$before"
  # A phase's own skip prints the same line and does not touch that count: `<k>` is what this gate's own **cases** could
  # not measure, and a caller's `--no-build` is not a case's (ADR-0171 D2).
  check "$name/skip-phase/prints" "SKIP $name: a phase's stand-in" \
    "$(skip_phase "SKIP %s: a phase's stand-in\n" "$name")"
  check "$name/skip-phase/not-counted" 2 "$(wc -l <"$skip_log" | tr -d '[:space:]')"
  has "skip_phase 'SKIP build and embed:" "$name/skip-phase/used"

  # 6. The count's honesty, as the script stands: a statement that prints a skip's own line itself — the spelling every
  # skip has, `printf` then a quote then `SKIP ` with the space — is a skip the count would lose, and the assertion is
  # that the only such statement is the one that is not a case's skip: the controller phase's own tally, which counts
  # cases and is not one. Anchored to the start of a statement, so this case's own patterns below are not mistaken for
  # sites, and both quote spellings are in the needle because a conversion is not done while one site is spelled the
  # other way.
  others="$(grep -nE "^[[:space:]]*printf ['\"]SKIP " "$script" |
    grep -vF -e "printf 'SKIP %d of %d cases measured nothing" || true)"
  check "$name/skips/others" "" "$others"
  has 'printf '\''SKIP %d of %d cases measured nothing' "$name/skips/tally"
  # And the conversion is a fact rather than a claim: a **floor** on the sites that go through `skip`, not their exact
  # number, because a new case's skip must cost nothing here while a wholesale move of them to a spelling the needle
  # above cannot see — an `echo`, a `printf` whose format is a variable — has to be red in the run that carries it. 70 is
  # the floor and not the count for that first reason: this script's sites sit in the high seventies and a case's arrival
  # adds to them. `|| true` because `grep -c` answers 1 on no match, which would be a shell's exit rather than a `FAIL`.
  sites="$(grep -cE "^[[:space:]]*skip ['\"]SKIP " "$script" || true)"
  [ "$sites" -ge 70 ] ||
    fail "$name/skips/converted" "only $sites skip sites go through skip, so the conversion is not done"
  assertions=$((assertions + 1))

  # 7. The build sites, as the script stands: every `image build` and `image run` in it is `run_build`'s statement, or a
  # statement carrying a `# build-status:` line directly above it saying why the code itself is the fact there
  # (ADR-0167 D3). The rule is the one a case that forgot its arm broke: a build whose pinned fetch did not answer is a
  # host that was away, and a case reading the status itself records it as a verdict about the tree.
  # It is also a convention — "a new case that builds an image reaches for `run_build`" — which is what a script this
  # size needs a check for: `unchecked_build_sites` is fed this script **and** five fixtures, so what is measured is
  # that it answers nothing for the tree, and that it names the site an unmarked direct build is in the shape one of
  # these cases would have it. One fixture is prose, because a sentence is not a site, and a needle that thought it was
  # would be red on this tree before it measured anything; one is a build inside a `$( … )` inside a double-quoted
  # span; and one is a copy of this whole script with a build appended after its last line, which is how far the pass is
  # measured to reach.
  cat >"$root/direct.sh" <<'FIXTURE'
# A case that builds an image and reads the status itself, with nothing saying why.
fixture_direct() {
  status=0
  "$artifact" image build --base >"$log" 2>&1 || status=$?
  [ "$status" -eq 0 ] || fail fixture/build "exited $status"
}
FIXTURE
  cat >"$root/marked.sh" <<'FIXTURE'
fixture_marked() {
  # build-status: this arm's fact is the code itself, so it is read here.
  "$artifact" image build --base --force >"$log" 2>&1 || status=$?
}
FIXTURE
  cat >"$root/helper.sh" <<'FIXTURE'
fixture_helper() {
  status=0
  run_build fixture_helper "$log" \
    "$artifact" image build --base || status=$?
  [ "$status" -eq 0 ] || fail fixture/build "exited $status"
}
FIXTURE
  cat >"$root/prose.sh" <<'FIXTURE'
# A comment that says `image build --base` and is not a site.
fixture_prose() {
  fail fixture/build "the create's image build did not finish and nothing classified it"
  while read -r row; do
    [ -n "$row" ] || continue
  done <<'ROWS'
a row that prints holosmith image build holosmith --force and is data
ROWS
}
FIXTURE
  cat >"$root/stack.sh" <<'FIXTURE'
fixture_stack() {
  work="$("$artifact" image run tagged -- true)"
}
FIXTURE

  check "$name/build-sites/sites" "" "$(unchecked_build_sites "$script")"
  # The answer names the site in full — the file, the line, the function it sits in, and the statement — so the line
  # a new case's build arrives under is one that says what to change.
  expected="$root/direct.sh:4: fixture_direct: "'"$artifact" image build --base >"$log" 2>&1 || status=$?'
  check "$name/build-sites/direct" "$expected" "$(unchecked_build_sites "$root/direct.sh")"
  check "$name/build-sites/marked" "" "$(unchecked_build_sites "$root/marked.sh")"
  check "$name/build-sites/helper" "" "$(unchecked_build_sites "$root/helper.sh")"
  check "$name/build-sites/prose" "" "$(unchecked_build_sites "$root/prose.sh")"
  # The fifth fixture is the one shape neither another fixture nor any marker-free site of this script has: a `$( … )`
  # inside a double-quoted span, which is code again, so that a build reached through an assignment is seen at all. The
  # one live site of that shape, `work="$("$artifact" image run …)"` in `case_image_run`, carries a marker, so a stack
  # treating the substitution as opaque would leave the tree's own answer clean and only this line red.
  expected="$root/stack.sh:2: fixture_stack: "'work="$("$artifact" image run tagged -- true)"'
  check "$name/build-sites/stack" "$expected" "$(unchecked_build_sites "$root/stack.sh")"
  # And the pass reaches the end of the **real** file and not only of a fixture: the fixtures are five to eight lines
  # and the tree's negative proofs land mid-file, so a machine that desynchronised at some construct and re-synchronised
  # before EOF would leave the rest of seventeen thousand lines unread with nothing red — the EOF diagnostics fire only
  # on a construct still open there. One unmarked build appended after this script's last line is named at the line it
  # was appended at, which is the item's own "one more `image build` and it is red", measured on this script.
  cp "$script" "$root/script.sh"
  printf '  "$artifact" image build --base\n' >>"$root/script.sh"
  expected="$root/script.sh:$(wc -l <"$root/script.sh" | tr -d '[:space:]'): -: "'"$artifact" image build --base'
  check "$name/build-sites/end" "$expected" "$(unchecked_build_sites "$root/script.sh")"
  # A **floor** and not a count, for 6's reason: a new case's build through the helper must cost nothing here, while a
  # wholesale move of the sites into a spelling the needle cannot see — a helper of its own, a verb built from a
  # variable — has to be red in the run that carries it. What it counts is narrower than "the sites that go through
  # `run_build`": statements here whose first argument is spelled `"$name`, which is how all five are written and what
  # keeps the helper fixture above out of it — that fixture's own `run_build fixture_helper` line is a heredoc body in
  # this same file, so a `grep` on the helper's name would count a fixture, which is a weaker floor and not a stronger
  # one. Narrow is the spelling's price: a site refactored to `run_build "${name}/verb"`, or two arms folded into one
  # loop, leaves the count at 4 and this red, and the fix is the spelling or the floor, together with the sites.
  sites="$(grep -cE '^[[:space:]]*run_build "\$name' "$script" || true)"
  [ "$sites" -ge 5 ] ||
    fail "$name/build-sites/floor" "only $sites sites build through run_build, so the rule's conversion is not done"
  assertions=$((assertions + 1))

  # 8. The third shape: a run that was **selected** is a smaller run, and its two lines say so (ADR-0173). The counter
  # is the cases it dispatched, the total is every case the gate has, and the selection's own words are what decides — a
  # selection that happens to name every case still reads as a selection, because the phases it skipped are in no case
  # count.
  check "$name/host/selected" "verify: 7 assertions over 1 of $total cases, ok" \
    "$(gate_summary 7 0 0 '--case case_health' 1 "$total")"
  check "$name/host/selected/all-cases" "verify: 7 assertions over $total of $total cases, ok" \
    "$(gate_summary 7 0 0 '--phase fmt' "$total" "$total")"
  check "$name/selected/not-run" \
    "verify: --case case_health selected 1 of $total cases, and every phase printed as SKIP above did not run" \
    "$(gate_not_run '--case case_health' 1 "$total")"
  # A session's selected run keeps the sentence that stops a container's run reading as the proof, gains only the
  # count of cases, and still withholds `ok` — a selection never turns the word on in a session.
  check "$name/session/selected" \
    "verify: 7 assertions over 1 of $total cases, 3 checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven" \
    "$(gate_summary 7 3 1 '--phase test' 1 "$total")"
  shows 'over 1 of ' "$(gate_summary 7 3 1 '--phase test' 1 "$total")" "$name/session/selected/count"
  case "$(gate_summary 7 3 1 '--phase test' 1 "$total")" in
    *ok) fail "$name/session/selected/withholds-ok" "the session's selected line still says ok: $(gate_summary 7 3 1 '--phase test' 1 "$total")" ;;
  esac
  assertions=$((assertions + 1))
  # And the last line's shape is the one the script really ends with, in the call that passes the selection and both
  # counts — a second call site would be a line no case reads.
  check "$name/last-line" \
    'gate_summary "$assertions" "$checks_not_measured" "$in_session" "$selection" "$cases_run" "$cases_total"' \
    "$(tail -n 1 "$script")"
  has 'gate_not_run "$selection" "$cases_run" "$cases_total"' "$name/not-run/called"
  rm -rf "$root"
}

# The gate's own selection: `--list`, `--case`, `--phase`, the two lines a selected run ends with, and the refusals that
# keep a name from being guessed at (ADR-0173).
#
# The subject is this script's parser and its plan, and the runs are real invocations of `scripts/verify.sh` — this
# gate's own cases, whole — which cost seconds because the cases they name need no artifact: a claim, the crate-set
# precheck, then a case of greps. Nothing here is cargo's, npm's, a daemon's or the artifact's.
#
# **Those nested runs can sweep, so their records and labels are the case's business.** Each child is this script, and
# its preamble sweeps stale labels and claims its own `target/verify-run-<pid>` record; its `EXIT` sweep removes only
# containers and networks carrying a dead run's label or its own. The outer run's record is live, so a child's sweep
# never removes the outer run's labelled containers (ADR-0186, "What this does not measure").
#
# What it cannot measure, and does not pretend to: a selected run of a phase that **builds**. `--case case_health` is
# `build`, `embed` and the serve phase around one case, and this case runs inside the run whose `dist/` those phases
# write. So the artifact half of the plan is asserted where it is decided, and the executed half is the cases that need
# nothing.
#
# The nested runs claim a record each under `target/verify-run-<pid>/`, which their own traps leave behind for the next
# run's sweep. This case takes back the ones its children made: a record is the child's, and a case's children are the
# case's business — the outer run's record is the only one a gate run leaves standing.
case_gate_selection() {
  local name=case_gate_selection root="$repo_root/target/verify-gate-selection-$$"
  local script="$repo_root/scripts/verify.sh" out="$root/out" err="$root/err" rc=0
  local listed names total before after record last phases_count asked owner phase case_name tier tiers_by_body

  # carries <snippet> <assertion>: the script carries the snippet, and it is one assertion — the shape
  # `case_gate_summary` uses for the footer, and the only measurement a plan that builds can have here.
  carries() {
    grep -qF -- "$1" "$script" || fail "$2" "'$1' is not in $script"
    assertions=$((assertions + 1))
  }
  # says <snippet> <text> <assertion>: the text carries the snippet, and it is one assertion.
  says() {
    case "$2" in
      *"$1"*) ;;
      *) fail "$3" "'$1' is not in: $2" ;;
    esac
    assertions=$((assertions + 1))
  }
  # records: the run records this tree holds, one path a line.
  records() { ls -d "$repo_root"/target/verify-run-* 2>/dev/null | sort || true; }

  rm -rf "$root"
  mkdir -p "$root"
  before="$(records)"

  # 1. `--list` is every case this gate counts, one `<phase> <case> <tier>` line each — the shape a ticket, a report and
  # the app can all name — and it exits before the run exists: no record claimed, nothing swept.
  rc=0
  "$script" --list >"$out" 2>"$err" || rc=$?
  check "$name/list/exit" 0 "$rc"
  check "$name/list/stderr" "" "$(cat "$err")"
  check "$name/list/record" "$before" "$(records)"
  listed="$(wc -l <"$out" | tr -d '[:space:]')"
  # Every line is a phase this gate runs, a case name and one of the three tiers, and nothing else: a header, a count, a
  # warning or a fourth word in the tier column fails here.
  check "$name/list/shape" 0 \
    "$(grep -cvE '^(quick|summary|cleanup|selection|controller) case_[a-z0-9_]+ (sandbox|daemon|network)$' "$out" || true)"
  # The names are the ones the script's own `case_*` functions are, less the sweep — which is the serve phase's last act
  # rather than a case. One list, read by all four readers of it: a case function added and not listed is red here, and
  # so is a name listed twice.
  names="$(grep -oE '^case_[a-z0-9_]+\(\) \{' "$script" | sed 's/() {//' | grep -vx case_no_cors_header | sort)"
  check "$name/list/names" "$names" "$(awk '{ print $2 }' "$out" | sort)"
  check "$name/list/count" "$(printf '%s\n' "$names" | wc -l | tr -d '[:space:]')" "$listed"
  # And every phase that is one case is listed with its own phase and its tier: `--case` and `--phase` have to agree
  # about which phase a case belongs to, and this is the one place the two spellings are compared.
  last="$(cat "$out")"
  for record in 'quick case_gate_quick sandbox' 'summary case_gate_summary sandbox' \
    'cleanup case_gate_cleanup sandbox' 'selection case_gate_selection sandbox'; do
    says "$record" "$last" "$name/list/phase-case"
  done
  # The tier is the answer to a question only this script can answer — which of its cases a container without a Docker
  # daemon cannot measure, and which of those also need the source a build fetches — so it is measured against the answer
  # itself and not against a second list (ADR-0177, ADR-0179). A case's tier is `daemon` when its own body holds the
  # guard ADR-0171 D3's table names: the CLI asked for, the daemon
  # asked, and the `SKIP` that condition prints — read as one statement, in the window of the CLI test's `if` and the few
  # lines under it, and not as three words that need only co-exist somewhere in the body. `case_container_mounts` and
  # `case_root_refusal` ask the two questions in two statements and a case prints its `SKIP` over lines,
  # which is what the window's slack is for; `case_smoke` is the near miss it keeps out, with the CLI and daemon tests on
  # one line and a `printf note` where the others `skip`. A comment is not code, so the comments are dropped before the
  # body is read — the wrapper's case discusses both tests in prose and skips for neither. `network` is the guard's case
  # whose body also calls `run_build` on its own name, which is the one build shape that can answer 4 (ADR-0111). Both
  # directions are this one comparison: a `daemon_cases` name whose body has no such guard is red here, and so is a
  # controller case a session cannot
  # measure that the declaration left out — and the bodies are the script's own bytes, so a case that gained or lost its
  # guard without the declaration moving is red too.
  tiers_by_body="$(awk '
    FNR == NR { wanted[$2] = 1; next }
    /^case_[a-z0-9_]+\(\) \{$/ { name = $1; sub(/\(\)/, "", name); guard = 0; build = 0; win = ""; left = 0; next }
    /^}$/ {
      if (name in wanted) print name, (guard ? (build ? "network" : "daemon") : "sandbox")
      name = ""; guard = 0; build = 0; win = ""; left = 0
      next
    }
    {
      if (name == "" || $0 ~ /^[ \t]*#/) next
      if ($0 ~ /^[ \t]*run_build "\$name/) build = 1
      if (left > 0) {
        if ($0 ~ /^[ \t]*skip /) sawskip = 1
        win = win "\n" $0
        if (sawskip && win ~ /docker (info|version)/) guard = 1
        left--
        next
      }
      if ($0 ~ /^[ \t]*if ! command -v docker/) { win = $0; left = 6; sawskip = 0; next }
    }
  ' "$out" "$script" | sort)"
  check "$name/list/tier" "$(awk '{ print $2, $3 }' "$out" | sort)" "$tiers_by_body"
  # 1b. And a daemon-tier case **names the fact only a real daemon can show** (ADR-0179). The marker is the case's own
  # sentence about what a fake could not carry, and it is what makes "can this move?" a question with an answer rather
  # than an audit — so it is one marker per daemon case and none anywhere else, which the two comparisons below assert
  # in both directions: the names carrying exactly one are the daemon and network ones, and no case carries two.
  check "$name/list/marker" \
    "$(awk '$3 != "sandbox" { print $2 }' "$out" | sort)" \
    "$(awk '
      /^case_[a-z0-9_]+\(\) \{$/ { name = $1; sub(/\(\)/, "", name); marks = 0; next }
      /^}$/ { if (marks == 1) print name; name = ""; marks = 0; next }
      name != "" && /^[ \t]*#[ \t]*daemon-only: ./ { marks++ }
    ' "$script" | sort)"
  check "$name/list/marker/once" "" \
    "$(awk '
      /^case_[a-z0-9_]+\(\) \{$/ { name = $1; sub(/\(\)/, "", name); marks = 0; next }
      /^}$/ { if (marks > 1) print name; name = ""; marks = 0; next }
      name != "" && /^[ \t]*#[ \t]*daemon-only: ./ { marks++ }
    ' "$script" | sort)"
  total="$listed"

  # 2. A name that is not a case is misuse: 2, the name, the list, and nothing else — before this run exists, so a typo
  # costs a millisecond and leaves no record, no swept leftover and no phase mark. And **one name and not a pattern**:
  # a metacharacter name is a name the gate does not have, so it is refused rather than matched against a name it does
  # — a lookup spelled as a regular expression would accept `case_healt.`, dispatch no case, and end `ok` over a run
  # that measured nothing, which is the shape the guard below the phase sequence refuses too.
  for record in 'plain|nosuch' 'dot|case_healt.' 'bracket|case_gate_summ[a]ry' 'anchor|case_health$'; do
    last="${record%%|*}"
    asked="${record#*|}"
    rc=0
    "$script" --case "$asked" >"$out" 2>"$err" || rc=$?
    check "$name/no-case/$last/exit" 2 "$rc"
    check "$name/no-case/$last/stdout" "" "$(cat "$out")"
    says "verify.sh: no case named $asked" "$(cat "$err")" "$name/no-case/$last/sentence"
    says '  controller case_health' "$(cat "$err")" "$name/no-case/$last/names"
    check "$name/no-case/$last/record" "$before" "$(records)"
  done

  # 3. A phase that is not one is misuse too, and its refusal is the phase vocabulary itself — read back below to count
  # the `SKIP` lines a selected run prints, rather than writing the number down twice.
  rc=0
  "$script" --phase nosuch >"$out" 2>"$err" || rc=$?
  check "$name/no-phase/exit" 2 "$rc"
  check "$name/no-phase/stdout" "" "$(cat "$out")"
  says 'verify.sh: these are the phases, cheapest first: fmt clippy web test quick summary cleanup selection build embed controller' \
    "$(cat "$err")" "$name/no-phase/names"
  phases_count="$(sed -n 's/.*cheapest first: //p' "$err" | wc -w | tr -d '[:space:]')"

  # 4. And the selections that cannot be read: `--list` with a selection, two kinds of selection at once, and a flag
  # whose name is missing. Each is 2 with one sentence, and none of them reaches a phase.
  rc=0
  "$script" --list --case case_health >"$out" 2>"$err" || rc=$?
  check "$name/list/selected/exit" 2 "$rc"
  says 'verify.sh: --list takes no selection' "$(cat "$err")" "$name/list/selected/sentence"
  rc=0
  "$script" --phase test --case case_health >"$out" 2>"$err" || rc=$?
  check "$name/two-selections/exit" 2 "$rc"
  says 'verify.sh: --phase and --case are two selections' "$(cat "$err")" "$name/two-selections/sentence"
  rc=0
  "$script" --case >"$out" 2>"$err" || rc=$?
  check "$name/no-name/exit" 2 "$rc"
  says 'verify.sh: --case needs a case name' "$(cat "$err")" "$name/no-name/sentence"

  # 5. A selected run, whole: one case of this gate, every other phase printing one `SKIP <phase>:` line instead of a
  # mark, and two lines at the end that say which case and how many of how many. `case_gate_summary` is the case rather
  # than `case_health` because the artifact phases are not this case's subject — it is the run that measures them.
  rc=0
  "$script" --case case_gate_summary >"$out" 2>"$err" || rc=$?
  check "$name/one-case/exit" 0 "$rc"
  last="$(tail -n 1 "$out")"
  # The last line's shape is the one this run's mode implies, and a nested run inherits the mode the same way: a host's
  # or a Sysbox session's with an answering inner daemon says `ok` over the cases it measured, while a daemon-free
  # session's carries the same clause and withholds that word (ADR-0200).
  if gate_daemon_free_session; then
    check "$name/one-case/last-line" 1 \
      "$(grep -cE "^verify: [0-9]+ assertions over 1 of $total cases, [0-9]+ checks named above as not measurable here by this gate's own cases: .*the tree is not proven\$" <<<"$last" || true)"
  else
    check "$name/one-case/last-line" 1 \
      "$(grep -cE "^verify: [0-9]+ assertions over 1 of $total cases, ok\$" <<<"$last" || true)"
  fi
  says "verify: --case case_gate_summary selected 1 of $total cases, and every phase printed as SKIP above did not run" \
    "$(tail -n 2 "$out" | head -n 1)" "$name/one-case/not-run"
  # The phases it ran, in order, are the one it selected — read back from the marks rather than from a count, so a
  # phase that ran without being selected is a red line here.
  check "$name/one-case/marks" "summary" "$(grep -E '^== ' "$out" | sed 's/^== \(.*\) ==$/\1/' | tr '\n' ' ' | sed 's/ $//')"
  says 'ok summary: case_gate_summary' "$(cat "$out")" "$name/one-case/phase"
  # Every other phase said why it did not run, in the shape `--no-build` already used, at column 0 where the `^SKIP`
  # line is read.
  check "$name/one-case/skips" "$((phases_count - 1))" "$(grep -cE '^SKIP [a-z]+: ' "$out" || true)"
  says 'SKIP fmt: --case case_gate_summary names cases and not this phase, so this phase did not run' "$(cat "$out")" \
    "$name/one-case/skip/fmt"
  says 'SKIP controller: --case case_gate_summary names cases and not this phase, so this phase did not run' "$(cat "$out")" \
    "$name/one-case/skip/controller"
  # A case that is not a controller case reaches neither artifact phase, which is the half of the plan this case can execute.
  says 'SKIP build: --case case_gate_summary names cases and not this phase, so this phase did not run' "$(cat "$out")" \
    "$name/one-case/skip/build"
  says 'SKIP embed: --case case_gate_summary names cases and not this phase, so this phase did not run' "$(cat "$out")" \
    "$name/one-case/skip/embed"

  # 6. A selected phase: the one it names, and the clause says that rather than naming cases.
  rc=0
  "$script" --phase summary >"$out" 2>"$err" || rc=$?
  check "$name/one-phase/exit" 0 "$rc"
  says "verify: --phase summary selected 1 of $total cases, and every phase printed as SKIP above did not run" \
    "$(tail -n 2 "$out" | head -n 1)" "$name/one-phase/not-run"
  says 'SKIP test: --phase summary names one phase and what that phase needs first, so this phase did not run' \
    "$(cat "$out")" "$name/one-phase/skip/test"
  check "$name/one-phase/marks" "summary" "$(grep -E '^== ' "$out" | sed 's/^== \(.*\) ==$/\1/' | tr '\n' ' ' | sed 's/ $//')"

  # 7. `--case` repeats: two cases from two phases in one run, counted as two, in the order the gate reaches them rather
  # than in the order they were typed. The second is the cleanup script's own contract, which is a real case and not a
  # stand-in — that is what makes this a fact about selection rather than about a fixture.
  rc=0
  "$script" --case case_gate_cleanup --case case_gate_summary >"$out" 2>"$err" || rc=$?
  check "$name/two-cases/exit" 0 "$rc"
  says "verify: --case case_gate_cleanup --case case_gate_summary selected 2 of $total cases" \
    "$(tail -n 2 "$out" | head -n 1)" "$name/two-cases/not-run"
  check "$name/two-cases/marks" "summary cleanup" \
    "$(grep -E '^== ' "$out" | sed 's/^== \(.*\) ==$/\1/' | tr '\n' ' ' | sed 's/ $//')"
  says 'ok summary: case_gate_summary' "$(cat "$out")" "$name/two-cases/summary"
  says 'ok cleanup: case_gate_cleanup' "$(cat "$out")" "$name/two-cases/cleanup"

  # 8. The half of the plan this case cannot execute — what a selection of a controller case reaches — asserted where it is
  # decided. A controller case is facts about the artifact, so the two artifact phases run; `test` needs the app the `web`
  # phase built, so a phase-shaped `test` reaches it; and `serve` needs the artifact too. Each is one line of the plan,
  # and a plan moved without this case is a red line here rather than a selected run that measured an old artifact.
  carries 'build | embed | controller) selected_controller_case ;;' "$name/plan/controller-case"
  carries 'web) [ "$selected_phase" = test ] && return 0 ;;' "$name/plan/test-needs-web"
  carries 'build | embed) [ "$selected_phase" = controller ] && return 0 ;;' "$name/plan/controller-needs-artifact"
  carries 'phase_or_skip fmt "${GATE_FMT[@]}"' "$name/plan/fmt"

  # 9. And the half of the mapping a `grep` cannot see: **every** `<phase> <case> <tier>` line `--list` prints is a line
  # `--case` dispatches. `reaches` is a third place a case's phase is spelled — the list, the phase sequence and this
  # mapping — and a case added to the first two and forgotten in the third would print `ok` over `0 of <m> cases` with no
  # red line anywhere. Measured by setting the three globals the parser sets and asking `reaches` itself in a subshell, so this
  # run's own selection is untouched and the answer is the gate's rather than a copy of its plan.
  rc=0
  "$script" --list >"$out" 2>"$err" || rc=$?
  check "$name/reaches/list" 0 "$rc"
  while read -r phase case_name tier; do
    [ -n "$phase" ] || continue
    ( selection="--case $case_name"; selected_cases=("$case_name"); selected_phase="";
      reaches "$phase" ) ||
      fail "$name/reaches/$case_name" "--list prints '$phase $case_name' and --case $case_name reaches no phase $phase"
    assertions=$((assertions + 1))
  done <"$out"
  # The controller half is the same rule one step out: a controller case is a fact about the artifact, so a selection of one reaches
  # the two phases that write it and the phase that dispatches it — and nothing else does.
  ( selection="--case case_health"; selected_cases=(case_health); selected_phase="";
    reaches build && reaches embed && reaches controller && ! reaches test && ! reaches fmt ) ||
    fail "$name/reaches/controller-case" "--case case_health does not reach exactly build, embed and controller"
  assertions=$((assertions + 1))

  # The nested runs' records, taken back — **only the ones whose run is over**. A record is named for the pid that owned
  # the run, so a pid that is gone is the rule `scripts/gate-cleanup.sh` calls a stale record, and it is the only rule
  # this case may apply to a record it did not claim: a second `scripts/verify.sh` started in this worktree while this
  # case ran owns a **live** record, and removing it would destroy the marker its own children are found by — the one leak
  # the marker exists to prevent (`--claim` spares a live record and the next run's sweep reports the stale ones). The
  # starttime half of the same test is `case_gate_cleanup`'s subject; a host with no readable /proc is the one shape this
  # arm shares with the sweep, and it reads every record as dead either way.
  after="$(records)"
  for record in $after; do
    if printf '%s\n' "$before" | grep -qxF "$record"; then
      continue
    fi
    owner="$(cut -d' ' -f1 "$record/owner" 2>/dev/null || true)"
    case "$owner" in
      '' | *[!0-9]*) continue ;;
    esac
    if [ ! -d "/proc/$owner" ]; then
      rm -rf "$record"
    fi
  done
  after=""
  for record in $(records); do
    if printf '%s\n' "$before" | grep -qxF "$record"; then
      continue
    fi
    after="$after $record"
  done
  check "$name/records/taken-back" "" "$(echo $after)"
  rm -rf "$root"
}

# The gate's own hygiene (`scripts/gate-cleanup.sh`): the record a run claims, the pass that kills only what a
# *dead* run's marker names, the directory rule that is retroactive, the lock and the root it is taken under, and the
# refusals that keep a heuristic from being a licence to kill. The arms that name a root use `--worktree`; the two that
# take the implicit one — the registered-worktree arm and the lock-root arms — run a **copy** of the script inside a
# scratch repository, so the roots it reads from `git worktree list` are that copy's and never this checkout's: nothing
# here can read or touch this run's own `target/`. `GATE_CLEANUP_GRACE=1` keeps a sweep from costing a gate.
#
# The fakes are what make this measurable without a real leak: `HOLOSMITH_GATE_RUN=<record>` is set on the child
# explicitly, because a child of *this* case inherits verify.sh's own **live** marker and would (correctly) be
# spared — which is the trap this comment exists to keep the next author out of. Every fake's stdio is redirected
# into the scratch tree, because a background process holding this script's stdout open would hold the whole gate.
#
# What it cannot measure, and does not pretend to: the pid-reuse interleaving the lock exists for (a pid cannot be
# forced to wrap, so the lock arm proves the mutex and ADR-0089 carries the reasoning), and TERM-then-KILL of a
# descendant that scrubbed its environment (invisible by construction — the header says so). The script's
# no-/proc sentence is not measurable either, because a gate that needs /proc to run at all refuses that host
# long before this case.
case_gate_cleanup() {
  local name=case_gate_cleanup root="$repo_root/target/verify-gate-cleanup-$$"
  local script="$repo_root/scripts/gate-cleanup.sh"
  local out="$root/out" err="$root/err" empty="$root/empty" absent="$root/absent" scratch="$root/elsewhere"
  local dead live live_start mark weird weird_start holder faker rc=0 pid n
  local legacy_a legacy_b legacy_c legacy_op legacy_out legacy_ng mktemp_b mktemp_c mktemp_out withheld=0
  local lockmain lockwt locknamed
  local before=$assertions
  local -a fakes=()

  # has <file> <snippet> <assertion>: the snippet is in the file, and it is one assertion.
  has() {
    grep -qF -- "$2" "$1" || fail "$3" "'$2' is not in: $(head -c 500 "$1")"
    assertions=$((assertions + 1))
  }
  # run_in <root> [args...]: one invocation, exit status in rc, report in $out and $err.
  run_in() {
    local where="$1"
    shift
    rc=0
    GATE_CLEANUP_GRACE=1 "$script" --worktree "$where" "$@" >"$out" 2>"$err" || rc=$?
  }
  # The conditions below are waited for, never slept past: a fixed sleep is a guess about how fast this machine is,
  # and a guess that is too short makes a green arm flaky while one that is too long costs every run. Each poll is
  # 50 ms and gives up after ~5 s, so a fact that never arrives fails here with its own name instead of somewhere
  # downstream.
  marked() { # <pid> <record>: the child carries exactly this marker
    local entry
    [ -r "/proc/$1/environ" ] || return 1
    while IFS= read -r -d '' entry; do
      [ "$entry" = "HOLOSMITH_GATE_RUN=$2" ] && return 0
    done <"/proc/$1/environ" 2>/dev/null || true
    return 1
  }
  argv_has() { # <pid> <argument>: the child's argv holds this whole argument
    local arg
    [ -r "/proc/$1/cmdline" ] || return 1
    while IFS= read -r -d '' arg; do
      [ "$arg" = "$2" ] && return 0
    done <"/proc/$1/cmdline" 2>/dev/null || true
    return 1
  }
  alive() { [ -d "/proc/$1" ]; }
  gone() { [ ! -d "/proc/$1" ]; }
  wait_for() { # <condition> [args...]: poll it, 50 ms a step, ~5 s of patience
    local condition="$1" n=0
    shift
    while [ "$n" -lt 100 ]; do
      "$condition" "$@" && return 0
      sleep 0.05
      n=$((n + 1))
    done
    return 1
  }

  # A pid that cannot exist: one past `pid_max`, which is what makes "dead" a fact rather than a guess.
  dead="$(cat /proc/sys/kernel/pid_max 2>/dev/null || echo 65536)"
  case "$dead" in
    ''|*[!0-9]*) dead=65536 ;;
  esac
  dead=$((dead + 1))

  # `/proc` is the one thing every arm below reads, and this gate does not run on a host without it (the musl
  # artifact, `/dev/tcp` and this cleanup all assume it). So it is an assertion, not a skip: a skip here would leave
  # `ok cleanup` printed by `run_phase` for a case that measured nothing.
  check "${name}/proc" yes "$([ -r /proc/self/stat ] && echo yes || echo no)"

  # The scratch tree first, because every arm below writes its output into it — including arm 0, whose only subject is
  # the record `verify.sh` claimed.
  rm -rf "$root"
  mkdir -p "$root/target" "$empty"

  # 0. The wiring, before the script: `verify.sh` claims with `--owner "$$"`, so the record that names this run carries
  # **this** process and its starttime. The bug this arm exists for is the one that shipped once and was caught by hand:
  # inside `$( )`, `$PPID` is the substitution's own shell, so a record naming it reads as a dead run to the next
  # cleanup, and that cleanup then kills a live run's children. Both halves are asserted — the path and the owner file.
  check "${name}/wiring/path" "$repo_root/target/verify-run-$$" "${HOLOSMITH_GATE_RUN:-}"
  check "${name}/wiring/owner" "$$ $(awk '{ sub(/^.*\) /, ""); print $20 }' "/proc/$$/stat")" \
    "$(cat "${HOLOSMITH_GATE_RUN:-/nonexistent}/owner" 2>/dev/null)"
  # …and the record is live as far as the script is concerned, which is the reading that matters.
  run_in "$repo_root" --dry-run
  has "$err" "live run verify-run-$$" "${name}/wiring/live"

  # 1. Nothing to clean says nothing: a directory with no `target/` and one with an empty one are both exits 0 with
  # no output, which is what makes a clean run's log start at `== fmt ==`.
  run_in "$empty"
  check "${name}/empty/exit" 0 "$rc"
  check "${name}/empty/silent" "" "$(cat "$out" "$err")"

  # 2. The claim: the path on stdout, the caller it names in the owner file, and that owner read back as live.
  live=$BASHPID
  run_in "$root" --claim --owner "$live"
  check "${name}/claim/exit" 0 "$rc"
  check "${name}/claim/path" "$root/target/verify-run-$live" "$(cat "$out")"
  live_start="$(sed -n 's/^[0-9][0-9]* //p' "$root/target/verify-run-$live/owner" 2>/dev/null)"
  [ -n "$live_start" ] || fail "${name}/claim/owner" "the owner file names no starttime: $(cat "$root/target/verify-run-$live/owner" 2>/dev/null)"
  assertions=$((assertions + 1))

  # 3. A dead run and a live one, side by side, with a marked child each and a third child whose marker is the dead
  # record's name plus a digit — the prefix that must never match.
  mark="$root/target/verify-run-$dead"
  mkdir -p "$mark" "$root/target/verify-cross-$dead" "$root/target/verify-live-$live"
  printf '%s 1\n' "$dead" >"$mark/owner"
  HOLOSMITH_GATE_RUN="$mark" sleep 120 >"$root/marked.out" 2>&1 &
  fakes+=("$!")
  HOLOSMITH_GATE_RUN="${mark}123" sleep 120 >"$root/prefix.out" 2>&1 &
  fakes+=("$!")
  wait_for marked "${fakes[0]}" "$mark" || fail "${name}/marked/start" "the marked child never carried its marker"
  wait_for marked "${fakes[1]}" "${mark}123" || fail "${name}/prefix/start" "the prefix child never carried its marker"

  # 4. `--dry-run` reports both and changes neither: a listing that acted would be the one thing a dry run may not do.
  run_in "$root" --dry-run
  check "${name}/dry/exit" 0 "$rc"
  has "$err" "dead run verify-run-$dead" "${name}/dry/dead_line"
  has "$err" "live run verify-run-$live" "${name}/dry/live_line"
  has "$err" "would kill" "${name}/dry/kill_line"
  has "$err" "would remove $root/target/verify-cross-$dead" "${name}/dry/dir_line"
  check "${name}/dry/nothing_killed" yes "$(kill -0 "${fakes[0]}" 2>/dev/null && echo yes || echo no)"
  check "${name}/dry/nothing_removed" yes "$([ -d "$root/target/verify-cross-$dead" ] && echo yes || echo no)"

  # 5. The real cleanup: the dead run's marked child goes, the prefix child stays, the dead run's scratch goes, and the
  # live run's is untouched. This is the whole design in one arm.
  run_in "$root"
  check "${name}/cleanup/exit" 0 "$rc"
  wait_for gone "${fakes[0]}" || fail "${name}/cleanup/marked_dead" "the marked child is still alive after the cleanup"
  check "${name}/cleanup/marked_dead" no "$(kill -0 "${fakes[0]}" 2>/dev/null && echo yes || echo no)"
  check "${name}/cleanup/prefix_alive" yes "$(kill -0 "${fakes[1]}" 2>/dev/null && echo yes || echo no)"
  check "${name}/cleanup/dead_dir_gone" no "$([ -d "$root/target/verify-cross-$dead" ] && echo yes || echo no)"
  check "${name}/cleanup/record_gone" no "$([ -d "$mark" ] && echo yes || echo no)"
  check "${name}/cleanup/live_dir_kept" yes "$([ -d "$root/target/verify-live-$live" ] && echo yes || echo no)"
  # The prefix child is not even reported as a mention: `verify-run-12` is not a prefix of `verify-run-123`.
  case "$(cat "$out" "$err")" in
    *"verify-run-${dead}123"*) fail "${name}/cleanup/prefix_mention" "a name one digit longer was treated as the record" ;;
    *) assertions=$((assertions + 1)) ;;
  esac

  # 6. The second pass is silent and removes nothing, which is what makes this safe to call at every boot.
  run_in "$root" --quiet
  check "${name}/again/exit" 0 "$rc"
  check "${name}/again/silent" "" "$(cat "$out" "$err")"

  # 7. The lock. A holder takes it, announces itself, holds it past a whole `--claim`, and the claim must return only
  # after the release — the mutex that makes a reused pid's identical record path unreachable by a concurrent pass.
  rm -f "$root/held" "$root/released"
  (flock 8 && : >"$root/held" && sleep 0.6 && : >"$root/released") 8>>"$root/target/gate-cleanup.lock" &
  holder=$!
  for _ in $(seq 1 100); do
    [ -e "$root/held" ] && break
    sleep 0.05
  done
  [ -e "$root/held" ] || fail "${name}/lock/held" "the holder never took the lock"
  run_in "$root" --claim --owner "$live"
  check "${name}/lock/claim_exit" 0 "$rc"
  check "${name}/lock/waited" yes "$([ -e "$root/released" ] && echo yes || echo no)"
  wait "$holder" 2>/dev/null || true

  # 8. Legacy shapes: three the gate can leave, and three near-misses that must survive even with `--yes`. One set of
  # six processes and four passes says what six separate arms would, and the near-misses are the point — a heuristic
  # that cannot tell a gate's controller from an operator's is the one failure this flag may not have.
  #
  #   (a) an argv naming a dead run's `target/verify-<name>-<pid>`   — only this gate makes those
  #   (b) a `holosmith-controller` booted from a `mktemp` config, cwd a worktree of this repository
  #   (c) a push receiver under /tmp, cwd a worktree of this repository
  # and against them: an operator's own controller (a real config path), one whose cwd is outside every worktree, and
  # a program the gate never starts carrying a matching path.
  #
  # The fakes are copies of `/bin/sh` named for the program they imitate, because the shape is about argv[0]'s
  # basename — and a `-c` loop with a 0.1 s sleep in it, so killing one leaves at most a 100 ms `sleep` behind.
  mkdir -p "$root/bin"
  cp /bin/sh "$root/bin/holosmith-controller"
  cp /bin/sh "$root/bin/node"
  mktemp_b="/tmp/tmp.gate-cleanup-$dead-b"
  mktemp_c="/tmp/tmp.gate-cleanup-$dead-c"
  mktemp_out="/tmp/tmp.gate-cleanup-$dead-outside"
  (cd "$root" && exec "$root/bin/holosmith-controller" -c 'while :; do sleep 0.1; done' \
    --config "$mktemp_b/config.toml" --data-dir "$mktemp_b/data") >"$root/legacy-b.out" 2>&1 &
  legacy_b=$!
  (cd "$root" && exec "$root/bin/node" -c 'while :; do sleep 0.1; done' "$mktemp_c/push-receiver.mjs") \
    >"$root/legacy-c.out" 2>&1 &
  legacy_c=$!
  (cd "$root" && exec "$root/bin/holosmith-controller" -c 'while :; do sleep 0.1; done' \
    --config "$root/holosmith.toml" --data-dir "$root/data") >"$root/legacy-operator.out" 2>&1 &
  legacy_op=$!
  (cd /tmp && exec "$root/bin/holosmith-controller" -c 'while :; do sleep 0.1; done' \
    --config "$mktemp_out/config.toml") >"$root/legacy-outside.out" 2>&1 &
  legacy_out=$!
  bash -c 'while :; do sleep 1; done' bash "$root/target/verify-cross-$dead/x" >"$root/legacy.out" 2>&1 &
  legacy_a=$!
  bash -c 'exec -a "$1" sleep 120' bash "$root/target/verify-cross-$dead/not-a-gate-program" \
    >"$root/notgate.out" 2>&1 &
  legacy_ng=$!
  # living <pids...>: one word per pid, so one assertion covers the whole set's fate.
  living() {
    local report="" p
    for p in "$@"; do
      if kill -0 "$p" 2>/dev/null; then report="$report yes"; else report="$report no"; fi
    done
    printf '%s' "${report# }"
  }
  wait_for argv_has "$legacy_a" "$root/target/verify-cross-$dead/x" || fail "${name}/legacy/a/start" "shape (a) never started"
  wait_for argv_has "$legacy_b" "$mktemp_b/config.toml" || fail "${name}/legacy/b/start" "shape (b) never started"
  wait_for argv_has "$legacy_c" "$mktemp_c/push-receiver.mjs" || fail "${name}/legacy/c/start" "shape (c) never started"
  wait_for argv_has "$legacy_op" "$root/holosmith.toml" || fail "${name}/legacy/operator/start" "the operator fake never started"
  wait_for argv_has "$legacy_out" "$mktemp_out/config.toml" || fail "${name}/legacy/outside/start" "the outside-cwd fake never started"
  wait_for argv_has "$legacy_ng" "$root/target/verify-cross-$dead/not-a-gate-program" ||
    fail "${name}/legacy/notgate/start" "the not-a-gate-program fake never started"
  # (b)'s cwd is the resolved root, which is the fact the shape rests on: assert it rather than assume it.
  check "${name}/legacy/b/cwd" "$root" "$(readlink -f "/proc/$legacy_b/cwd" 2>/dev/null)"

  # 8a. Off: the routine pass is marker-only, so every one of the six survives it.
  run_in "$root"
  check "${name}/legacy/off" "yes yes yes yes yes yes" \
    "$(living "$legacy_a" "$legacy_b" "$legacy_c" "$legacy_op" "$legacy_out" "$legacy_ng")"

  # 8b. `--dry-run`: the three shapes are listed with what identifies them (pid, cwd, argv), the three near-misses are
  # not mentioned at all, and nothing is signalled.
  run_in "$root" --legacy --dry-run
  check "${name}/legacy/dry_exit" 0 "$rc"
  has "$err" "legacy (a)" "${name}/legacy/a/listed"
  has "$err" "pid $legacy_b cwd $root: $root/bin/holosmith-controller" "${name}/legacy/b/listed"
  has "$err" "legacy (c)" "${name}/legacy/c/listed"
  has "$err" "WARNING: this is the shape most likely to be your own demo server" "${name}/legacy/b/warning"
  case "$(cat "$out" "$err")" in
    *": $legacy_op ("*) fail "${name}/legacy/operator/listed" "an operator's controller was listed" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  case "$(cat "$out" "$err")" in
    *": $legacy_out ("*) fail "${name}/legacy/outside/listed" "a controller outside every worktree was listed" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  case "$(cat "$out" "$err")" in
    *": $legacy_ng ("*) fail "${name}/legacy/notgate/listed" "a program the gate does not start was listed" ;;
    *) assertions=$((assertions + 1)) ;;
  esac
  check "${name}/legacy/dry_alive" "yes yes yes yes yes yes" \
    "$(living "$legacy_a" "$legacy_b" "$legacy_c" "$legacy_op" "$legacy_out" "$legacy_ng")"

  # 8c. No terminal and no --yes: refused, non-zero, and not one process signalled.
  rc=0
  GATE_CLEANUP_GRACE=1 "$script" --worktree "$root" --legacy </dev/null >"$out" 2>"$err" || rc=$?
  check "${name}/legacy/no_tty_exit" 2 "$rc"
  has "$err" "--yes" "${name}/legacy/no_tty_sentence"
  check "${name}/legacy/no_tty_alive" "yes yes yes yes yes yes" \
    "$(living "$legacy_a" "$legacy_b" "$legacy_c" "$legacy_op" "$legacy_out" "$legacy_ng")"

  # 8d. With it: the three shapes go, and the three near-misses stay — the assertion that makes the allow-list and the
  # cwd rule mean something.
  run_in "$root" --legacy --yes
  check "${name}/legacy/confirmed_exit" 0 "$rc"
  wait_for gone "$legacy_a" || fail "${name}/legacy/a/killed" "shape (a) survived --legacy --yes"
  wait_for gone "$legacy_b" || fail "${name}/legacy/b/killed" "shape (b) survived --legacy --yes"
  wait_for gone "$legacy_c" || fail "${name}/legacy/c/killed" "shape (c) survived --legacy --yes"
  check "${name}/legacy/shapes_killed" "no no no" "$(living "$legacy_a" "$legacy_b" "$legacy_c")"
  check "${name}/legacy/near_misses_kept" "yes yes yes" \
    "$(living "$legacy_op" "$legacy_out" "$legacy_ng")"
  for pid in "$legacy_op" "$legacy_out" "$legacy_ng"; do
    kill "$pid" 2>/dev/null || true
  done

  # 11. A worktree named by a symlink is swept at its resolved path — the one thing `realpath` is there for.
  ln -sfn "$root" "$root/link"
  mkdir -p "$root/target/verify-cross-$dead"
  run_in "$root/link"
  check "${name}/symlink/exit" 0 "$rc"
  check "${name}/symlink/resolved" no "$([ -d "$root/target/verify-cross-$dead" ] && echo yes || echo no)"

  # 12. Field 22 through a comm full of spaces and parentheses: the same record is live at the real starttime and
  # stale one jiffy later, which is the reading, not the arithmetic, being asserted.
  cp /bin/sleep "$root/a) b (c"
  "$root/a) b (c" 300 >"$root/weird.out" 2>&1 &
  weird=$!
  wait_for alive "$weird" || fail "${name}/comm/start" "the weird-comm fake never started"
  weird_start="$(awk '{ sub(/^.*\) /, ""); print $20 }' "/proc/$weird/stat" 2>/dev/null)"
  [ -n "$weird_start" ] || fail "${name}/comm" "could not read field 22 of a comm with parentheses"
  mkdir -p "$root/target/verify-run-$weird"
  printf '%s %s\n' "$weird" "$weird_start" >"$root/target/verify-run-$weird/owner"
  run_in "$root" --dry-run
  has "$err" "live run verify-run-$weird" "${name}/comm/live"
  printf '%s %s\n' "$weird" "$((weird_start + 1))" >"$root/target/verify-run-$weird/owner"
  run_in "$root" --dry-run
  has "$err" "dead run verify-run-$weird" "${name}/comm/stale"
  kill "$weird" 2>/dev/null || true
  rm -rf "$root/target/verify-run-$weird"

  # 13. A dead record is removed whether or not anything still carries it: a record names a run, and one left behind
  # with no children would otherwise cost one directory per run forever. Three of them here, next to the live run's,
  # which is the only one that may survive — and `--quiet` because the removal of a record is not news.
  for n in 1 2 3; do
    mkdir -p "$root/target/verify-run-$((dead + n))"
    printf '%s 1\n' "$((dead + n))" >"$root/target/verify-run-$((dead + n))/owner"
  done
  run_in "$root" --quiet
  check "${name}/records/exit" 0 "$rc"
  check "${name}/records/left" "$live" \
    "$(ls -d "$root"/target/verify-run-* 2>/dev/null | sed 's|.*/verify-run-||' | tr '\n' ' ' | sed 's/ $//')"

  # 14. A directory that cannot be removed is exit 1 with its path — the only failure this script may report that is
  # not a survivor. As root, 0500 denies nothing, so the arm says it did not run instead of passing vacuously.
  if [ "$(id -u)" -eq 0 ]; then
    # The two assertions this arm makes are not measurable as root, so they are counted as withheld below: a note
    # alone would let a root run read as fully green.
    printf 'note %s/removal: running as root, 0500 on a directory does not deny a delete\n' "$name"
    withheld=$((withheld + 2))
  else
    mkdir -p "$root/target/verify-cross-$dead/child"
    chmod 500 "$root/target/verify-cross-$dead"
    run_in "$root"
    check "${name}/removal/exit" 1 "$rc"
    has "$err" "could not remove $root/target/verify-cross-$dead" "${name}/removal/sentence"
    chmod 700 "$root/target/verify-cross-$dead"
    rm -rf "$root/target/verify-cross-$dead"
  fi

  # 15. A directory kept because its trailing pid is alive reads as information, not as a failure, and never touches
  # the exit code. The pid here is this very shell — which is the point: pid-only evidence cannot tell a live run from
  # a reused number, so the conservative reading is the one that ships, and it has to look harmless in the output.
  mkdir -p "$root/target/verify-reuse-$$"
  run_in "$root"
  check "${name}/reuse/exit" 0 "$rc"
  has "$err" "kept verify-reuse-$$: pid $$ is alive" "${name}/reuse/line"
  check "${name}/reuse/not_removed" yes "$([ -d "$root/target/verify-reuse-$$" ] && echo yes || echo no)"
  rm -rf "$root/target/verify-reuse-$$"

  # 16. Misuse is exit 2, never a pass: an unknown flag, and a root that does not resolve.
  run_in "$root" --nonsense
  check "${name}/misuse/flag" 2 "$rc"
  rc=0
  "$script" --worktree "$absent" >"$out" 2>"$err" || rc=$?
  check "${name}/misuse/absent" 2 "$rc"

  # 17. A registered checkout this host cannot see is skipped, and only a root the caller names is refused. The
  # repository is shared: a session's container path (`/work`, `/home/node/...`) stays in `git worktree list` after the
  # container that made it is gone, and a gate that stopped over one would measure nothing at all on the machine that
  # runs several sessions. Measured in a scratch repository of its own, because `git worktree list` is the
  # repository's answer and this arm must not depend on whose registrations this machine happens to carry.
  mkdir -p "$scratch/scripts"
  cp "$script" "$scratch/scripts/" && chmod 0755 "$scratch/scripts/gate-cleanup.sh" ||
    fail "${name}/unseen/copy" "could not copy the script into a scratch repository"
  git -C "$scratch" init --quiet >/dev/null 2>&1 ||
    fail "${name}/unseen/init" "could not make a scratch repository"
  git -C "$scratch" -c user.email=gate@example -c user.name=gate commit --quiet --allow-empty -m scratch >/dev/null 2>&1 ||
    fail "${name}/unseen/commit" "could not make the scratch repository's first commit"
  git -C "$scratch" worktree add --quiet "$scratch/gone" >/dev/null 2>&1 ||
    fail "${name}/unseen/register" "could not register a worktree in the scratch repository"
  rm -rf "$scratch/gone"
  rc=0
  "$scratch/scripts/gate-cleanup.sh" --dry-run >"$out" 2>"$err" || rc=$?
  check "${name}/unseen/exit" 0 "$rc"
  has "$err" "skipping a registered worktree this host cannot see: $scratch/gone" "${name}/unseen/sentence"
  rc=0
  "$scratch/scripts/gate-cleanup.sh" --worktree "$scratch/gone" --dry-run >"$out" 2>"$err" || rc=$?
  check "${name}/unseen/named_exit" 2 "$rc"
  has "$err" "not a directory: $scratch/gone" "${name}/unseen/named_sentence"
  rm -rf "$scratch"

  # 18. The repository's `target/` is not writable from every shape that runs this script. A session's container runs a
  # checkout that belongs to another uid (`root root 0755` on the machine this was found, against the session's 1000), so
  # `mkdir -p <repository>/target` fails there and a claim that refused over it would leave every session's run unmarked:
  # `wiring/path` above red, and the `cleanup` phase, which runs before the `controller` phase, ending the run before a single controller case.
  # So the **implicit** repository root falls back to the calling worktree's `target/`, which is where the record lands
  # anyway. Both halves are measured in scratch repositories of this case's own and neither needs a container: the lock
  # stays the repository's where that directory can be created, and moves to the worktree's own with one line saying so
  # where it cannot (ADR-0089).
  #
  # "Cannot be created" is a regular file where a directory must be rather than a 0555 root, because `mkdir -p` fails on
  # the file for euid 0 as well: this arm measures the fallback at every uid instead of withholding it as arm 14 does.
  lockmain="$root/fallback"
  lockwt="$root/fallback-wt"
  locknamed="$root/fallback-named"
  mkdir -p "$lockmain/scripts"
  cp "$script" "$lockmain/scripts/" && chmod 0755 "$lockmain/scripts/gate-cleanup.sh" ||
    fail "${name}/lockroot/copy" "could not copy the script into a scratch repository"
  git -C "$lockmain" init --quiet >/dev/null 2>&1 ||
    fail "${name}/lockroot/init" "could not make a scratch repository"
  # The copy is committed, not left untracked: the worktree below is a checkout of this commit, and this arm runs the
  # worktree's copy rather than the main root's. Git's own writes are quiet, and a failure here is this case's to name.
  git -C "$lockmain" -c user.email=gate@example -c user.name=gate add -A >/dev/null 2>&1 &&
    git -C "$lockmain" -c user.email=gate@example -c user.name=gate commit --quiet -m scratch >/dev/null 2>&1 ||
    fail "${name}/lockroot/commit" "could not commit the scratch repository's script"
  git -C "$lockmain" worktree add --quiet "$lockwt" >/dev/null 2>&1 ||
    fail "${name}/lockroot/worktree" "could not add a worktree to the scratch repository"

  # 18a. Where the common `target/` can be created: the lock is the repository's, the worktree's own `target/` holds
  # none, the record is the calling worktree's, and nothing is said about a fallback that did not happen.
  rc=0
  "$lockwt/scripts/gate-cleanup.sh" --claim --owner "$live" >"$out" 2>"$err" || rc=$?
  check "${name}/lockroot/shared_exit" 0 "$rc"
  check "${name}/lockroot/record" "$lockwt/target/verify-run-$live" "$(cat "$out")"
  check "${name}/lockroot/shared_lock" yes "$([ -e "$lockmain/target/gate-cleanup.lock" ] && echo yes || echo no)"
  check "${name}/lockroot/worktree_lock" no "$([ -e "$lockwt/target/gate-cleanup.lock" ] && echo yes || echo no)"
  check "${name}/lockroot/shared_silent" "" "$(cat "$err")"

  # 18b. And where it cannot: the same claim succeeds, the record path is unchanged, the lock is the worktree's own, and
  # exactly one line names what moved. The record is then read back as **live**, because a record is the address the
  # sweep finds a killed run's children by and a claim whose record the next run cannot read bought nothing.
  rm -rf "$lockwt/target/verify-run-$live" "$lockmain/target"
  printf 'a file, not a directory\n' >"$lockmain/target"
  rc=0
  "$lockwt/scripts/gate-cleanup.sh" --claim --owner "$live" >"$out" 2>"$err" || rc=$?
  check "${name}/lockroot/fallback_exit" 0 "$rc"
  check "${name}/lockroot/fallback_path" "$lockwt/target/verify-run-$live" "$(cat "$out")"
  check "${name}/lockroot/fallback_one_line" 1 "$(wc -l <"$err" | tr -d '[:space:]')"
  has "$err" "cannot create $lockmain/target;" "${name}/lockroot/fallback_sentence"
  has "$err" "the lock is $lockwt/target/gate-cleanup.lock instead" "${name}/lockroot/fallback_lock_line"
  check "${name}/lockroot/fallback_lock" yes "$([ -e "$lockwt/target/gate-cleanup.lock" ] && echo yes || echo no)"
  rc=0
  "$lockwt/scripts/gate-cleanup.sh" --dry-run >"$out" 2>"$err" || rc=$?
  check "${name}/lockroot/fallback_dry_exit" 0 "$rc"
  has "$err" "live run verify-run-$live" "${name}/lockroot/fallback_live"

  # 18c. A root the caller **named** gets none of this: `--worktree` on a root whose `target/` cannot be created is the
  # refusal it always was, which is what keeps arm 7's lock where that arm put it.
  mkdir -p "$locknamed"
  printf 'a file, not a directory\n' >"$locknamed/target"
  rc=0
  "$lockwt/scripts/gate-cleanup.sh" --worktree "$locknamed" --claim --owner "$live" >"$out" 2>"$err" || rc=$?
  check "${name}/lockroot/named_exit" 2 "$rc"
  check "${name}/lockroot/named_stdout" "" "$(cat "$out")"
  has "$err" "could not create $locknamed/target" "${name}/lockroot/named_sentence"
  rm -rf "$lockmain" "$lockwt" "$locknamed"

  for pid in ${fakes[@]+"${fakes[@]}"}; do
    kill "$pid" 2>/dev/null || true
  done
  rm -rf "$root"
  # The last line is this case's own verdict, and it counts what it did not measure: `run_phase` prints `ok cleanup`
  # for an exit 0, so a root run that measured two assertions fewer must not look like the same green as a full one.
  if [ "$withheld" -gt 0 ]; then
    printf 'ok %s: %d assertions run, %d withheld: euid 0\n' "$name" "$((assertions - before))" "$withheld"
  else
    printf 'ok %s: %d assertions run, nothing withheld\n' "$name" "$((assertions - before))"
  fi
}

phase_controller() {
  printf '== controller ==\n'
  case "$(uname -m)" in
    x86_64) host_target=x86_64-unknown-linux-musl ;;
    *) fail "controller/artifact" "no shipped artifact for $(uname -m): this build makes x86_64-unknown-linux-musl only (AGENTS.md)" ;;
  esac
  # The shipped musl artifact, not target/debug: it is the thing that ships, and the one
  # scripts/check-static.sh has already proved. A debug binary would embed whatever web/dist
  # existed when cargo last ran.
  artifact="$repo_root/dist/$host_target/holosmith"
  [ -x "$artifact" ] ||
    fail "controller/artifact" "missing dist/$host_target/holosmith: run scripts/build.sh"
  for role_bin in holosmith-controller holosmith-broker holosmith-updater; do
    [ -x "${artifact%/*}/$role_bin" ] ||
      fail "controller/artifact" "missing dist/$host_target/$role_bin: run scripts/build.sh"
  done

  # What the artifact says about itself, before it serves: the health payload's version and the
  # schema version the banner must report both come from here.
  local json
  json="$("$artifact" version --json)" ||
    fail "controller/version" "$artifact version --json failed"
  version="$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' <<<"$json")"
  schema_version="$(sed -n 's/.*"schema_version":\([0-9][0-9]*\).*/\1/p' <<<"$json")"
  if [ -z "$version" ] || [ -z "$schema_version" ]; then
    fail "controller/version" "cannot read version and schema_version from: $json"
  fi

  # The owner the bad_owner case needs, the cap the create cases need, the backend: `stub` from the
  # *file*, so `--backend` is not what makes this boot work (the acceptance is both spellings;
  # `tests/serve_cli.rs` covers the flag). And the idle stop at its shortest bound, which is one
  # minute: `idle_stop_min` is whole minutes on purpose, so `case_idle_stop` costs that minute rather
  # than a knob that would be a second spelling of the policy (ADR-0025).
  printf 'owner = "%s"\nmax_live_sessions = 1\nbackend = "stub"\nidle_stop_min = 1\nmin_free_gb = 1\n' "$owner" \
    >"$WORK/config.toml"

  start_controller
  local case_fn case_out skipped=0
  # The cases this run dispatches, in `controller_cases` order rather than in the order the flags were typed: a later case
  # reads what an earlier one left — a session, a worktree, a row — so a selection naming two of them replays the
  # sequence they were written to run in, and a case selected on its own measures only what it can set up itself.
  local -a running=()
  if [ -z "$selection" ] || [ -n "$selected_phase" ]; then
    # Every phase, or `--phase controller`: in both, this phase is all of its cases.
    running=("${controller_cases[@]}")
  else
    for case_fn in "${controller_cases[@]}"; do
      if selected_case "$case_fn"; then
        running+=("$case_fn")
      fi
    done
  fi
  for case_fn in "${running[@]}"; do
    ensure_test_image
    # A case's own standard output is captured so the loop can tell a case that measured something from one
    # that printed SKIP and returned. An `ok` for a case that skipped would log a pass for a check that never
    # ran, which is the one shape this gate may not have; nothing is swallowed, the lines are
    # printed below in order whatever they are.
    #
    # **The exit status is the verdict's third source, beside `FAIL` and `SKIP`.** A case that returned non-zero
    # without printing either of the other two would otherwise log an `ok` over a check that measured nothing,
    # which is what a case whose write or read died does before it reaches its first assertion.
    #
    # It is a `|| fail` on this line and not an `ERR` trap, and the reason is the whole shape of this phase:
    # `run_phase` calls `phase_controller` in a `||` list, and bash switches errexit off for the *entire body* of a
    # function invoked that way — measured, not assumed: a bare `false` between two `printf`s in a case of this
    # phase runs on to the next statement. An `ERR` trap is suppressed by the same rule, so it would fire on
    # nothing. A case's ordinary failing command is therefore already swallowed here and always was; the status
    # this line reads is the one a case *returns*, which is what a run that aborted early returns.
    case_out="$WORK/case.out"
    "$case_fn" >"$case_out" || fail "${case_fn}/status" "$case_fn exited non-zero without a FAIL or SKIP line"
    cat "$case_out"
    cases_run=$((cases_run + 1))
    if grep -q '^SKIP' "$case_out"; then
      skipped=$((skipped + 1))
    else
      # One line per case that measured something, so a green run names what it proved.
      printf 'ok %s\n' "$case_fn"
    fi
  done
  if [ "$skipped" -gt 0 ]; then
    printf 'SKIP %d of %d cases measured nothing: their `ok` line is withheld, and the SKIP lines above say why\n' \
      "$skipped" "${#running[@]}"
  fi
  # After every case, so the sweep covers all of them and any case a later story appends. A selected run's sweep still
  # covers every answer the cases it ran saved; there are fewer of them, which is what the case below prints.
  case_no_cors_header
  stop_controller
  printf 'ok controller: %d cases + the CORS sweep against dist/%s/holosmith-controller, stopped on SIGTERM with exit 0\n' \
    "${#running[@]}" "$host_target"
}

command -v cargo >/dev/null 2>&1 ||
  fail "cargo/path" "cargo is not on PATH: . ~/.pi/toolchains/env.sh first (AGENTS.md)"

# The image's vendored sets, after the toolchain and before any phase. After it, because a session whose image carries
# no toolchain answers that sentence first and the two name the same rebuild. Before the phases, because a candidate
# whose `Cargo.lock` or `web/package-lock.json` the image does not vendor fails every one of the later ones with a `no
# matching package named` line over `location searched: directory source /opt/cargo-vendor` — a sentence about a
# directory source for a fact about the image — and because this gate is what a promotion's acknowledgement is, so the
# wrong diagnosis is exactly what it may not hand back. The check's own endings are 0 and 3, and the status reaches the
# caller unchanged, so nothing here can invent a 2 (this invocation was wrong) or a 1 (the tree is not proven). It
# prints its own sentence, and nothing here repeats it.
crate_set_rc=0
"$repo_root/scripts/check-crate-set.sh" || crate_set_rc=$?
if [ "$crate_set_rc" -ne 0 ]; then
  exit "$crate_set_rc"
fi

# ---- the phases this run reaches ---------------------------------------------------------------------------------
#
# A run is every phase, unless the caller selected: `--case` and `--phase` make a smaller run (ADR-0173), and a phase
# that selection does not reach says why in one line instead of leaving a gap between two `== ` marks. The shape is
# `--no-build`'s, which already prints `SKIP build and embed:` rather than a mark, so a partial run's log names what it
# did not run and its last line can count what it did.
#
# Two rules, one per kind of selection:
#
# * a **case**-shaped selection reaches the phases its cases belong to, plus the two artifact phases when one of them is
#   a controller case — those cases are facts about the artifact, so they are worthless against one this tree did not build;
# * a **phase**-shaped selection reaches the phase it names and what that phase needs first: `test` asserts the app the
#   `web` phase built, and `controller` is facts about the artifact the two artifact phases write.
#
# `fmt` and `clippy` are reached by neither: they are tree-wide, and a case re-run because it failed is not a fact about
# the tree's formatting. A caller who wants them alone says `--phase fmt`.
reaches() {
  local phase="$1"
  # No selection is the gate: every phase, exactly as before selection existed.
  [ -n "$selection" ] || return 0
  if [ -n "$selected_phase" ]; then
    case "$phase" in
      "$selected_phase") return 0 ;;
      web) [ "$selected_phase" = test ] && return 0 ;;
      build | embed) [ "$selected_phase" = controller ] && return 0 ;;
    esac
    return 1
  fi
  case "$phase" in
    quick) selected_case case_gate_quick ;;
    summary) selected_case case_gate_summary ;;
    cleanup) selected_case case_gate_cleanup ;;
    selection) selected_case case_gate_selection ;;
    build | embed | controller) selected_controller_case ;;
    *) return 1 ;;
  esac
}

# selected_case <case>: whether a case-shaped selection named it.
selected_case() {
  local asked
  for asked in ${selected_cases[@]+"${selected_cases[@]}"}; do
    if [ "$asked" = "$1" ]; then
      return 0
    fi
  done
  return 1
}

# selected_controller_case: whether a case-shaped selection names any case of the serve phase, which is what decides whether
# the two artifact phases run.
selected_controller_case() {
  local name
  for name in "${controller_cases[@]}"; do
    if selected_case "$name"; then
      return 0
    fi
  done
  return 1
}

# The one clause every phase the selection did not reach prints. `<selection>` is the caller's own words, so the log's
# `SKIP` lines and the sentence above the last line name the same thing — and a replay copies it.
selection_skip=""
if [ -n "$selected_phase" ]; then
  selection_skip="$selection names one phase and what that phase needs first, so this phase did not run"
elif [ -n "$selection" ]; then
  selection_skip="$selection names cases and not this phase, so this phase did not run"
fi

# skip_selected <phase>: the line a phase prints when the selection did not reach it, in the shape `--no-build` uses.
skip_selected() {
  skip_phase 'SKIP %s: %s\n' "$1" "$selection_skip"
}

# phase_or_skip <phase> <command...>: the phase when the selection reaches it, and its `SKIP` line when it does not.
phase_or_skip() {
  local phase="$1"
  shift
  if reaches "$phase"; then
    run_phase "$phase" "$@"
  else
    skip_selected "$phase"
  fi
}

# run_case_phase <phase> <case>: a phase that is one case, counted into the run's own case count — a selected run's
# `<k>` is the cases it dispatched, and a phase that is one case dispatched one.
run_case_phase() {
  local phase="$1"
  shift
  run_phase "$phase" "$@"
  cases_run=$((cases_run + 1))
}

# The cases this gate has, from `listed_cases` rather than from arithmetic on the two lists: the lines `--list` prints are
# the ones `<m>` counts, so a case added to either list is counted by both without anything here changing.
cases_total="$(listed_cases | wc -l | tr -d '[:space:]')"
cases_run=0

phase_or_skip fmt "${GATE_FMT[@]}"
phase_or_skip clippy "${GATE_CLIPPY[@]}"
# The app the `test` phase asserts must be one **this run** built. `gate_web_present` is a presence test over a
# git-ignored directory: `web/dist` is the artifact of whatever last wrote it — a previous run's `build` phase, or a
# checkout someone promoted from — so a run that asked only "is there an app?" asserted one from before the change under
# test, and because this phase is ahead of `build` every change under `web/` was refused until something rebuilt
# `web/dist` by hand. The `web` phase is that rebuild, so the arm below holds by construction rather than by the
# caller's last build. What it adds to a run is one `scripts/build-web.sh` — a stamp-guarded `npm ci`, `npm test`, then
# Vite — and moving the rewrite of `web/dist` the `build` phase already did earlier in the same run; it adds no
# recompile, because `build.rs` reruns on that directory's mtime and the `build` phase rewrote it either way.
#
# The `HOLOSMITH_REQUIRE_WEB=1` arm is what makes `web.rs`'s embedded-app assertions bite rather than pass vacuously —
# a placeholder build is legal (ADR-0007), so the tests cannot assert a real app unless a build says one exists
# (`case_pwa` is the measurement that matters, but a test that cannot fail is worse than no test — the gate rule).
#
# It is **scoped to this invocation** rather than exported: `scripts/check-embed.sh`'s second case builds with
# `web/dist` removed and *requires* the placeholder, so an exported variable would fail the `embed` phase. The gate
# found that, which is the reason this comment exists.
#
# A tree with no `web/dist` keeps the arm unset and prints the SKIP instead: it serves a placeholder on purpose, and the
# `build` phase below is what produces the app `embed` and `serve` then measure. `--no-build` does not run this phase:
# it promises the artifact is already in `dist/`, and the serve phase compares that artifact against the `web/dist` it
# was built from, so rebuilding the app here would make the comparison red about the artifact and not about the tree.
#
# Nothing asserts this script's own phase order — `case_gate_quick` asserts the worker gate's — so `ok web:` above
# `== test ==` in this run's log is what shows this half.
if [ "$build" -eq 0 ]; then
  skip_phase 'SKIP web: --no-build keeps the artifact in dist/, and the app its controller phase compares is the web/dist that artifact was built from, so this phase does not move it\n'
elif ! reaches web; then
  skip_selected web
elif gate_web_present; then
  run_phase web "${GATE_WEB[@]}"
else
  skip_phase 'SKIP web: no web/dist/index.html, so there is no app to rebuild (a tree without one serves a placeholder on purpose)\n'
fi
if ! reaches test; then
  skip_selected test
elif gate_web_present; then
  HOLOSMITH_REQUIRE_WEB=1 run_phase test cargo test
else
  run_phase test cargo test
fi
# the expand/contract rule in one named command. The destructive side is refused where a migration is
# written (`schema::contract_violations`, which `cargo test` already runs); this is the other half — the previous
# release's schema checked against this build's — given a phase of its own so a migration author sees the rule
# named in the output instead of buried in a test list (ADR-0047).
# The worker gate is asserted here, next to the other source-level phases and before the artifact ones: it runs
# cargo, not the artifact, and it is cheap enough (one named binary) that a broken script fails the run in
# seconds rather than after the musl build.
if reaches quick; then
  run_case_phase quick case_gate_quick
else
  skip_selected quick
fi
# The run's own last line, next to that contract and for the same reason: it is what a reader takes a verdict from, and
# every shape is asserted here in milliseconds, with neither a daemon nor cargo involved. Its place among the phases is
# only its cost — the line itself is printed last, by `gate_summary` at the end of this script.
if reaches summary; then
  run_case_phase summary case_gate_summary
else
  skip_selected summary
fi
# The cleanup script's own contract, next to the worker gate's: it is a script the gate calls before its first phase, so a
# broken one fails here in seconds rather than as a mystery on the next run's boot.
if reaches cleanup; then
  run_case_phase cleanup case_gate_cleanup
else
  skip_selected cleanup
fi
# The selection itself, next to those three and for the same reason: `--list`, the refusal that names what `--case`
# accepts, and the two lines a selected run ends with are all facts a reader acts on before anything is built. A run
# that cannot say what it selected is a smaller answer nobody can read, which is the one shape this phase may not let
# through.
if reaches selection; then
  run_case_phase selection case_gate_selection
else
  skip_selected selection
fi
if [ "$build" -eq 1 ]; then
  # scripts/build.sh runs scripts/build-web.sh first and scripts/check-static.sh last, so this
  # calls it once rather than running npm twice.
  phase_or_skip build scripts/build.sh
  phase_or_skip embed scripts/check-embed.sh
else
  skip_phase 'SKIP build and embed: --no-build (the artifact must be in dist/ already)\n'
fi
if reaches controller; then
  phase_controller
else
  skip_selected controller
fi

# A case-shaped selection that dispatched no case measured nothing, and `verify: <n> assertions over 0 of <m> cases, ok`
# is the one shape this gate may not print: an `ok` over a run that ran nothing. The selection has been checked against
# `--list` by now, so this is the belt to that braces — a case the lists carry and the phase sequence no longer dispatches
# is exactly the mismatch no other arm can see. It keys on `--case` having been given and not on the count alone, because
# a **phase**-shaped selection counts zero by design: `--phase test` runs the suite and dispatches no case, and `--phase
# fmt` dispatches none either, so a guard reading `cases_run` alone would refuse the two cheapest replays there are.
if [ "${#selected_cases[@]}" -gt 0 ] && [ "$cases_run" -eq 0 ]; then
  fail "selection/no-cases" "$selection dispatched no case, so this run measured nothing: the lists and the phase sequence disagree about what this gate has"
fi

# The run's last line, in the three shapes `scripts/gates.sh` spells (ADR-0171, ADR-0173), and the sentence above it when
# the run was selected.
#
# The mode is read **once**, from `HS_SESSION_ID` plus whether a working daemon answers (`gate_daemon_free_session`,
# ADR-0200): the product writes the variable into the session's container (`container::SESSION_ID_ENV`, pushed by
# `SessionContainer::run_args`; `holosmith image run` deliberately carries none, so a project's own CI keeps the full
# shape), it is the same signal `prompts/orchestrate.md` tells a session from a host by (ADR-0156 D1), and a Sysbox
# session's `session-init` starts an inner daemon on the socket the CLI reaches. So a session whose daemon answers runs
# the daemon cases and ends with the full-gate line; only a session with no answering daemon is the daemon-free mode,
# and a host keeps its line byte for byte whatever its daemon answers. A flag or a second variable would be a second
# spelling of the fact.
#
# The count is the lines `skip` wrote — this gate's own cases' skips — read from the file it appends to rather than from a
# variable, because an append survives a `$( )`, a pipeline and a backgrounded case where an increment does not (see
# `skip`'s comment). A phase's own skip (`--no-build`, no `web/dist`) prints through `skip_phase` and is not counted,
# because a phase is not a case. The count is deliberately not every `SKIP` line above: `cargo test`'s daemon-shaped
# binaries, `scripts/build.sh` and `phase_controller`'s own tally print lines of their own, and this run keeps no log of its
# output to count them from — so the sentence names whose checks its number counts (ADR-0171 D2).
#
# The exit status stays 0 in every shape: a `SKIP` measures nothing and is never a red gate, so a session's run is a
# smaller proof and not a failed one, and a selected run is the same — it is a smaller proof whose line says so.
#
# A selected run's sentence goes **above** that line rather than into it, and `gate_not_run` spells it: the last line is
# what a reader and a poller take the verdict from, and it has to stay one counting line. `<m>` is every case this gate
# has and `<k>` the cases this run dispatched, both of them counts rather than anything written down here.
in_session=0
if gate_daemon_free_session; then
  in_session=1
fi
checks_not_measured=0
if [ -s "$skip_log" ]; then
  checks_not_measured="$(wc -l <"$skip_log" | tr -d '[:space:]')"
fi
if [ -n "$selection" ]; then
  gate_not_run "$selection" "$cases_run" "$cases_total"
fi
gate_summary "$assertions" "$checks_not_measured" "$in_session" "$selection" "$cases_run" "$cases_total"
