#!/usr/bin/env bash
# Build the role binaries as a workspace/test helper: the web app, then cargo, then scripts/check-static.sh on a
# release profile. Deployment and Compose image builds never call this script; the workspace image runs it.
#
# Usage: scripts/build.sh [--profile dev|release] [--target <triple>]... [--no-check]
#
#   --profile dev|release  release (the default) writes every role binary and its .sha256 into dist/<triple>/;
#                          dev writes target/<triple>/dev/<binary> and never touches dist/
#   --target <triple>      repeatable; the default is x86_64-unknown-linux-musl, the one release target
#   --no-check             skip scripts/check-static.sh (a dev build implies it: that script reads dist/)
#
# The musl cross linker a target needs comes from PATH first, then from this tree's toolchains/, and is fetched
# from compose.yaml's pinned musl URL and SHA-256 when neither holds it.

set -euo pipefail

# Prints this script's header comment, whatever its line count.
usage() {
  sed -n '2,/^$/{/^$/d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"
}

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"
# The role-binary list, shared with `scripts/check-static.sh` so a new role is one edit (scripts/gates.sh).
# shellcheck source=scripts/gates.sh
. "$repo_root/scripts/gates.sh"

# Two refusals, told apart by status: 1 is the tree or the machine, and 2 is this invocation — a caller loops on 2.
refuse() {
  printf 'build.sh: %s\n' "$1" >&2
  exit 1
}

misuse() {
  printf 'build.sh: %s\n' "$1" >&2
  printf 'usage: scripts/build.sh [--profile dev|release] [--target <triple>]... [--no-check]\n' >&2
  exit 2
}

# The one release target. A second architecture returns through `--target`, which is why the flag is repeatable
# rather than this list being the whole of what the script understands; every value is checked against it below,
# so a triple that is not built is refused by name instead of failing later as a missing linker (ADR-0119).
supported_targets=(x86_64-unknown-linux-musl)

profile=release
run_check=1
targets=()
while [ $# -gt 0 ]; do
  case "$1" in
    --profile)
      [ $# -ge 2 ] || misuse "--profile needs a value: dev or release"
      profile="$2"
      shift 2
      ;;
    --profile=*)
      profile="${1#--profile=}"
      shift
      ;;
    --target)
      [ $# -ge 2 ] || misuse "--target needs a value"
      targets+=("$2")
      shift 2
      ;;
    --target=*)
      targets+=("${1#--target=}")
      shift
      ;;
    --no-check)
      run_check=0
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      misuse "unknown argument: $1"
      ;;
  esac
done

case "$profile" in
  release | dev) ;;
  *) misuse "--profile is dev or release, not $profile" ;;
esac
# A dev build never writes dist/, and check-static.sh reads dist/ — so the check is not a choice there.
if [ "$profile" = dev ]; then
  run_check=0
fi

if [ ${#targets[@]} -eq 0 ]; then
  targets=("${supported_targets[@]}")
fi

# Before any toolchain work, so the refusal costs nothing and names the triple rather than leaving a linker-not-found
# to speak for it. A repeated triple is built once: the argument is a set, and building it twice says nothing.
validated=()
for target in "${targets[@]}"; do
  case " ${supported_targets[*]} " in
    *" $target "*) ;;
    *)
      misuse "$target is not a supported release target: this build makes ${supported_targets[*]} only"
      ;;
  esac
  case " ${validated[*]-} " in
    *" $target "*) ;;
    *) validated+=("$target") ;;
  esac
done
targets=("${validated[@]}")

# The machine, before the compiler check and before the web build: one release target is also one architecture, and a
# host that is not it cross-builds an artifact it can then neither run nor check — `scripts/check-static.sh` executes
# the artifact, so the ending would be the shell's "cannot execute binary file" after a full build (ADR-0119). One
# sentence here is the boundary stated rather than discovered, and it names the machine's own answer.
machine="$(uname -m)"
case "$machine" in
  x86_64 | amd64) ;;
  *)
    refuse "this machine answers $machine to uname -m, and this tree builds x86_64-unknown-linux-musl only: the \
artifact could not be run here until the supported set carries $machine's target again"
    ;;
esac

# A release artifact must report the tag it was built from, never a stale one. A tree copied
# without .git has no history to describe itself from, so there the tag arrives in this variable
# instead — and a caller that set it wins.
#
# Never export RUSTFLAGS here (ADR-0005): it would disable the per-target rustflags in
# .cargo/config.toml and silently ship a static-PIE binary.
HOLOSMITH_GIT_TAG="${HOLOSMITH_GIT_TAG:-$(git describe --tags --always --dirty 2>/dev/null || echo unknown)}"
export HOLOSMITH_GIT_TAG
# The commit the binary reports beside its tag: a build without history takes it from the caller's environment
# exactly as it takes the tag.
HOLOSMITH_GIT_COMMIT="${HOLOSMITH_GIT_COMMIT:-$(git rev-parse HEAD 2>/dev/null || echo unknown)}"
export HOLOSMITH_GIT_COMMIT

# The compiler, before anything is compiled: the image that runs this artifact is built from compose.yaml's
# HOLOSMITH_RUST_IMAGE pin, and an artifact compiled by another rustc is not the one that image holds. The pin is one
# value holding the tag and the digest, so the version is the part before the first `-`; a literal here would be a
# second copy of it. A patch difference is not cosmetic — two rustcs are two compilers — so the whole version has to
# match, which is stricter than `scripts/gate-quick.sh` on purpose: that gate compares the `major.minor` line only, so
# a patch difference is caught here and nowhere else. The driver and the compiler are two answers, and the artifact
# is the pin's only when both are.
rust_reference="$(compose_build_arg "$repo_root" HOLOSMITH_RUST_IMAGE)" ||
  refuse "compose.yaml x-build-args names no HOLOSMITH_RUST_IMAGE, so there is no pinned toolchain to build with"
pinned_rust="${rust_reference%%-*}"
for program in cargo rustc; do
  # A program that is not there answers 127, and `set -e` over the pipeline's `pipefail` ends the script on the
  # assignment before the refusal can speak — so the absence is a fact this reads first, as `gate-quick.sh` does.
  # The sentence a machine with no toolchain needs is "there is no toolchain", not a status with nothing printed.
  program_rust=""
  if command -v "$program" >/dev/null 2>&1; then
    program_rust="$("$program" --version 2>/dev/null | awk '{print $2}')"
  fi
  if [ "$program_rust" = "$pinned_rust" ]; then
    continue
  fi
  if [ -n "$program_rust" ]; then
    printf 'build.sh: %s --version answers %s, and compose.yaml x-build-args names the rustc %s this artifact is built by.\n' \
      "$program" "$program_rust" "${pinned_rust:-unknown}" >&2
  else
    printf 'build.sh: %s is not on PATH, so there is no toolchain to compile an artifact with.\n' "$program" >&2
    printf 'compose.yaml x-build-args names the rustc %s the artifact has to be built by.\n' "${pinned_rust:-unknown}" >&2
  fi
  printf 'An artifact compiled by another rustc is not the one this project image runs, so it is not built here.\n' >&2
  printf 'Put the rustc compose.yaml x-build-args names first on PATH, then run this again:\n' >&2
  printf '  rustup toolchain install %s && rustup default %s\n' "$pinned_rust" "$pinned_rust" >&2
  printf 'That fixes a shadowed program and makes the version of the pin the version of the host, which is the only\n' >&2
  printf 'compiler this artifact is built by.\n' >&2
  exit 1
done

# The musl cross linker is named by .cargo/config.toml, whose one target is the triple's own first field — so a musl
# target cannot be built without its linker, and the failure a reader would otherwise get is a linker-not-found that
# reads like a code error.
linker_for() {
  case "$1" in
    *-unknown-linux-musl) printf '%s-linux-musl-gcc\n' "${1%%-*}" ;;
    *) printf '\n' ;;
  esac
}

# The pinned tarball for one architecture, into `toolchains/`. The URL and the digest are read from compose.yaml's
# x-build-args, the same source the root Dockerfile, the session recipe and the binary read (ADR-0120).
fetch_toolchain() {
  local arch="$1" url digest tarball
  url="$(compose_build_arg "$repo_root" HOLOSMITH_MUSL_TOOLCHAIN_URL)" ||
    refuse "compose.yaml x-build-args names no HOLOSMITH_MUSL_TOOLCHAIN_URL, so there is no toolchain to fetch"
  digest="$(compose_build_arg "$repo_root" HOLOSMITH_MUSL_TOOLCHAIN_SHA256)" ||
    refuse "compose.yaml x-build-args names no HOLOSMITH_MUSL_TOOLCHAIN_SHA256, so the fetch could not be checked"

  mkdir -p "$repo_root/toolchains"
  tarball="$repo_root/toolchains/$arch-linux-musl-cross.tgz"
  printf 'fetching %s\n' "$url"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 4 --retry-delay 2 --retry-all-errors -o "$tarball" "$url" || {
      rm -f "$tarball"
      refuse "$url did not answer, so there is no $arch-linux-musl-gcc to build with"
    }
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$tarball" "$url" || {
      rm -f "$tarball"
      refuse "$url did not answer, so there is no $arch-linux-musl-gcc to build with"
    }
  else
    refuse "neither curl nor wget is on PATH, so $url cannot be fetched; put $arch-linux-musl-gcc on PATH instead"
  fi
  # The digest is what makes the fetch safe, so it is checked before anything is extracted: a mismatched tarball is
  # refused and leaves nothing behind that a later run could mistake for a toolchain.
  if ! printf '%s  %s\n' "$digest" "$tarball" | sha256sum -c - >/dev/null 2>&1; then
    rm -f "$tarball"
    refuse "$url's bytes do not match the digest compose.yaml pins, so nothing was extracted"
  fi
  tar -C "$repo_root/toolchains" -xzf "$tarball"
  rm -f "$tarball"
}

# PATH first and always: a session's container carries the linker already and has no network, so the fetch is never
# reached there. This tree's `toolchains/` is second, and nothing outside the tree is ever searched.
resolve_linker() {
  local target="$1" arch linker bundled
  arch="${target%%-*}"
  linker="$(linker_for "$target")"
  [ -n "$linker" ] || refuse "$target names no musl cross linker for .cargo/config.toml"
  if command -v "$linker" >/dev/null 2>&1; then
    return 0
  fi
  bundled="$repo_root/toolchains/$arch-linux-musl-cross/bin"
  if [ ! -x "$bundled/$linker" ]; then
    fetch_toolchain "$arch"
  fi
  PATH="$bundled:$PATH"
}

for target in "${targets[@]}"; do
  resolve_linker "$target"
  printf 'linker: %s\n' "$(command -v "$(linker_for "$target")")"
done

printf 'git tag: %s\n' "$HOLOSMITH_GIT_TAG"
printf 'profile: %s\n' "$profile"
printf 'targets: %s\n' "${targets[*]}"

# The app is built first and embedded in the binary ("Build and release"). From here on a
# missing web/dist is a build failure, never a placeholder (ADR-0007).
"$repo_root/scripts/build-web.sh"
export HOLOSMITH_REQUIRE_WEB=1

cargo_args=()
if [ "$profile" = release ]; then
  cargo_args=(--release)
else
  cargo_args=(--profile dev)
fi

# Every role binary this workspace produces is `scripts/gates.sh`'s `role_binaries`; this build copies exactly that
# list, so the copy and the static check name the same set.

for target in "${targets[@]}"; do
  echo "building $target"
  cargo build "${cargo_args[@]}" --locked --target "$target" --workspace --bins
  # Copy beside the artifact and rename, so an interrupted run never leaves a truncated
  # binary at the path the workspace check reads.
  if [ "$profile" = dev ]; then
    # cargo names the dev profile's output directory `debug`, and the artifact is placed where the profile's name
    # says instead: `dist/` is what scripts/check-static.sh reads, so a debug path is the one place a mistake cannot
    # reach it.
    mkdir -p "target/$target/dev"
    for name in "${role_binaries[@]}"; do
      cp "target/$target/debug/$name" "target/$target/dev/$name.tmp"
      mv -f "target/$target/dev/$name.tmp" "target/$target/dev/$name"
      printf '%s\n' "$repo_root/target/$target/dev/$name"
    done
  else
    mkdir -p "dist/$target"
    for name in "${role_binaries[@]}"; do
      cp "target/$target/release/$name" "dist/$target/$name.tmp"
      mv -f "dist/$target/$name.tmp" "dist/$target/$name"
      digest="$(sha256sum "dist/$target/$name" | cut -d' ' -f1)"
      # The digest file beside each artifact in `sha256sum -c`'s shape ("<digest>  holosmith"), which
      # `scripts/check-static.sh` reads to prove the binary and its recorded digest agree. Written through a
      # temporary and renamed for the same reason the binary is: a truncated digest file reads as a mismatch.
      printf '%s  %s\n' "$digest" "$name" > "dist/$target/$name.sha256.tmp"
      mv -f "dist/$target/$name.sha256.tmp" "dist/$target/$name.sha256"
      printf '%s  %s (%s bytes)\n' \
        "$digest" \
        "dist/$target/$name" \
        "$(stat -c %s "dist/$target/$name")"
    done
  fi
done

if [ "$run_check" -eq 1 ]; then
  check_args=()
  for target in "${targets[@]}"; do
    check_args+=(--target "$target")
  done
  "$repo_root/scripts/check-static.sh" "${check_args[@]}"
fi
