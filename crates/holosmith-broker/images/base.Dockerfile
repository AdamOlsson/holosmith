# holosmith: embedded base image
#
# The **generic** session image: pi at the pinned version, the `pi-subagents` delegation extension under it, node, git,
# CA certificates, `openssl`, `fd-find`, `ripgrep`, `procps` and `util-linux` — and nothing else. It is what a project that is not this repository runs a
# session in, and it is what the config's `base_image` defaults to, so a machine that never touched the key runs its
# sessions in this image. A project that needs a package or a toolchain of its own gives itself a recipe `FROM` this
# one — `<project root>/docker/Dockerfile`, which is the file this repository keeps for itself (ADR-0123, ADR-0126) —
# rather than configuring a list.
#
# Every entry below is a fact some code already relies on:
#
# - **pi**, because `agent::version_of` runs `docker run --rm --network none --entrypoint pi <image> --version` and
#   `version_check` requires that answer to equal the pin exactly. The version arrives as `HOLOSMITH_PI_VERSION`
#   rather than as a literal, so compose.yaml's x-build-args stays the one tracked copy of it.
# - **pi-subagents**, the delegation extension, because a session that orchestrates hands parts of a ticket to child
#   agents and the tool that does it has to be in the image the session runs: a session has no network and no package
#   manager, so a package installed at session time is a package that never arrives. `agent::SUBAGENTS` names this
#   directory, and `agent::command` passes it as `-e <directory>` when the image is one whose probe answered that it
#   holds the package — so the two words are on the launch line of an image that carries it and on no other, and
#   `agent::version_of`'s sibling question — does the image hold this — is `tests/images.rs`'s assertion over this
#   file. The version arrives as `HOLOSMITH_SUBAGENTS_VERSION`, so compose.yaml's x-build-args stays the one tracked
#   copy of it. It is installed with `--omit=dev` and no `--legacy-peer-deps`: the
#   package's five runtime dependencies come with it, and its five `peerDependencies` are all optional, naming pi's own
#   packages and `typebox` — so npm installs none of them and this image keeps **one** pi tree. That was measured:
#   `ls /usr/local/lib/node_modules` after the install answers `@earendil-works`, `corepack`, `npm` and `pi-subagents`,
#   and the package's own `node_modules` holds its five dependencies and nothing else.
# - **node**, because pi is a node CLI, and because the boot's isolation probe is `node -e <script>` run inside this
#   image at every start (ADR-0044). That is why the base is node's rather than a bare Debian.
# - **git**, because a session commits: `<data>/sessions/<id>/pi-home/gitconfig` is written on every start and named by
#   `GIT_CONFIG_GLOBAL`, which is what lets a plain `git commit` work in a container with no author to stamp
#   (ADR-0103).
# - **ca-certificates**, for the egress proxy's allow-listed HTTPS.
# - **openssl**, which a git-over-HTTPS path needs, and **procps**, which is `/bin/kill`. A shell builtin is not a
#   program `Command::new` can find; nothing in this tree spawns a `kill` child today — the package stays because it is
#   what the recipes were given, and `tests/images.rs` holds it in the list so a base built without it fails the gate.
#   That is why `procps` is in this repository's own project recipe too (`docker/Dockerfile`).
# - **fd-find** and **ripgrep**, because pi's `find` and `grep` tools run `fd` and `rg`, and a session has no network to
#   fetch a managed binary: an image without them answers "fd is not available and could not be downloaded" for `find`
#   and the same for `grep`. Debian's `fd-find` installs `/usr/bin/fdfind`, so the recipe links it at `/usr/local/bin/fd`
#   under the name pi and the rest of the image use. Both packages are pinned by exact Debian version from
#   `compose.yaml`'s x-build-args, like the Docker packages this tree installs.
#
# **What is absent is as deliberate as what is present**, and it is measured rather than asserted: no
# `build-essential`, no `file`, no rustc or cargo, no cross linker, no `/opt/cargo-vendor`, no `/opt/npm-cache` and no
# `/.cargo/config.toml`. A tree that needs any of them runs in its project's own image — this repository's is
# `docker/Dockerfile`, which carries all of it. This image is generic, and a project's session must not inherit this
# repository's toolchain because this repository happens to be written in Rust.
#
# **The binary is not copied in.** Nothing here carries a holosmith — a session's binary is mounted read-only at its own
# path for the pty helper (ADR-0136) — and the `binary-sha256` label below is the digest of the bytes a build *would*
# have copied: it is what the label comparison sees to detect a rebuilt artifact, and it moves with the recipe because
# the recipe is `include_str!`ed into that binary.
#
# **The base is pinned by manifest-list digest** in compose.yaml's x-build-args and arrives as the
# `HOLOSMITH_NODE_IMAGE` build argument, so a session on one architecture runs the same distribution and this recipe
# repeats no pinned value. It is the whole of that pin because this repository's own session image is a project's
# recipe, `FROM ${HOLOSMITH_BASE_IMAGE}`, so it holds no node digest of its own (ADR-0126 D5).
#
# The identity rule is unchanged (ADR-0087): a session's container runs `--user <the data root's owner>:<gid>` with no
# passwd entry and `HOME` at `/`, so nothing here may need `$HOME`. `PI_CODING_AGENT_DIR` is an absolute path for
# that reason, and it is the only writable place this recipe names.
ARG HOLOSMITH_NODE_IMAGE
FROM node:${HOLOSMITH_NODE_IMAGE}

# The facts the `RUN`s below spend, declared above them because an `ARG` is in scope of every instruction after it.
# `HOLOSMITH_PI_VERSION` is the pi version the first install pins, and `HOLOSMITH_SUBAGENTS_VERSION` the delegation
# extension's; both change what this image holds, so both are spent arguments rather than labels.
#
# **A build argument's scope is a cache boundary.** A `RUN` is in scope of every argument declared above it, and
# BuildKit puts that scope in the instruction's cache key whether or not the instruction names the value. So an
# argument that only the `LABEL` block at the bottom reads is declared there, below every `RUN`; a spent argument is
# declared above the step that spends it, and the layers between the two pay for a change to it as well — a pi bump
# rebuilds the apt line between here and the install. A new git tag and a rebuilt binary are what every rebuild hands
# this recipe, and neither may cost those two layers (ADR-0115). The subagents argument is the second half of the same
# rule and the first argument here that no `LABEL` writes: it is declared immediately above the install that spends it,
# so a bumped extension costs the install and the labelling below it and not the apt line or pi's own install.
ARG HOLOSMITH_PI_VERSION

# The Debian package versions the apt layer pins. They are spent by that RUN and repeat no value: the version arrives
# from compose.yaml's x-build-args as a build argument.
ARG HOLOSMITH_FD_FIND_VERSION
ARG HOLOSMITH_RIPGREP_VERSION

# The programs the header names and the trust store they need. `--no-install-recommends` because a
# recommendation is a package the contract did not ask for, and the point of this recipe is that its contents are
# enumerable. `fd-find`'s Debian binary is `fdfind`; the link gives pi's `find` (and a user's shell) the `fd` name.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git openssl procps util-linux \
      "fd-find=${HOLOSMITH_FD_FIND_VERSION}" \
      "ripgrep=${HOLOSMITH_RIPGREP_VERSION}" \
 && ln -s /usr/bin/fdfind /usr/local/bin/fd \
 && rm -rf /var/lib/apt/lists/*

# pi from npm at the pinned version, and then the npm cache cleaned away: it is 12 MB of tarballs this image has no
# `npm ci` to answer, so it is not part of what a session here can rely on. The install is as root, before `USER node`,
# because a global package lives in `/usr/local/lib/node_modules` — `/usr/local/bin/pi` is the symlink into it that
# `agent::version_of` runs.
RUN npm install -g --omit=dev "@earendil-works/pi-coding-agent@${HOLOSMITH_PI_VERSION}" \
 && npm cache clean --force

# The delegation extension, at the pinned version and by the same two moves: a global package into
# `/usr/local/lib/node_modules`, which is the directory `agent::SUBAGENTS` names, and the cache cleaned
# away for pi's reason. `--omit=dev` and nothing else: the package's five `peerDependencies` are all optional (pi's four
# packages and `typebox`), so npm installs none of them and no second pi tree lands beside this one. A peer is what a
# child process shares with its parent, and a session's pi is already the image's.
#
# The argument is declared here, between pi's install and this one, for the reason the block above gives: it is spent
# below this line and by nothing above it.
ARG HOLOSMITH_SUBAGENTS_VERSION

RUN npm install -g --omit=dev "pi-subagents@${HOLOSMITH_SUBAGENTS_VERSION}" \
 && npm cache clean --force

# The facts this binary knows about itself, passed in as build arguments and written as labels. `doctor` compares them
# with its own values to decide whether the image a machine's `base_image` names is current. These four are every label
# an image has: a recipe's package set is fixed in the recipe, so there is no list to carry, and an image built from a
# recipe that differed is stale through the digest of the binary that embeds that recipe.
#
# Declared **here**, after the last `RUN`, for the reason stated with the argument above: a value nothing above this
# line reads may not be in the cache key of a step that does not read it (ADR-0115).
ARG HOLOSMITH_VERSION
ARG HOLOSMITH_GIT_TAG
ARG HOLOSMITH_BINARY_SHA256

LABEL org.holosmith.version="${HOLOSMITH_VERSION}" \
      org.holosmith.git-tag="${HOLOSMITH_GIT_TAG}" \
      org.holosmith.pi-version="${HOLOSMITH_PI_VERSION}" \
      org.holosmith.binary-sha256="${HOLOSMITH_BINARY_SHA256}"

# The base's own non-root user (ADR-0035), the same one this repository's project recipe keeps for the same reason.
# A session's container is started with `--user` over it, so this is the spelling a plain `docker run` of this image
# gets rather than the identity a session has; `case_server_images` measures the second one as a uid that is neither 0
# nor this.
USER node
# The one path pi writes that must not be `$HOME`: a session's `HOME` is `/` and belongs to no writable place.
ENV PI_CODING_AGENT_DIR=/tmp/pi-agent
