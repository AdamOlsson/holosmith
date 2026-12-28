# A session name is derived from its id

The app labels a session by a human-readable name rather than its 16-hex id or its project's name. The name is
computed deterministically from the id in `web/src/session-name.ts`; it is never stored, and no database column,
API field, route or broker behavior changes. Existing sessions therefore gain a name with no migration.

## D1 — Deterministic derivation, private word lists

`web/src/session-name.ts` exports only `sessionName(id: string): string`. It hashes the id with FNV-1a over its code
units and uses three disjoint byte ranges to pick an adjective from a curated list of 64, a noun from a curated list
of 64, and a two-hex suffix: `<adjective>-<noun>-<xx>`, e.g. `brisk-otter-3f`. The hash and both word lists stay
private so no caller can spell a second derivation. The name is lowercase, hyphenated, immutable for the session's
life, and computed on read in the browser; the session's id remains its identity everywhere else (branch, container,
worktree, data directory, routes).

`web/test/session-name.test.ts` pins exact names and lengths for fixed 16-hex ids. Changing a word list or the hash
changes existing sessions' names, so the snapshots force that to be a deliberate act rather than an accidental rename.

## D2 — A row's layout and the dropped machine label

A sessions-screen row shows the session name on its first line and one mono meta line under it:
`<project> · <state> · <age>` (`copy.ts`'s `rowMeta(project, state, at, now)`). The machine's name is no longer a
row fact: `machineLabel` is removed, rows carry no `dataset.machine`, and `rowMeta` no longer takes a machine
argument. `GET /api/health` still answers `machine_name` for callers that need it.

The meta line's `title` is the exact local timestamp of the last activity, `last active YYYY-MM-DD HH:mm:ss`
(`lastActiveTitle(at)`), formatted from the local `Date` getters with no locale-dependent `toLocaleString`. A row
status patch rebuilds both the meta text and its title, using the same effective last-active instant it writes to the
meta line.

## D3 — Human copy names the session

The delete sheet, the commits confirmation, the post-delete row notice, the resume failure dialog and the two
accessible labels take the session name instead of the project or id: `deleteQuestion(name)`,
`commitsQuestion(name, commits)`, `deletedNotice(name)`, `deleteSessionLabel(name)`, `resumeSessionLabel(name)` and
`resumeFailure({ name, ... })`. The shipped bundle still carries the strings `Delete session`, `Keep session`,
`Delete this session's commits?`, `Delete commits too`, `only the session's record was kept` and `along with any
uncommitted work in it`, which the delete gate greps for.

## D4 — The browser tab carries the name; the session screen does not

The document title is `Holosmith` by default (`DEFAULT_DOCUMENT_TITLE`). While a session screen is drawn after its
read succeeds, `document.title` is `sessionDocumentTitle(name, project)` — `<name> · <project>` — and the screen's
disposer restores `Holosmith` when the operator leaves. The session name is deliberately **not** drawn as visible
chrome on the session screen: ADR-0153's header removal stands, and the tab title is where the name lives there.

## D5 — Tradeoffs and limits

The 64 × 64 word pairs and 256 suffixes give 1,048,576 possible names, so a collision is possible at large session
counts and is not surfaced or resolved; it is a label, not an identity, and the 16-hex id remains the identity for
every route and operation. The hash is not cryptographic and is not treated as a security boundary: it exists to look
stable and varied, not to defend anything. There is no rename operation, no stored name and no server-side name
lookup; every screen derives the same name locally from the id. The proof is `cd web && npm test && npm run build`
with no browser, since the rule is pure and its call sites are wired in `main.ts` and checked by the TypeScript build.
