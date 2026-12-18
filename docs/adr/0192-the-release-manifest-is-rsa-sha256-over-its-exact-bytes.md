# The release manifest is RSA-SHA256 over its exact bytes

A release publishes six role binaries, their SHA-256 files, the role and product OCI images, and one manifest
saying which tag, commit, version and image digests belong together. The updater has to verify that bundle offline
before it pulls an image or changes a machine, and it needs one explicit signature shape rather than a choice made in
whichever caller happened to implement verification first.

## D1 — One manifest type and one verification entry point

`holosmith-core`'s `release::ReleaseManifest` is the typed manifest: `schema`, `version`, `tag`, `commit`, `artifacts`
(each `name` and `sha256`) and `images` (each `repository`, `tag`, `digest`). `schema` is 1; unknown JSON keys are
refused; tags, commit ids, digests and names follow `release::tag_problem` and the manifest's own validators. An image
reference renders as `repository:tag@sha256:<digest>` so a caller never assembles the immutable pull string itself.

`ReleaseManifest::verify` (and the free `release::verify`) takes the manifest bytes, a detached signature and a pinned
public key. It verifies the signature **first** and parses the bytes only after the signature matched, so no field of
an unsigned manifest is ever read. The verifier is a pure function in core — SHA-256 over the exact bytes, a minimal
DER reader for the public key, and the RSA public operation with the full PKCS#1 v1.5 encoded-message comparison — so
an offline updater needs no TLS stack, no child process and no ambient key store.

## D2 — The supported shape is OpenSSL detached RSA-SHA256

The one supported `SignatureAlgorithm` is `OpenSsl`: a detached RSA-SHA256 (PKCS#1 v1.5) signature over the manifest
bytes, with the public key in PEM `SubjectPublicKeyInfo` form (`-----BEGIN PUBLIC KEY-----`). The detached signature
asset is base64 text of the raw `openssl dgst -sha256 -sign` output. minisign is not a second supported shape; a type
that named an algorithm this verifier does not implement would be a promise the verification could not keep.

The CI workflow signs with a temporary `0600` file written from the GitHub Actions secret `RELEASE_SIGNING_KEY` and
removes it in the same step. The private key is never a build argument, an image layer or label, a release asset, or a
file in the tree; `scripts/build.sh` and the image recipes do not read it.

## D3 — The key is pinned on the machine, and rotation is ordered

The machine pins the repository public key rather than fetching it with the release. The configuration key or file
that carries the pin, and the updater's call into `ReleaseManifest::verify`, belong to the update-configuration work;
`holosmith-updater` is still a scaffold here and this change adds no machine-config key for the pin. A key change is
an operator action, not a release property: the new public key is distributed and pinned before the CI signing secret
moves, so the transition release still verifies under the old key; the release after the switch is signed by the new
key and refused by machines that still pin the old one until they update their pin. The runbook and the exact
commands live in `docs/requirements.md`.

## D4 — CI composes the tree's scripts and builds one tag

`.github/workflows/release.yml` is tag-triggered (`v*`) and composes the existing scripts: the full gate through
`scripts/verify-in-container.sh`, the binaries through `scripts/build.sh --require-clean-tree` with the pinned
toolchain, the images through `scripts/release-images.sh`, the manifest through `scripts/release-manifest.sh`, then
the GitHub Release assets. `scripts/build.sh` builds all six role binaries from `scripts/gates.sh`'s one list and
exports the commit beside the tag; `scripts/check-static.sh` checks every role binary is static, that each `.sha256`
is the file's own digest, and that `holosmith version` reports this tree's version, tag and commit.
`scripts/release-manifest.sh` refuses a built artifact whose `version`, `git_tag` or `commit` disagrees with the
manifest arguments and checks every role digest before writing the manifest. No CI step invents a second build path.
