#!/usr/bin/env bash
# The whole gate, in a container on this machine's daemon (ADR-0109).
#
# Usage: scripts/verify-in-container.sh [<scripts/verify.sh argument>...]
#
# Every argument and every status is the gate's own: `--keep`, `--no-build`, `--case`, `--phase`, `--list`, `--help` and
# an unknown flag all reach `scripts/verify.sh` verbatim, so `--help` prints the gate's usage, `--list` prints the cases
# `--case` accepts, and this script parses nothing. Exit 0 is a green
# gate, 1 a red one, and 2 is a misuse: this script refusing to start (root, no `docker` CLI, no daemon, a project image
# that could not be built, an image a caller named and the daemon does not have, a tree the daemon cannot see), or
# `scripts/verify.sh`'s own unknown argument. No operator may read a 2 as a red tree, and **a recipe no daemon could
# build is that same 2**, deliberately: this script's job is to say it could not run the gate, not to judge the tree,
# and a `docker/Dockerfile` that does not build leaves nothing to run the gate in — `scripts/deploy.sh --with-gate` reads that 2 as
# `could not verify` rather than as a refusal of the tree. And 3 is `scripts/check-crate-set.sh`'s answer, reached
# through `scripts/verify.sh`'s preflight before its first phase and passed through this script unchanged: the image
# vendored another `Cargo.lock` or another `web/package-lock.json`, so a crate or a package this tree needs is missing
# from it and the repair is a rebuilt project image, which is no verdict about the tree either — and 4 is a build that
# could not fetch a source it pins
# (`scripts/verify.sh`'s `UNREACHABLE` line, passed through unchanged), which is a host that did not answer rather than
# a tree nobody passed — and 125, 126, 127 and 137
# are `docker run`'s own codes, for docker failing, a container command that is not executable, one that is not there,
# and a container the kernel killed, so none of those is the gate's verdict either.
#
# Seven facts about the `docker run` below are not preferences; each is the one shape that measures, and each was
# measured on this host (Docker 29.9.2, Ubuntu 24.04) — the first six here, and `TMPDIR`'s directory in its own
# paragraph below:
#
# * `--network host`. `case_server_images`' two proxy checks dial a container's own address on a Docker network.
#   `--network none` answers `Network unreachable` at the first of them and a bridge `fetch failed`, because Docker
#   drops container-to-container traffic between bridges; in the host's namespace the same fetch answers
#   `HTTP/1.1 200 OK`.
# * `--group-add`, with the socket's own group. Without it every `docker` call in there answers `permission denied
#   while trying to connect to the docker API`. The group is read from the socket rather than named, because it is
#   the socket's mode that decides it. A gid is only a number, so the machine's **group file** comes next — the
#   paragraph at that mount says what it is for, and that no step of this tree reads a group's name any more.
# * the machine's `/etc/group` at its own path. An image whose group file has no entry for the socket's gid prints
#   `node 984` with `id: cannot find name for group ID 984` and exits **1**, so a run in there that asks `id -nG`
#   gets a `permission denied`-shaped answer; mounted, the same call answers `adamolsson docker` and exits 0. The
#   step that was measured failing on it was the deleted deploy's, and `scripts/deploy.sh` — which is what writes a
#   machine's tree now — asks `id -u` and `id -un`; the mount's own paragraph says what that leaves it meaning.
#   `/etc/passwd` stays the image's, and the paragraph at the mount says what mounting it was measured to cost.
# * the `docker` CLI and its CLI-plugin directory, each at its own path. No image ships either, and `docker build` —
#   which `case_smoke` and `case_server_images` both run — needs the buildx plugin.
# * the tree at **its own absolute path**, the git dirs and the common dir at theirs, and **every root the gate's cleanup
#   reads** at its own. A container that had the tree at `/repo` asked the daemon to mount `/repo/pins/pi.txt` and got an
#   empty root-owned directory with no error anywhere, because a bind source is resolved in the *host's* namespace
#   (ADR-0035). The tree is not the only path that rule protects: in a linked worktree `.git` is a pointer file to
#   `<common>/worktrees/<name>`, so the git dir and the common dir are two more host paths the daemon resolves, and the
#   gate's own cleanup locks, claims and sweeps under every root `git worktree list` names, which can be a sibling
#   checkout this tree does not contain. All of them are mounted below.
# * the invoking uid and gid, never 0: the artifact refuses a root invocation before it parses argv (ADR-0090), and
#   the session cases assume the gate's uid is theirs.
#
# `scripts/verify.sh`'s work dir is a `mktemp -d` under `TMPDIR`, and a failing run's evidence is that directory, so
# `TMPDIR` has to be a directory on this machine that the container mounts. It is **one short directory under
# `/var/tmp`, named from this tree's path**, and both sides of the container read it the same way
# (ADR-0169). Three facts decide that, and each was a failure or a `SKIP` before it:
#
# * **One path, two namespaces.** A bind source is resolved in the *host's* namespace (ADR-0035), and `case_web_update`
#   builds `machine/data` and then lets the **product** hand `<data root>/smoke` and `<data root>/run` to the daemon
#   itself. A container-side name the host does not have — this script used to mount the tree's `target/` root at
#   `/verify-work` — is a path the daemon resolves to nothing, so that case printed `SKIP … is not a bind source this
#   machine's daemon resolves` in every promotion, measured in three runs' `data/deploy.log`. No gate-side translation
#   of a case's own mount source could reach a path the *candidate* hands the daemon, so the work root is one name.
# * **Short enough for `AF_UNIX`.** `unix_socket_fits` caps a socket name at 107 bytes and takes `$WORK` out of that
#   budget, and the longest guarded name is `case_deploy_with_gate`'s `machine/tree/data/run/drain.sock` — 55 bytes with
#   its slash. `<repo_root>/target/tmp-verify-in-container` is 113 bytes in an 82-byte worktree, and `mktemp -d` adds
#   fifteen, so a path under the checkout cannot be the name the container reads: this one is 32, which makes `$WORK` 47
#   and the three guarded shapes 102, 91 and 72 — all inside the cap, measured by binding each of them in a container.
# * **Evidence that survives, at a path a reader is given.** The root is created here and never removed here, so a
#   failed run's work dir outlives the container — which is what a host run's evidence already does, under its own
#   `TMPDIR` (`/tmp`). Nothing in this tree clears an old one: it is the machine's temporary space, and the operator —
#   or `/var/tmp`'s own age rule — is what removes a work dir nobody is reading. The first line below names it.
#
# Three shapes were measured and two of them are rejected in ADR-0169: a same-path `TMPDIR` under the checkout, which
# ADR-0109's D2 measured turning fourteen cases into `SKIP`s; a short **symlink** elsewhere on this machine pointing at
# a root under `target/`, which the daemon refuses when the link sits directly in a sticky directory (`error while
# creating mount source path …: mkdir …: file exists`, measured here) and accepts only when it is nested inside a
# directory this account owns — a difference nothing documents; and a short real directory under `/var/tmp`, which is
# what this is. Nothing is removed at the end, so `exec docker run` below stays what it is and a signal still reaches
# the container.
#
# `--init` is in because the gate is stopped with signals: without it the container's PID 1 is bash, and bash as PID 1
# was measured ignoring `docker kill --signal TERM` — still `Up` five seconds later — where tini forwarded it and the
# container exited 143. `-i` is out because nothing reads the gate's stdin: every `read` in `scripts/verify.sh` reads a
# redirection (`<&fd`, `<<<`, `< <(...)`), never file descriptor 0.
#
# The environment is not inherited — `docker run` starts from the image's — so what is forwarded is a short list of
# machine-local inputs no case can derive. `HOLOSMITH_TEST_IMAGE` says which image the container cases measure.
# `DOCKER_HOST` is forwarded when it is not a unix socket: a daemon on this machine is reached
# through `--network host` and resolves this tree because the filesystem is the same one, and a remote one ends at the
# tree refusal below. Everything else is the scripts' own (`HOLOSMITH_GATE_RUN`, `HOLOSMITH_REQUIRE_WEB`,
# `HOLOSMITH_GIT_TAG`, `HOLOSMITH_CRATE_SET`, `HOLOSMITH_LOG`, …) and is left for the scripts to set, so no marker, tag
# or flag from outside changes what the gate in there decides.
#
# **The image this runs the gate in is this tree's own project image** — `hs-holosmith:<digest>` over
# `docker/Dockerfile`, which is the same image a session in this project runs (ADR-0126). Two knobs are this script's
# own: `HOLOSMITH_VERIFY_IMAGE` names the image, defaulting to `scripts/project-image.sh tag`'s answer, and
# `HOLOSMITH_BASE_IMAGE` names the base that tag is composed over. **A named image is taken as it is**: a caller that
# names one has already resolved the candidate's image, and a candidate tree with no recipe resolves to the base image
# (ADR-0126 D2), so composing this
# tree's tag first would refuse a tree the resolver had already answered for. The default tag is built by
# `scripts/project-image.sh ensure` when it is absent — one `docker build`, because the gate cannot run before its
# image exists and the tag is a fresh digest on every recipe edit. And `DOCKER_HOST` is the one way the
# daemon is named, defaulting to `unix:///var/run/docker.sock`. `DOCKER_CONTEXT` is refused rather than resolved: it
# names a daemon by context, and this script has no socket to mount for one, so the container would measure the default
# socket while the checks here measured the context's — the silent wrong answer the paragraph above exists to prevent.
# Run it as the account that owns the tree: the gate writes `target/`, `dist/` and `web/node_modules` as that account,
# and a root invocation is refused below.

set -euo pipefail

# refuse <sentence>: one sentence naming the fix, to stderr, exit 2. 1 is a red gate, so a 2 — this script's refusal,
# or `scripts/verify.sh`'s own unknown argument — can never be read as one.
refuse() {
  printf 'verify-in-container: %s\n' "$1" >&2
  exit 2
}

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

# ---- the refusals, cheapest question first -------------------------------------------------------------
# Root first, because nothing below is worth asking for an invocation the artifact refuses anyway.
[ "$(id -u)" -ne 0 ] ||
  refuse "refusing to run as root, because the artifact refuses a root invocation before it parses argv (ADR-0090): run this as the account that owns $repo_root"

command -v docker >/dev/null 2>&1 ||
  refuse "there is no docker CLI on PATH, so there is nothing here to run the gate in: install Docker, or run scripts/verify.sh on this machine"

docker_host="${DOCKER_HOST:-unix:///var/run/docker.sock}"
# A context is a daemon named rather than addressed, and there is no socket to mount for one. `DOCKER_HOST` wins over it
# when both are set (measured: with the two exported the CLI asked `DOCKER_HOST`'s daemon), so the refusal is for the
# case where the context is the only thing naming a daemon: then the CLI would ask that one and the container would get
# the default socket.
[ -z "${DOCKER_CONTEXT:-}" ] || [ -n "${DOCKER_HOST:-}" ] || [ "$DOCKER_CONTEXT" = default ] ||
  refuse "DOCKER_CONTEXT=$DOCKER_CONTEXT names a daemon this script cannot hand to a container, which would get the default socket instead: unset DOCKER_CONTEXT and point DOCKER_HOST at that daemon's endpoint"

docker info >/dev/null 2>&1 ||
  refuse "no Docker daemon answers at $docker_host: start it, or point DOCKER_HOST at the one the gate should measure against"

# The image is this tree's own project image, and its tag comes from the one place that composes it
# (`scripts/project-image.sh tag`, which `crates/holosmith/tests/images.rs` holds to `projectimage::resolve`). It needs
# no artifact, no daemon and no `holosmith`, which is why it is the default rather than a name read from one. `VERSION`
# is still the base tag's source, and `pins/rust.txt` the rust stage's; both live in that script.
#
# **The tag is composed only when no image was named.** `HOLOSMITH_VERIFY_IMAGE` is a caller's, and a named image is
# the candidate tree's *resolved* one: a candidate with no `docker/Dockerfile` of its own resolves to the
# base image (ADR-0126 D2), which `scripts/project-image.sh tag` refuses for a reason that has nothing to do with this
# run — so composing first would refuse a tree the resolver had already answered for. A promotion's gate names no
# image and removes both variables, so what it runs is this script's own composition (`scripts/deploy.sh`).
#
# **An absent default image is built rather than refused**, because this script cannot run the gate without it and the
# tag is a fresh digest on every recipe edit: a refusal would make this script and a promotion's gate ask an operator
# for a build they have no separate verb for. The ensure is one `docker build` under the same refusals as everything
# below (no CLI, no daemon, a tree the daemon cannot see), and its own sentence when it fails.
project_tag=""
if [ -z "${HOLOSMITH_VERIFY_IMAGE:-}" ]; then
  project_tag="$(bash scripts/project-image.sh tag)" ||
    refuse "this tree's project image tag could not be composed, and the sentence above says why: fix that file, and the gate runs in the image it names"
fi
image="${HOLOSMITH_VERIFY_IMAGE:-$project_tag}"
if ! docker image inspect "$image" >/dev/null 2>&1; then
  # A named image is the caller's to provide: it can be the base image, or one built by hand, and this script has no
  # verb that would rebuild it.
  [ -n "$project_tag" ] ||
    refuse "the image $image is not on this daemon, and a run that names its image is not one this script builds: run 'holosmith image build holosmith --force' for this tree's own project image, or 'holosmith image build --base --force' for the base a candidate with no recipe resolves to, or unset HOLOSMITH_VERIFY_IMAGE"
  printf 'verify-in-container: building %s, which this tree has no image for yet\n' "$image" >&2
  bash scripts/project-image.sh ensure >/dev/null ||
    refuse "this tree's project image $image could not be built, and the build's own sentence above says why: the gate cannot run without an image to run in"
fi

# A tree the daemon cannot see, which is the ticket's own failure: a bind source the daemon resolves to nothing is an
# empty directory rather than an error (ADR-0035), so every case in there would then read a tree that is not the one
# this script is in. The check is the mount itself — one container whose whole job is to report whether the file a
# Holosmith tree cannot exist without is there — because a heuristic on the path would be a guess about a namespace
# only the daemon can answer for. `--network none` because it asks the daemon nothing else, and `/bin/sh` because an
# image without a shell cannot run the gate at all: it reads as this refusal, and its own first line would say so.
docker run --rm --network none \
  --user "$(id -u):$(id -g)" \
  --volume "$repo_root:$repo_root:ro" \
  --workdir "$repo_root" \
  --entrypoint /bin/sh \
  "$image" -c 'test -r Cargo.toml' >/dev/null 2>&1 ||
  refuse "the daemon cannot see $repo_root, so the tree would be an empty directory inside the container: run this on the machine that owns the daemon, from a path its daemon reads"

# ---- the mounts that make the inside the same machine as the outside -----------------------------------
# The host's docker CLI at its own path, and the CLI-plugin directory beside the CLI's exec root — docker searches
# `<exec_root>/lib/docker/cli-plugins` and `<exec_root>/libexec/docker/cli-plugins`, so deriving them from the CLI's
# own location is what a machine spelling them elsewhere needs, and a machine with neither has no buildx for its own
# `docker build` either.
mounts=()
cli="$(command -v docker)"
mounts+=(--volume "$cli:$cli:ro")
exec_root="$(dirname -- "$(dirname -- "$cli")")"
for plugins in "$exec_root/lib/docker/cli-plugins" "$exec_root/libexec/docker/cli-plugins"; do
  if [ -d "$plugins" ]; then
    mounts+=(--volume "$plugins:$plugins:ro")
  fi
done

# The tree's git dirs, because a linked worktree's `.git` is a pointer file to `<common>/worktrees/<name>` and a bind
# source is resolved in the host's namespace (ADR-0035): the tree mount carries the pointer and nothing it points at, so
# `git -C "$repo_root"` in there answers `fatal: not a git repository`, and the two cases that copy the tracked tree
# with `git ls-files` would fail rather than SKIP. Both paths come from git, so a normal checkout — where they are
# inside the tree, which is mounted — needs neither, and each is skipped when it resolves under the tree. Read-write,
# measured: git refreshes the index (`update-index --refresh` rewrote it here), and a read-only mount makes the same
# write `fatal: Unable to create …/index.lock: Read-only file system`, a failure the host run never prints. A tree git
# cannot answer for is left as it was, because that tree fails the host run too.
if git_dir="$(git -C "$repo_root" rev-parse --absolute-git-dir 2>/dev/null)" &&
  git_common_dir="$(git -C "$repo_root" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)"; then
  for git_path in "$git_dir" "$git_common_dir"; do
    case "$git_path/" in
      "$repo_root"/*) ;;
      *) mounts+=(--volume "$git_path:$git_path") ;;
    esac
  done

  # The cleanup's roots too, because the gate's cleanup keeps its state per repository rather than per tree:
  # `scripts/gate-cleanup.sh` locks `<root>/target/gate-cleanup.lock` — one lock per repository, since a run sweeps its
  # sibling worktrees' orphans too — claims its record under a root, and takes those roots from `git worktree list`.
  # So the list is the source here as well, one `--volume` per root that is not already inside the tree and is not a
  # duplicate of one mounted: a normal checkout adds nothing, and a second checkout of this repository under
  # `<main>/../worktrees/<other>` — a path the tree mount does not carry — is mounted at its own.
  #
  # Measured with the tree and both git dirs mounted and the main root not: its first `mkdir -p '<main>/target'`
  # answered `Permission denied` (the path does not exist in there, so nothing can be created under it), `--claim`
  # claimed no record, and `scripts/verify.sh` printed `warn gate-cleanup: no run record was claimed; a killed run of
  # this one will not be cleaned up` — which costs the marker ADR-0089 finds a killed run's children by. A root that is
  # missing altogether is worse than a write that fails: the cleanup refuses at its first root that is not a directory
  # (`not a directory: <path>`, exit 2, empty stdout) *before* the lock and before `--claim` — measured in a probe
  # container with this argv minus one root's `--volume`: `claim rc=2 stdout=[]` and a `not a directory` line — so
  # `HOLOSMITH_GATE_RUN` goes unexported and `case_gate_cleanup`'s `wiring/path` fails: a red gate, not a degraded one.
  # **The unwritable half of that is fixed where the assumption was**: `scripts/gate-cleanup.sh` falls back to the
  # calling worktree's `target/` for the lock when the repository's cannot be created, and claims the record under that
  # same directory with one line on stderr (ADR-0089), so a container that can write its own tree is marked whether or
  # not the main root is mounted. The mounts stay for what is still only here: the `target/verify-*-<pid>` removals and
  # the sweeps of the sibling worktrees, which are writes under paths the daemon has to be able to see.
  # Read-write because everything the cleanup does under a root is a write: the lock file, the record it claims, and the
  # `target/verify-*-<pid>` directories it removes under each root.
  cleanup_roots=()
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    cleanup_roots+=("$line")
  done < <(git -C "$repo_root" worktree list --porcelain 2>/dev/null | sed -n 's/^worktree //p')
  # A git that cannot list is the case the common dir's parent is for: the main repository's root, derived the way the
  # cleanup derives it (`<common>/.git` stripped of that suffix), and nothing at all for a common dir of any other
  # shape — which is the tree that cleanup gives no root of its own.
  if [ "${#cleanup_roots[@]}" -eq 0 ]; then
    case "$git_common_dir" in
      */.git) cleanup_roots=("${git_common_dir%/.git}") ;;
    esac
  fi
  mounted_roots=()
  for cleanup_root in "${cleanup_roots[@]}"; do
    case "$cleanup_root/" in
      "$repo_root"/*) continue ;;
    esac
    duplicate=0
    for have in "${mounted_roots[@]}"; do
      [ "$have" = "$cleanup_root" ] && duplicate=1
    done
    [ "$duplicate" -eq 0 ] || continue
    mounted_roots+=("$cleanup_root")
    mounts+=(--volume "$cleanup_root:$cleanup_root")
  done
fi

# The machine's group file, because `--group-add` below hands the container's process a **gid** and a gid is only a
# number. Nothing in this tree reads what that gid is *called*: `server deploy`'s step 2 compared the name against
# `docker`, that verb is deleted, and `scripts/deploy.sh` — the thing that writes a machine's tree now — asks only
# `id -u` and `id -un`, while `doctor` asks the daemon. What the mount keeps is the container's own answer: an image
# with no entry for the socket's gid prints `node 984` with `id: cannot find name for group ID 984` and exits 1 —
# measured in a full in-container run against a deploy step that then compared the names (`FAIL
# case_server_deploy/partial/step2`) — and with this mount the same call answers `adamolsson docker` and exits 0. So
# a run in there that asks meets this machine's answer rather than an image's, and the deploy case that is measured
# today (`case_deploy_install`) needs nothing of it. Read-only because nothing here writes it.
#
# `/etc/passwd` is deliberately **not** mounted, and that is measured rather than assumed. It is the file
# `identity::home` reads — "the password entry of the uid, never `$HOME`" (`src/identity.rs`) — so mounting it moves the
# home under every default path from the image's `/home/node` to this operator's `/home/adamolsson`, which is a
# directory docker creates root-owned here as part of the tree's own mount path: `scripts/deploy.sh` with no `--root`
# then answers `install: cannot change permissions of '/home/adamolsson/.local/share/holosmith': Operation not
# permitted`, where the image's passwd gives `/home/node/.local/share/holosmith` and the tree phase `changed: 7
# actions`. What it would buy is `id -un`'s spelling, which only the one printed `usermod` used (the deleted deploy's
# `Account::command`) and which `scripts/deploy.sh` asks of the account it is running as by `id -un` directly — and
# that line is not printed on a machine this run can measure, because the container's account is in the socket's group
# by `--group-add` whether the passwd names it or not. Nor does it leave the account read alone: `scripts/deploy.sh`'s
# linger phase asks `id -un`, so an invoking uid the image's passwd does not name would have no name to ask `loginctl`
# about — and `case_deploy_install` runs the script unshimmed, so such a run prints `FAIL` there rather than a SKIP. The
# image names only `node` (uid 1000), so that is a **precondition** of this shape rather than a defect in it, and
# ADR-0109's "What is not measured" says so.
if [ -f /etc/group ]; then
  mounts+=(--volume /etc/group:/etc/group:ro)
fi

# The socket the container dials, at the conventional path inside, so the CLI in there needs no `DOCKER_HOST`; the
# group is the socket's. An endpoint that is not a unix socket has no file to mount, and the CLI has to be told the
# endpoint instead — the alternative is a container quietly dialling its own default socket.
socket_args=()
case "$docker_host" in
  unix://*)
    socket="${docker_host#unix://}"
    socket_args+=(--group-add "$(stat -c %g "$socket")" --volume "$socket:/var/run/docker.sock")
    ;;
  *)
    socket_args+=(--env "DOCKER_HOST=$docker_host")
    ;;
esac

# The gate's work root, and the one name both sides of the container give it.
#
# `scripts/verify.sh` makes its work dir with `mktemp -d` under `TMPDIR`, and every path a case builds from it — its own
# data root, the sockets its stand-ins bind, and the smoke root a *promotion* hands the daemon — is then a path the
# daemon on this machine has to resolve (ADR-0035). So `TMPDIR` is one directory both namespaces name the same way, and
# it is short because `AF_UNIX` caps a socket name at 107 bytes and `unix_socket_fits` takes `$WORK` out of that budget:
# the longest guarded name is `case_deploy_with_gate`'s 55 bytes with its slash, so a root of 32 leaves `$WORK` at 47
# and that socket at 102. The head of the comment above says why the tree's own `target/` root is not this name.
#
# The name is a fingerprint of the tree rather than of the run: a second run of the same tree keeps its evidence in the
# same place, two worktrees never share one, and nothing accumulates per run. The root is created here and **never
# removed here**, so a failed run's work dir outlives the container. What a leaked one costs is that run's work dir and
# nothing else — the same thing a failed host run leaves under its own `TMPDIR` — and the directory is one per tree, so
# the next run of this tree puts its own work dirs beside it.
work_root="/var/tmp/holosmith-verify-$(printf '%s' "$repo_root" | sha256sum | cut -c1-6)"
# `-m 0700`, and it applies to the directory this call creates: a work root other accounts can write is a bind source
# they can put a file under. An existing one keeps whatever mode it has, the rule `serve`'s data root follows.
mkdir -p -m 0700 -- "$work_root" 2>/dev/null ||
  refuse "the gate's work root $work_root could not be created under /var/tmp: check that /var/tmp exists and that this account can write there"
[ -O "$work_root" ] ||
  refuse "$work_root exists and this account does not own it, so a run under it would write another account's directory: remove it, and this script makes its own"
# The first line, and on stderr so the gate's own report stays the gate's (ADR-0092). One path, because it is the same
# one inside the container and here — the mapping a failed run's `work dir kept:` line needs (ADR-0169).
printf 'verify-in-container: work dirs under %s on this machine and inside the container, kept after a failed run\n' \
  "$work_root" >&2

forward=(--env "TMPDIR=$work_root")
if [ -n "${HOLOSMITH_TEST_IMAGE:-}" ]; then
  forward+=(--env "HOLOSMITH_TEST_IMAGE=$HOLOSMITH_TEST_IMAGE")
fi

exec docker run --rm --init \
  --network host \
  --user "$(id -u):$(id -g)" \
  "${socket_args[@]}" \
  "${mounts[@]}" \
  --volume "$repo_root:$repo_root" \
  --volume "$work_root:$work_root" \
  --workdir "$repo_root" \
  "${forward[@]}" \
  "$image" "$repo_root/scripts/verify.sh" "$@"
