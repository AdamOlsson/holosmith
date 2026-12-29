# The base image carries Pi's search tools, and Retrospective subagents can slice large JSONL records

Pi's `find` and `grep` tools delegate to `fd` and `rg`, and a session's container has no network to fetch either when
its image lacks one: the tools fail with `fd is not available and could not be downloaded`. Retrospective runs in the
base image and dispatches one subagent per archived session file, but a JSONL record can be a single line over 50 KB,
and Pi's `read` tool caps a line at 50 KB; the read-only subagents also had no shell to slice it.

## D1 — the base image installs pinned `fd-find` and `ripgrep`

`base.Dockerfile` installs Debian's `fd-find` and `ripgrep` at exact package versions pinned in
`compose.yaml`'s `x-build-args` (`HOLOSMITH_FD_FIND_VERSION`, `HOLOSMITH_RIPGREP_VERSION`) and passed as build
arguments. Debian installs `fd-find` as `/usr/bin/fdfind`, so the same layer links `/usr/local/bin/fd` to it. A
project recipe extending the base inherits both, so `docker/Dockerfile` no longer repeats `ripgrep` in its apt line.

`case_images` measures both inside the built base image with `--network none` and as a non-root uid: `fd --version`,
`rg --version`, the `fd` symlink, a file search, and a content search. `tests/images.rs` asserts the pinned package
arguments, the symlink, and the project recipe's inheritance.

## D2 — Retrospective subagents read large records through a staged slicing tool and agent

The controller stages `<pi-home>/agents/retrospective-reviewer.md` and
`<pi-home>/extensions/retrospect-slice/index.js` before each Retrospective run. The extension registers
`read_jsonl_record`: it locates a 1-indexed JSONL record without trusting line length, returns a byte slice from a
0-based offset (default 256 KiB, max 512 KiB), and reports `complete`/`next_offset` so a subagent can call it until a
record of any size has been read completely. The reviewer agent allowlists `read`, `grep`, `find`, `ls`, `bash`, and
`read_jsonl_record`, and loads the extension as its child-only extension so the child has the tool; `bash` remains
available for read-only `dd`/`head`/`tail` slicing.

`prompts/retrospective.md` names the `retrospective-reviewer` agent and tells both the parent and subagent template to
use `read_jsonl_record` for lines over the `read` tool's 50 KB per-line limit until complete. Pi's installed `read` tool
is not patched: it is an upstream package, and the Retrospective has its own staged tool and prompt.

The controller's Retrospective integration test executes the staged extension against a record over 50 KB and asserts
the concatenated slices equal the record; the prompt renderer test asserts the agent name and tool reach the rendered
prompt. The staged files are removed with the staging directory after the run.
