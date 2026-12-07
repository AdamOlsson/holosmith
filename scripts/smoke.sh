#!/usr/bin/env bash
# The candidate's own proof against the real daemon: a promotion's go/no-go.
#
# Usage: scripts/smoke.sh --binary PATH --root DIR [--config PATH]
#
#   --binary PATH   the file a promotion is about to make live. Required: a script is not a candidate, so there is
#                   nothing to default to — the file named here is read, hashed, checked for this machine and both
#                   started as `serve` and put in the smoke image, so it can never be a binary the run did not measure
#   --root DIR      the run's scratch space: its config, data root, projects root, admin directory and build context
#                   live under it. Required, and it has to be a path the daemon can see, because the data root and the
#                   session's worktree are container mount sources. A directory a previous smoke run wrote is removed
#                   and a directory with something else in it is refused, never deleted
#   --config PATH   the machine's config, read for one fact: `docker_host`. Nothing else from it reaches this run —
#                   the smoke config below is the run's own, and it is written before the daemon is asked anything
#
# The run, in the order `main` takes it — the eight numbered sections below, one per step, and then two endings:
#
#   1. the binary: read, SHA-256'd, and checked as this machine's static build (`e_machine`, `ET_EXEC`, no `PT_INTERP`)
#   2. `git`: the one-commit project the session is created in, because a create refuses a directory that is not a plain
#      checkout — a missing `git` is a machine that cannot judge a release, not a candidate that failed
#   3. the root and its project: this run's scratch tree, and the repository the session is created against
#   4. the config: written **before the daemon is asked anything**, so a refusal leaves an operator a file to read
#   5. the daemon: one question, answered before anything is built or started
#   6. the image: built from a context on stdin — the candidate's bytes and the recipe `smoke_recipe` prints — and
#      labelled with the SHA-256 of both, so the same candidate and the same recipe are not built twice
#   7. the candidate: started as `serve` with that config
#   8. the steps against it: its banner, `/api/health`, one session, that session's `session.log` and its delete
#
# Then the two endings: the cleanup — `SIGTERM`, the proxies the candidate started, whatever the delete did not take,
# and the root, removed on a pass and kept on a failure or on request — and the verdict, as the exit code.
#
# A step prints a `smoke: <step>:` line as its evidence lands (`smoke: root:` and `smoke: config:` are the config step's
# two, and the session step prints four), and the outcome is the run's last line.
#
# **The exit code is the contract**, because `scripts/deploy.sh`'s smoke phase branches on it:
#
#   0  the candidate passed: it served a session whose container ran the helper with pi on the terminal it owns,
#      recorded the terminal's bytes in `session.log`, classified the exit as `pi_exit`, deleted the session, and left
#      no container, no network and no proxy behind
#   1  a measurement failed — including the smoke image's build, which is this run's own recipe and so a failed
#      measurement rather than a missing prerequisite
#   2  this run could not happen here: no daemon, no `git`, a `--binary` that is missing, not executable, not an ELF
#      for this machine, or that cannot report its version. Decided **before** anything is attempted, so an operator
#      can tell "this machine cannot judge a release" from "this release failed"
#
# The outcome is the run's last line, and the two non-pass forms carry the sentence an operator reads:
#
#   smoke: ok
#   smoke: failed: <sentence>
#   smoke: cannot run: <sentence>
#
# **The claim is the launch, and it is smaller than a turn.** A session's agent is pi on a terminal, so the facts a
# promotion can check without a channel are the launch, the terminal's bytes and the exit: `session.log` must carry the
# launch line and then what pi drew, and the row must end `stopped` with `pi_exit`. `judge` is that rule, as a pure
# function of a log and a row, so `scripts/verify.sh` can run its three arms over synthetic logs with no daemon.
#
# **The candidate is the `pi` too.** The smoke image is built from the candidate's own bytes, and its
# `/usr/local/bin/pi` is a two-line wrapper onto `holosmith container fake-pi --terminal`, so the launch, the helper's
# mount, the readiness by first bytes and the version check are the *shipped* ones.
#
# **What it deliberately does not do.** No provider call is made, so the key proxy is started and joined and never
# exercised. Nothing on the machine is named without the `smoke_` prefix, and the run removes what it made.
#
# `scripts/deploy.sh`'s `elf_machine` reads the same ELF header for the same reason — the machine that deploys may have
# no `readelf` — and the two readings must not disagree: this one also asks `e_type` and the interpreter segment,
# which a static release artifact must not have.
#
# The recipe and the judgement are functions above the run so this file can be sourced: `scripts/verify.sh` sources it
# and calls `judge`, and reads `smoke_recipe` to compare its `FROM` with the base image's.

set -u

# The prefix this run puts in front of **every** name it owns.
PREFIX=smoke_

# The label that says which candidate and which recipe an image was built from: one label rather than two, because a
# promotion asks one question — "is this image the one for *this* binary and *this* recipe".
LABEL_RECIPE=org.holosmith.smoke-recipe-sha256

# The image's tag prefix; the version the candidate reports completes it.
IMAGE_REPO=holosmith-smoke

# The line the fake pi draws on its terminal, spelled once for the binary and for this script: the Rust constant is
# `fake_pi::TERMINAL_LINE`, and `tests/fake_pi.rs` fails if the two disagree.
TERMINAL_LINE='holosmith smoke: the fake pi drew this on its terminal'

# The reason a session whose agent exited cleanly carries, and the file its terminal's bytes are kept in:
# `exit::PI_EXIT` and `exit::LOG_FILE`, held equal to this script's spellings by the same test.
PI_EXIT=pi_exit
LOG_FILE=session.log

# The first line of every smoke config, and how a directory is recognised as one this run wrote.
#
# `--root` is a directory this run **removes** (it is scratch, and a second run must not inherit a first one's
# database), so deleting an operator-supplied path on a guess is not acceptable: the guess is this line, and a
# directory is the run's only when the config in it begins with it. Anything else is refused by name.
CONFIG_MARKER='# holosmith smoke: written by scripts/smoke.sh; removed when the run passes'

# How long the candidate may take to print its banner and answer `/api/health`.
START_TIMEOUT=60
# How long one created session may take to reach its agent's end.
IDLE_TIMEOUT=120
# How long the fake's agent may take to exit: it draws one line and quits, so this is a wedged candidate's bound.
EXIT_TIMEOUT=120
# How long a delete may take to answer 404.
DELETE_TIMEOUT=120
# How long the image build may take before it is a failed measurement.
IMAGE_TIMEOUT=900
# How long one daemon question or one HTTP read may take on this path.
BOUND=30
# The lines of the candidate's own log printed under a failure's sentence.
TAIL_LINES=20
# The project the smoke session is created in, under the run's own projects root.
PROJECT=smoke

# ---- the smoke image's recipe ---------------------------------------------------------------------
#
# Printed by a function rather than shipped as a second file: `scripts/deploy.sh --ssh` carries five files to a machine
# with no checkout, and a recipe beside this script would be a sixth. The `FROM` is the base recipe's own digest-pinned
# line — `crates/holosmith/images/base.Dockerfile`'s last `FROM` — and `scripts/verify.sh`'s smoke case compares the two,
# because two pinned files drift and an image built from a base nobody pinned is the defect nothing else would notice.
#
# Nothing is installed on it: the fake needs no git, no CA bundle and no openssl. Node stays because the base has it and
# because a boot's network self-test runs its probe as `node -e` inside the config's `base_image` — which, in this run,
# is this image.
smoke_recipe() {
  cat <<'DOCKERFILE'
# holosmith: the smoke image, written into the build context by scripts/smoke.sh
#
# A session's smoke container runs **the candidate** as its agent: `/usr/local/bin/pi` is a two-line wrapper onto
# `holosmith container fake-pi`, so the launch, the terminal, the exit classification and the version check a
# promotion exercises are the shipped ones. The wrapper passes `--terminal`, which asks the fake to behave as a
# program on the terminal the helper owns — the flag is the caller's because a program whose behaviour depended on
# whether its output was piped would be a session that behaves differently under a promotion than under a test.
FROM node:24-bookworm-slim@sha256:01d566e8d94d8c619591d78652babfccd3c6992a3dffa9ed5ab39e11cf6c70e9

# The candidate, byte for byte the file the run measured and labelled.
COPY holosmith /usr/local/bin/holosmith

# `pi` is the candidate. The wrapper passes pi's own arguments through — `--approve` and the row's
# `--model`/`--thinking` are the launch's, and `container fake-pi` accepts and ignores them — and `--version` is the
# one it answers. A symlink would not do: an argv[0] of `pi` reaches this binary's own parser, not its `container`
# subcommand.
RUN printf '#!/bin/sh\nexec /usr/local/bin/holosmith container fake-pi --terminal "$@"\n' > /usr/local/bin/pi \
 && chmod 0755 /usr/local/bin/pi

# The session's files belong to the invoking user: the base's `node` is uid 1000, which is what this repository's
# machines and every Docker test already assume.
USER node
DOCKERFILE
}

# ---- the judgement --------------------------------------------------------------------------------
#
# The three facts the acceptance names, as a pure function of a session's log and row: the log's first line is the
# launch line and names the helper with its protocol and pi after the `--`; what follows it holds the fake's own
# drawing, escape sequence and all; and the row ended `stopped` with `pi_exit`.
#
# On stdout: one line naming the bytes drawn, on a pass; the sentence naming what is missing, on a failure. The status
# says which. Every arm is run over a synthetic log by `scripts/verify.sh` — the pass, a status that is not `stopped`, a
# reason that is not `pi_exit`, no launch line, a launch line naming neither the helper nor pi, and a log that drew
# nothing — which is what keeps "a failed promotion" measurable without a daemon and gives each branch a reader.
judge() {
  local log="$1" status="$2" reason="$3" launch bytes
  if [ "$status" != stopped ]; then
    printf 'the session is %s — %s: a session whose agent exits cleanly ends `stopped`, and anything else is a launch or a terminal that did not work\n' \
      "$status" "$reason"
    return 1
  fi
  if [ "$reason" != "$PI_EXIT" ]; then
    printf 'the session reason is `%s` rather than `%s`: exit 0 without a stop of ours is the agent finishing, and a different reason is a session that was stopped or that failed\n' \
      "$reason" "$PI_EXIT"
    return 1
  fi
  launch="$(head -n 1 -- "$log" 2>/dev/null)"
  case "$launch" in
    'launched '*) ;;
    *)
      printf 'the session log does not begin with the launch line: %s\n' "$(tail -n 3 -- "$log" 2>/dev/null | tr '\n' ' ')"
      return 1
      ;;
  esac
  case "$launch" in
    *'pty --protocol'*) ;;
    *)
      printf 'the launch line does not name the terminal helper: %s\n' "$launch"
      return 1
      ;;
  esac
  case "$launch" in
    *'-- pi --approve'*) ;;
    *)
      printf 'the launch line does not name pi and its flags: %s\n' "$launch"
      return 1
      ;;
  esac
  if ! tail -n +2 -- "$log" 2>/dev/null | grep -qF -- "$TERMINAL_LINE"; then
    printf 'the terminal bytes are not in the session log: the fake draws `%s`, and a log without it is a launch whose stream never reached the server\n' \
      "$TERMINAL_LINE"
    return 1
  fi
  bytes="$(tail -n +2 -- "$log" 2>/dev/null | wc -c)"
  printf '%s bytes drawn after the launch line, and the row %s with %s\n' "$bytes" "$status" "$reason"
}

# ---- the run's own state --------------------------------------------------------------------------

binary=""
root=""
root_ready=0
config_file=""
config_path=""
log=""
image=""
preview_port=""
docker_cmd=()
daemon_ready=0
server_pid=""
session_id=""
origin=""
origin_host=""
listen_host=""
listen_port=""
answer_file=""
answer_status=""
answer_body=""
delete_status=""
ended_status=""
ended_reason=""
cleanup_sentence=""
ending=""
# Whether a run began. The trap is installed before the command line is read, so a usage refusal still ends with a
# sentence; a `--help` that leaves before a run has no verdict to print, and this is how the trap tells the two apart.
started=0

# ---- the two endings ------------------------------------------------------------------------------
#
# A failure is a measurement that failed (1) and a "could not run" is a machine that cannot judge (2). Both leave the
# sentence in `ending`, and the EXIT trap prints it **last**, after the cleanup lines — so a sentence is the final
# thing an operator reads and the deploy script can find it by its prefix. A failed measurement carries the
# candidate's own log above the sentence, because that log is where the reason is.
failed() {
  local sentence="$1"
  if [ -n "$log" ] && [ -s "$log" ]; then
    sentence="$sentence
--- $log (last $TAIL_LINES lines) ---
$(tail -n "$TAIL_LINES" -- "$log")"
  fi
  ending="failed: $sentence"
  exit 1
}

cannot_run() {
  ending="cannot run: $1"
  exit 2
}

# ---- one question of the bytes --------------------------------------------------------------------
#
# `is_sha256` and the ELF reading are `scripts/deploy.sh`'s own spellings, kept in step with it by hand because the copy
# that travels to a machine with no checkout is one file and a library would be a second. This reading asks one fact
# more than the deploy's `elf_machine`: an artifact a promotion makes live must be `ET_EXEC` and name no interpreter,
# because a static-PIE or a glibc build is a binary that would not run where this one does.
is_sha256() {
  case "$1" in
    '' | *[!0-9a-f]*) return 1 ;;
  esac
  [ "${#1}" -eq 64 ]
}

# elf_problem <path>: the first property of a release artifact that is not there, or nothing at all.
elf_problem() {
  local path="$1" numbers type machine want off size count index kind
  case "$(uname -m)" in
    x86_64 | amd64) want=62 ;;
    aarch64 | arm64) want=183 ;;
    *)
      printf 'this machine is %s, which is not one of the two release targets (x86_64, aarch64): a candidate for a smoke run has to run where it is started\n' \
        "$(uname -m)"
      return 0
      ;;
  esac
  numbers="$(head -c 20 -- "$path" 2>/dev/null | od -An -v -tu1 2>/dev/null)"
  # shellcheck disable=SC2086
  set -- $numbers
  if [ "$#" -ne 20 ] || [ "$1 $2 $3 $4" != "127 69 76 70" ]; then
    printf '%s is not an ELF binary for a machine this build names: a release is a static Linux binary for x86_64 or aarch64\n' "$path"
    return 0
  fi
  # `e_ident[EI_DATA]`: 1 is little-endian, which is what both architectures this build targets use.
  if [ "$6" != 1 ]; then
    printf '%s is an ELF binary with byte order %s, which this run cannot read: it is built for little-endian x86_64 and aarch64 only\n' \
      "$path" "$6"
    return 0
  fi
  # `e_type` is 2 for `ET_EXEC`; 3 is `ET_DYN`, which is what a static-PIE build is and what a release must not be.
  type=$(( ${17} + 256 * ${18} ))
  machine=$(( ${19} + 256 * ${20} ))
  case "$machine" in
    62 | 183) ;;
    *)
      printf '%s is built for ELF machine %s, which this build cannot name: a release is a static Linux binary for x86_64 or aarch64\n' \
        "$path" "$machine"
      return 0
      ;;
  esac
  if [ "$machine" != "$want" ]; then
    printf '%s is an artifact for ELF machine %s, and this machine is %s: the toolchain that produced it did not build the target this run can start\n' \
      "$path" "$machine" "$(uname -m)"
    return 0
  fi
  if [ "$type" != 2 ]; then
    printf '%s is not an executable (ELF type %s, and 2 is what a static build is): a static-PIE artifact is what an exported RUSTFLAGS produces\n' \
      "$path" "$type"
    return 0
  fi
  # `PT_INTERP` is 3. `e_phoff` is at 32, `e_phentsize` at 54 and `e_phnum` at 56 in the 64-bit header, and every entry
  # starts with its 4-byte `p_type`. Read with `od` rather than `readelf`, for the deploy's reason: a machine that is
  # about to run this binary need not have a readelf on it.
  off="$(od -An -v -tu8 -j 32 -N 8 -- "$path" 2>/dev/null | tr -d ' ')"
  size="$(od -An -v -tu2 -j 54 -N 2 -- "$path" 2>/dev/null | tr -d ' ')"
  count="$(od -An -v -tu2 -j 56 -N 2 -- "$path" 2>/dev/null | tr -d ' ')"
  case "$off$size$count" in
    '' | *[!0-9]*) return 0 ;;
  esac
  if [ "$size" -lt 4 ]; then
    return 0
  fi
  index=0
  while [ "$index" -lt "$count" ]; do
    kind="$(od -An -v -tu4 -j $(( off + index * size )) -N 4 -- "$path" 2>/dev/null | tr -d ' ')"
    if [ "$kind" = 3 ]; then
      printf '%s has a PT_INTERP segment, so it needs a dynamic loader: a release artifact is statically linked, and this one would not run on a machine without the loader it names\n' \
        "$path"
      return 0
    fi
    index=$((index + 1))
  done
}

# ---- the run --------------------------------------------------------------------------------------
main() {
  trap cleanup EXIT
  parse_args "$@"
  started=1
  step_binary
  step_git
  prepare_root
  write_config
  step_daemon
  step_image
  step_serve
  drive
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --binary)
        [ "$#" -ge 2 ] || usage_refusal "--binary needs a path"
        binary="$2"
        shift 2
        ;;
      --root)
        [ "$#" -ge 2 ] || usage_refusal "--root needs a directory"
        root="$2"
        shift 2
        ;;
      --config)
        [ "$#" -ge 2 ] || usage_refusal "--config needs a path"
        config_file="$2"
        shift 2
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        usage_refusal "unknown argument: $1"
        ;;
    esac
  done
  [ -n "$binary" ] || usage_refusal "--binary is required: it names the file a promotion is about to make live"
  [ -n "$root" ] || usage_refusal "--root is required: it names this run's scratch directory"
}

usage_refusal() {
  printf 'smoke.sh: %s\n' "$1" >&2
  usage >&2
  cannot_run "$1"
}

usage() {
  sed -n '2,/^$/{/^$/d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"
}

# 1. The binary: read, hashed, and checked as this machine's static build.
step_binary() {
  local digest problem version
  [ -f "$binary" ] ||
    cannot_run "the binary to test, $binary, could not be read: --binary names the file a promotion is about to make live, and an unreadable one cannot be tested"
  digest="$(sha256sum -- "$binary" 2>/dev/null | cut -d' ' -f1)"
  is_sha256 "$digest" ||
    cannot_run "the binary to test, $binary, could not be read: --binary names the file a promotion is about to make live, and an unreadable one cannot be tested"
  problem="$(elf_problem "$binary")"
  [ -z "$problem" ] ||
    cannot_run "$problem: the smoke run starts the candidate as \`serve\` on this machine and puts it in the smoke image, so it has to be this machine's build"
  [ -x "$binary" ] ||
    cannot_run "the binary to test, $binary, is not executable: \`serve\` is the mode a promotion makes live, so a file that cannot run is not a candidate"
  # The one thing the image's tag needs, and the candidate is the only thing that can answer it: the verb this script
  # replaced reported the version of the binary it was compiled into, and that binary *was* the candidate.
  version="$("$binary" version 2>/dev/null | sed -n 's/^version //p' | head -n 1)"
  [ -n "$version" ] ||
    cannot_run "the candidate $binary did not answer its version, so the smoke image it goes in has no name: a candidate is a file a promotion makes live, and the image is tagged with the version the file reports"
  image="$IMAGE_REPO:$version"
  printf 'smoke: binary: %s (sha256 %s)\n' "$binary" "${digest:0:12}"
}

# 2. `git`, for the one-commit project the session is created in. A missing `git` is a machine that cannot run the
# test, not a candidate that failed it.
step_git() {
  command -v git >/dev/null 2>&1 ||
    cannot_run "git was not found on this machine's PATH, so no project could be made for the session: a create refuses a directory that is not a plain checkout, and \`holosmith doctor --quick\` names the same missing program"
}

# 3. The root and its project: the scratch tree this run removes, and the one-commit repository its session is created
# against. Made before the daemon is asked, so a refusal later leaves an operator a tree to read.
prepare_root() {
  root="$(readlink -m -- "$root")" ||
    cannot_run "the smoke root could not be resolved: --root names a directory this run creates and removes, so it has to be a path"
  if [ -e "$root" ]; then
    if is_smoke_root "$root"; then
      rm -rf -- "$root" ||
        cannot_run "the smoke root $root is there and could not be removed: it is this run's scratch space, so a run that inherited it would start over somebody else's database"
    elif [ -n "$(ls -A -- "$root" 2>/dev/null)" ]; then
      cannot_run "$root is a directory with something in it and no smoke config, so nothing was removed: --root is this run's scratch space and it deletes it, so it only accepts a path that is new, empty, or a previous smoke run's — pass a fresh directory"
    fi
  fi
  mkdir -p -- "$root/data" "$root/projects" "$root/admin" "$root/image" ||
    cannot_run "the smoke directory $root could not be made: the data root is a container mount source, so it has to be a path the daemon can see"
  root_ready=1
  log="$root/serve.log"
  config_path="$root/holosmith.toml"
  answer_file="$root/answer.http"
  make_project
}

# Whether `root` is a root a previous smoke run wrote, by the marker line of its config. The prefix rather than the
# whole line, so a root a release whose marker named the old verb wrote is still recognised as this run's scratch.
is_smoke_root() {
  local first
  first="$(head -n 1 -- "$1/holosmith.toml" 2>/dev/null)"
  case "$first" in
    '# holosmith smoke: written by '*) return 0 ;;
  esac
  return 1
}

make_project() {
  local project="$root/projects/$PROJECT"
  mkdir -p -- "$project" ||
    cannot_run "the smoke project's directory $project could not be made"
  printf "the holosmith smoke run's project\n" >"$project/README.md" ||
    cannot_run "the smoke project's file could not be written"
  if ! (
    cd -- "$project" || exit 1
    git init --quiet &&
      git add README.md &&
      git -c 'user.name=holosmith smoke' -c 'user.email=smoke@holosmith.invalid' \
        commit --quiet -m "the smoke run's base commit"
  ) >/dev/null 2>&1; then
    cannot_run "the smoke project's one commit could not be made: a create refuses a project that is not a plain checkout, so this machine's git cannot make a session for this run"
  fi
}

# The preview listener needs a port of its own, because the config refuses the two listeners being the same address.
# A bind-and-drop is not available without a helper program, so this is a connect-and-drop: a port nothing answers on
# is taken, and losing the race costs the candidate a `warn` line rather than a failure.
free_port() {
  local port
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    port=$((RANDOM % 20000 + 20000))
    if ! (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
      printf '%s\n' "$port"
      return 0
    fi
  done
  return 1
}

# 4. The smoke config, as TOML: everything a run must own and nothing that could reach the machine's own state.
#
# `role = "server"` because a session needs the server half; `base_image` because the key is the machine's one session
# image name and this run names the image it just built; the disk floor and the per-session cap off because they
# measure a *machine's* limits and a full disk is not a verdict about a candidate; `idle_stop_min = 0` so the sweeper
# cannot take the session mid-turn; and `max_live_sessions = 1` so a second session is impossible rather than evicting
# the machine's own.
write_config() {
  local docker_host_value=""
  if [ -n "$config_file" ]; then
    [ -f "$config_file" ] ||
      cannot_run "the config named by --config, $config_file, is not there: it is read for one fact, \`docker_host\`, and a path that was named has to exist"
    docker_host_value="$(sed -n 's/^[[:space:]]*docker_host[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' -- "$config_file" | tail -n 1)"
  fi
  if [ -n "$docker_host_value" ]; then
    docker_cmd=(docker -H "$docker_host_value")
  else
    docker_cmd=(docker)
  fi
  preview_port="$(free_port)" ||
    cannot_run "no loopback port could be found for the preview listener: the run asks for one and a machine with none free cannot start a candidate"
  {
    printf '%s\n' "$CONFIG_MARKER"
    cat <<CONFIG
role = "server"
backend = "docker"
control_listen = "127.0.0.1:0"
preview_listen = "127.0.0.1:$preview_port"
control_origin = "http://127.0.0.1:8080"
preview_origin = "http://127.0.0.1:$preview_port"
data_root = "$root/data"
projects_root = "$root/projects"
base_image = "$image"
container_prefix = "$PREFIX"
network_prefix = "$PREFIX"
min_free_gb = 0
session_disk_soft_gb = 0
idle_stop_min = 0
max_live_sessions = 1
allowed_hosts = ["127.0.0.1"]
CONFIG
  } >"$config_path" ||
    cannot_run "the smoke config $config_path could not be written"
  printf 'smoke: root: %s\n' "$root"
  printf 'smoke: config: %s\n' "$config_path"
}

# 5. The daemon, asked after the config so the file is the record whatever happens next.
step_daemon() {
  local answer
  answer="$("${docker_cmd[@]}" version --format '{{.Server.Arch}}' 2>&1)" ||
    cannot_run "this machine's Docker daemon did not answer ($(printf '%s' "$answer" | head -n 1)), so nothing was started: a smoke run builds its own image and runs a session's container — start the daemon, or point \`docker_host\` at one"
  case "${answer//[[:space:]]/}" in
    '') cannot_run "this machine's Docker daemon answered nothing about itself, so nothing was started: a smoke run builds its own image and runs a session's container, and \`holosmith doctor --quick\` says which check fails" ;;
  esac
  daemon_ready=1
}

# 6. The image: built from a context holding the recipe and the candidate's own bytes, and skipped when the label says
# it is already this candidate and this recipe.
step_image() {
  local context="$root/image" wanted found answer status=0
  smoke_recipe >"$context/Dockerfile" ||
    cannot_run "the smoke recipe could not be written to $context/Dockerfile"
  cp -- "$binary" "$context/holosmith" ||
    cannot_run "the candidate could not be copied into the build context at $context/holosmith"
  chmod 0755 -- "$context/holosmith"
  tar -C "$context" -cf "$context/context.tar" Dockerfile holosmith ||
    cannot_run "the build context could not be packed: the daemon is handed an archive on stdin, and this machine's tar did not write one"
  wanted="$(cat -- "$context/Dockerfile" "$context/holosmith" | sha256sum | cut -d' ' -f1)"
  found="$("${docker_cmd[@]}" image inspect \
    --format "{{index .Config.Labels \"$LABEL_RECIPE\"}}" "$image" 2>/dev/null || true)"
  if [ "$found" = "$wanted" ]; then
    printf 'smoke: image: %s (already this candidate)\n' "$image"
    return 0
  fi
  answer="$(
    timeout "$IMAGE_TIMEOUT" "${docker_cmd[@]}" build \
      --label "$LABEL_RECIPE=$wanted" -t "$image" - <"$context/context.tar" 2>&1
  )" || status=$?
  if [ "$status" -eq 124 ]; then
    failed "the smoke image $image did not finish building within ${IMAGE_TIMEOUT}s and was killed: a cold image fetches the pinned base, so this is a machine that could not reach it rather than a recipe that is wrong"
  fi
  if [ "$status" -ne 0 ]; then
    failed "the smoke image $image could not be built: $(printf '%s\n' "$answer" | tail -n 3 | tr '\n' ' ')"
  fi
  printf 'smoke: image: %s (built)\n' "$image"
}

# 7. The candidate, as this machine's server, on a port the kernel gives it.
step_serve() {
  : >"$log" ||
    cannot_run "the candidate's log $log could not be created"
  "$binary" serve --config "$config_path" --port 0 --admin-dir "$root/admin" \
    >"$log" 2>&1 &
  server_pid=$!
}

# 8. The steps against the running candidate: banner, health, create, the terminal, delete.
drive() {
  read_banner
  printf 'smoke: server: pid %s on %s\n' "$server_pid" "$listen_host:$listen_port"
  wait_healthy
  create_session
  wait_ready
  local path detail
  wait_exit
  path="$root/data/sessions/$session_id/$LOG_FILE"
  [ -f "$path" ] ||
    failed "the session's log $path could not be read after the agent exited: the launch line and the terminal's bytes are what a candidate's session leaves behind"
  if detail="$(judge "$path" "$ended_status" "$ended_reason")"; then
    printf 'smoke: terminal: %s\n' "$detail"
  else
    failed "$detail"
  fi
  delete_session
  wait_gone
  printf 'smoke: delete: %s then 404\n' "$delete_status"
}

# The banner's two lines: the address the kernel gave the candidate and the origin it answers.
#
# `serve` prints both on stderr, which `step_serve` sends to the run's log. A parse of the log rather than a read of
# the process's output, because the log is also what a failure quotes.
read_banner() {
  local deadline=$((SECONDS + START_TIMEOUT)) listen="" control=""
  while [ "$SECONDS" -lt "$deadline" ]; do
    listen="$(sed -n 's/^control_listen //p' -- "$log" 2>/dev/null | tail -n 1)"
    control="$(sed -n 's/^control_origin //p' -- "$log" 2>/dev/null | tail -n 1)"
    if [ -n "$listen" ] && [ -n "$control" ]; then
      listen_host="${listen%:*}"
      listen_port="${listen#*:}"
      case "$listen_host" in
        0.0.0.0 | '' | '::') listen_host=127.0.0.1 ;;
      esac
      origin="$control"
      origin_host="${control#*://}"
      origin_host="${origin_host%%/*}"
      origin_host="${origin_host%%:*}"
      return 0
    fi
    if ! kill -0 "$server_pid" 2>/dev/null; then
      failed "the candidate exited before printing its banner (pid $server_pid is gone): a \`serve\` that cannot start is a candidate a promotion cannot make live"
    fi
    sleep 0.05
  done
  failed "the candidate did not print its banner within ${START_TIMEOUT}s: a \`serve\` that cannot start is a candidate a promotion cannot make live"
}

# One request to the candidate's control listener, over bash's own `/dev/tcp` rather than a program the machine has to
# have. The headers are the ones the product's client sends on this machine: `Host`, and the origin's text in `Origin`
# (the guard compares the string), plus `Content-Type` and `X-Holosmith-Client` on a request that changes something.
# `Connection: close` ends the read and `timeout` bounds it. Answers `answer_status` and `answer_body`.
http() {
  local method="$1" path="$2" body="${3-}" fd request
  request="$method $path HTTP/1.1"$'\r\n'
  request+="Host: $origin_host"$'\r\n'
  request+="Origin: $origin"$'\r\n'
  request+="Connection: close"$'\r\n'
  if [ "$method" != GET ]; then
    request+="Content-Type: application/json"$'\r\n'
    request+="X-Holosmith-Client: 1"$'\r\n'
  fi
  if [ "$method" = POST ]; then
    request+="Idempotency-Key: smoke"$'\r\n'
    request+="Content-Length: $(printf '%s' "$body" | wc -c)"$'\r\n'
  fi
  request+=$'\r\n'
  request+="$body"
  exec {fd}<>"/dev/tcp/$listen_host/$listen_port" 2>/dev/null || return 1
  if ! printf '%s' "$request" >&"$fd"; then
    exec {fd}<&-
    return 1
  fi
  if ! timeout "$BOUND" cat <&"$fd" >"$answer_file"; then
    exec {fd}<&-
    return 1
  fi
  exec {fd}<&-
  answer_status="$(head -n 1 -- "$answer_file" | awk '{print $2}')"
  answer_body="$(sed '1,/^\r$/d' -- "$answer_file")"
  case "$answer_status" in
    '' | *[!0-9]*) return 1 ;;
  esac
}

# One string field of a JSON object, which is what every answer these routes read carries. The bodies are one line and
# have no spaces, and `serde_json`'s `Option` fields are explicit nulls, so a field that is not a string answers
# nothing — which is what the caller's "no answer" arm is for.
json_field() {
  printf '%s' "$1" | sed -n "s/.*\"$2\":\"\([^\"]*\)\".*/\1/p" | tail -n 1
}

wait_healthy() {
  local deadline=$((SECONDS + START_TIMEOUT)) last="it did not answer"
  while [ "$SECONDS" -lt "$deadline" ]; do
    if http GET /api/health; then
      if [ "$answer_status" = 200 ]; then
        return 0
      fi
      last="it answered $answer_status: $answer_body"
    else
      last="it did not answer"
    fi
    if ! kill -0 "$server_pid" 2>/dev/null; then
      failed "the candidate exited before answering /api/health ($last)"
    fi
    sleep 0.1
  done
  failed "the candidate did not answer /api/health within ${START_TIMEOUT}s ($last)"
}

# The session. Model and thinking are the row's and the fake ignores them: what the create proves is that the worktree,
# the network, the container and pi's terminal really happened.
create_session() {
  local body
  body='{"project":"'$PROJECT'","model":"claude-sonnet-4.5","thinking":"high"}'
  if ! http POST /api/sessions "$body"; then
    failed "the create did not answer"
  fi
  if [ "$answer_status" -lt 200 ] || [ "$answer_status" -ge 300 ]; then
    failed "the create was refused with $answer_status: $(json_field "$answer_body" message)"
  fi
  session_id="$(json_field "$answer_body" id)"
  [ -n "$session_id" ] ||
    failed "the create answered no session id: $answer_body"
  printf 'smoke: session: %s (created)\n' "$session_id"
}

# Wait for a session to be provisioned: `idle` is the provisioner's own word for "the agent drew something". A session
# whose agent already exited is not a failure here — the fake draws one line and quits — and an `error` is, with its
# reason as the sentence.
wait_ready() {
  local deadline=$((SECONDS + IDLE_TIMEOUT)) seen="no answer" status reason
  while [ "$SECONDS" -lt "$deadline" ]; do
    if http GET "/api/sessions/$session_id"; then
      if [ "$answer_status" = 200 ]; then
        status="$(json_field "$answer_body" status)"
        case "$status" in
          idle | running | stopped) return 0 ;;
          error)
            reason="$(json_field "$answer_body" status_reason)"
            failed "the session never ran: it is error — ${reason:-no reason given}, and a launch that fails is not a candidate"
            ;;
        esac
        seen="$status"
      else
        seen="$answer_status: $answer_body"
      fi
    else
      seen="no answer"
    fi
    sleep 0.1
  done
  failed "the session did not reach idle within ${IDLE_TIMEOUT}s (it is $seen)"
}

# Wait for the agent to exit on its own, and leave the row's **status and reason** as they were read.
#
# The pair rather than the reason alone, and in globals rather than on stdout: `judge` must not be told what it is
# supposed to find, and a command substitution would run this in a subshell where the read is lost.
wait_exit() {
  local deadline=$((SECONDS + EXIT_TIMEOUT)) seen="no answer" status
  while [ "$SECONDS" -lt "$deadline" ]; do
    if http GET "/api/sessions/$session_id"; then
      if [ "$answer_status" = 200 ]; then
        status="$(json_field "$answer_body" status)"
        case "$status" in
          stopped)
            ended_status="$status"
            ended_reason="$(json_field "$answer_body" status_reason)"
            return 0
            ;;
          error)
            failed "the session's agent ended in error rather than cleanly: $(json_field "$answer_body" status_reason)"
            ;;
        esac
        seen="$status $(json_field "$answer_body" status_reason)"
      else
        seen="$answer_status: $answer_body"
      fi
    else
      seen="no answer"
    fi
    sleep 0.1
  done
  failed "the session did not end within ${EXIT_TIMEOUT}s (it is $seen): the fake draws one line and exits 0, so a session that is still there is one whose exit the server never classified"
}

delete_session() {
  if ! http DELETE "/api/sessions/$session_id"; then
    failed "the delete did not answer"
  fi
  if [ "$answer_status" -lt 200 ] || [ "$answer_status" -ge 300 ]; then
    failed "the delete was refused with $answer_status: $(json_field "$answer_body" message)"
  fi
  # The delete's own status, kept because `wait_gone` asks the same route again and its last answer is the 404.
  delete_status="$answer_status"
}

# Wait for the session's row to be gone, which is what a delete promises.
wait_gone() {
  local deadline=$((SECONDS + DELETE_TIMEOUT)) seen="no answer" status
  while [ "$SECONDS" -lt "$deadline" ]; do
    if http GET "/api/sessions/$session_id"; then
      if [ "$answer_status" = 404 ]; then
        return 0
      fi
      if [ "$answer_status" = 200 ]; then
        seen="$(json_field "$answer_body" status)"
      else
        seen="$answer_status: $answer_body"
      fi
    else
      seen="no answer"
    fi
    sleep 0.1
  done
  failed "the session was still there ${DELETE_TIMEOUT}s after the delete (it is $seen): the delete's task removes the row and its log in one transaction, so a row that stays is a delete that did not finish"
}

# ---- the ending -----------------------------------------------------------------------------------
#
# Cleanup runs on **every** ending, not only a passing one: a candidate left serving a root about to be removed, and
# four names left on a machine the next boot has to sweep, is the ending a promotion needs least. The order is the one
# the verb used: the candidate, the proxies it started, the session's names, the root. The sentence is printed **last**,
# after the cleanup lines, so it is the final thing an operator reads.
cleanup() {
  local status=$?
  trap - EXIT
  if [ -n "$server_pid" ]; then
    if ! stop_server && [ "$status" -eq 0 ]; then
      status=1
      ending="failed: $cleanup_sentence"
    fi
  fi
  if [ "$daemon_ready" = 1 ]; then
    if ! remove_proxies && [ "$status" -eq 0 ]; then
      status=1
      ending="failed: $cleanup_sentence"
    fi
    if [ -n "$session_id" ]; then
      if [ "$status" -eq 0 ]; then
        if ! session_gone; then
          status=1
          ending="failed: $cleanup_sentence"
        fi
      else
        session_removed || true
      fi
    fi
  fi
  if [ "$root_ready" = 1 ]; then
    if ! finish_root "$status" && [ "$status" -eq 0 ]; then
      status=1
      ending="failed: $cleanup_sentence"
    fi
  fi
  if [ -n "$ending" ]; then
    printf 'smoke: %s\n' "$ending" >&2
  elif [ "$started" = 1 ]; then
    printf 'smoke: ok\n'
  fi
  exit "$status"
}

# The line a failed cleanup step leaves: printed where it happens, and kept in `cleanup_sentence` so the run's own
# ending can repeat it when the run had otherwise passed. A step that worked prints its report line and leaves the
# variable empty.
#
# The steps run in **this** shell and not in a command substitution: `stop_server` waits on the candidate, and a wait in
# a subshell is a wait on somebody else's child.
cleanup_failed() {
  cleanup_sentence="$1"
  printf 'smoke: cleanup: %s\n' "$1"
}

# Stop the candidate: `SIGTERM` (its own orderly shutdown), then a bound, then `SIGKILL`. A `kill -KILL` is what a
# server never recovers from — it skips the teardown that leaves a clean machine for the next boot.
stop_server() {
  local waited=0 status=0
  cleanup_sentence=""
  if ! kill -0 "$server_pid" 2>/dev/null; then
    wait "$server_pid" 2>/dev/null || true
    return 0
  fi
  kill -TERM "$server_pid" 2>/dev/null || true
  while kill -0 "$server_pid" 2>/dev/null; do
    if [ "$waited" -ge 300 ]; then
      kill -KILL "$server_pid" 2>/dev/null || true
      wait "$server_pid" 2>/dev/null || true
      cleanup_failed "the candidate was still running 30s after SIGTERM and was killed: a server that does not stop is one a promotion cannot replace"
      return 1
    fi
    sleep 0.1
    waited=$((waited + 1))
  done
  wait "$server_pid" || status=$?
  if [ "$status" -ne 0 ]; then
    cleanup_failed "the candidate answered SIGTERM with status $status: \`serve\` exits 0 on a stop, and a non-zero code is a shutdown that failed"
    return 1
  fi
  return 0
}

# Remove the proxies this run started: they are detached with `--restart unless-stopped`, so nothing else would ever
# take them away.
remove_proxies() {
  local name left=""
  local names=("${PREFIX}hs_egress" "${PREFIX}hs_key" "${PREFIX}hs_mcp")
  cleanup_sentence=""
  for name in "${names[@]}"; do
    "${docker_cmd[@]}" rm -f -- "$name" >/dev/null 2>&1 || true
  done
  for name in "${names[@]}"; do
    if "${docker_cmd[@]}" container inspect -- "$name" >/dev/null 2>&1; then
      left="$left $name"
    fi
  done
  if [ -z "$left" ]; then
    printf 'smoke: proxies: %s, %s, %s removed\n' "${names[0]}" "${names[1]}" "${names[2]}"
    return 0
  fi
  cleanup_failed "the smoke run's own proxies could not be removed ($(printf '%s' "${left# }" | tr ' ' ',')): they are detached and restarting, so nothing else would ever take them away, and the next promotion would find their names in use"
  return 1
}

# The container and network a session's id names, in this run's prefix.
session_container() {
  printf '%ss_%s\n' "$PREFIX" "$1"
}

session_network() {
  printf '%sagents_%s\n' "$PREFIX" "$1"
}

# The session's container and network are gone — the delete's own promise, measured rather than assumed.
session_gone() {
  local container network deadline seen
  cleanup_sentence=""
  container="$(session_container "$session_id")"
  network="$(session_network "$session_id")"
  deadline=$((SECONDS + DELETE_TIMEOUT))
  while [ "$SECONDS" -lt "$deadline" ]; do
    if ! "${docker_cmd[@]}" container inspect -- "$container" >/dev/null 2>&1 &&
      ! "${docker_cmd[@]}" network inspect -- "$network" >/dev/null 2>&1; then
      printf 'smoke: gone: %s, %s\n' "$container" "$network"
      return 0
    fi
    seen="$container, $network"
    sleep 0.1
  done
  cleanup_failed "the session container or network outlived its delete (${seen:-$container, $network}): the delete stops the container, removes the network and deletes the row, so what stays is a machine the next boot would have to sweep"
  return 1
}

# Force a failed run's own session away: its container and its network, by the names this run composed. The delete is
# the ordinary path; a run that failed after the create has nobody to delete for it.
session_removed() {
  local container network left=""
  cleanup_sentence=""
  container="$(session_container "$session_id")"
  network="$(session_network "$session_id")"
  "${docker_cmd[@]}" rm -f -- "$container" >/dev/null 2>&1 || true
  "${docker_cmd[@]}" network rm -- "$network" >/dev/null 2>&1 || true
  if "${docker_cmd[@]}" container inspect -- "$container" >/dev/null 2>&1; then
    left="$container"
  fi
  if "${docker_cmd[@]}" network inspect -- "$network" >/dev/null 2>&1; then
    left="$left $network"
  fi
  if [ -z "$left" ]; then
    printf 'smoke: cleaned: %s, %s removed after the failure\n' "$container" "$network"
    return 0
  fi
  cleanup_failed "the failed run's own ${left# } could not be removed: it is the smoke run's, so nothing else would take it away"
  return 1
}

# The root's ending: removed after a pass, kept after a failure, kept on request either way.
#
# A pass with an unremovable root is a **failure**: the directory holds a database, a worktree and the candidate's log,
# and a second run that inherited them would answer about a previous candidate.
finish_root() {
  local status="$1"
  cleanup_sentence=""
  if [ "$status" -ne 0 ] || [ -n "${HOLOSMITH_KEEP_SCRATCH+x}" ]; then
    printf 'smoke: root: kept at %s\n' "$root"
    return 0
  fi
  if rm -rf -- "$root"; then
    printf 'smoke: root: removed\n'
    return 0
  fi
  cleanup_failed "the run passed but its root $root could not be removed: a second run would inherit a database, a worktree and a log that answer about this candidate"
  return 1
}

# The recipe and the judgement are above the run, so a caller can source this file and use them. Nothing below runs on
# a source, which is what lets `scripts/verify.sh` call `judge` over a synthetic log with no daemon.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
