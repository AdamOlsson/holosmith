# Image builds suppress default attestations for stable cached image IDs

BuildKit's default provenance attestation gives every exported image an attestation manifest whose digest moves on each
cached rebuild, even when the image config and layers are unchanged. The Docker image store's `Id` is that index digest,
so `case_images`' base arm — which removes and rebuilds `holosmith-base:<version>` every run — gave the unchanged base a
new `Id` each time (`eb7afc…`, `aa9f4a…`, `c3012c…` with the same `Created`). Every project layer after
`FROM holosmith-base:<version>` then missed the BuildKit cache, so removing `--force` from the project arm saved only
about 80 s (639 s -> 559 s) and still re-ran the full project build.

## Decision

`Docker::run_captured`, the one place both the CLI image-build path and the broker's build service spawn
`docker build`, sets `BUILDX_NO_DEFAULT_ATTESTATIONS=1` for the child. Cached rebuilds of the same recipe then keep a
stable image `Id` (measured: repeated cached base rebuilds stayed at `1e8098c3…` and kept the same `Created`), and the
image config, labels and contents are unchanged. The classic builder (`DOCKER_BUILDKIT=0`) ignores the variable.

`scripts/verify.sh`'s `case_images` builds its project image through the cache-allowed path: it removes existing
`hs-holosmith:*` tags not held by a container, then runs `image build holosmith` without `--force`; a tag held by a
container of the machine's keeps the `--force` fallback rather than disturbing it. `--force` still means `--no-cache`
and is still measured by `case_project_image` and `case_base_image_lazy`.

## Verification and consequences

- With the variable set externally and no `--force`, a cold project build took 494 s, then the next identical run took
  **94.6 s** with all 25 project layers `CACHED` (vs **639.1 s** with `--force`). A direct cached `image build
  holosmith` took **78.0 s**, dominated by exporting/unpacking the ~3.5 GiB image, and repeated cached base rebuilds
  took ~1.4 s with a stable `Id`.
- A project's first build, or a changed recipe/base, still runs the full network build; only repeated identical builds
  keep their cache.
- Session images no longer carry Docker's default provenance attestation; Holosmith's own labels and content are
  unchanged, and the added unit test asserts the build child receives the variable.
