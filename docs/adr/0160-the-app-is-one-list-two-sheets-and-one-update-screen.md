# The app is one list, two sheets and one update screen

**Amended by ADR-0210:** the one column is the phone's width. On a precise-pointer desktop the **session screen** is
instead a centred column of at most 120 cells at a 13 px cell; the sessions screen, the Update screen, the sheets and
the seed keep `--column: 27.5rem`.

The app shipped four screens behind a text nav: Sessions (a heading per machine, a four-line row per session, an
inline new-session form), Computers (a card per registry row, with a registration form), Service (a promotion's button
and log), and a session's terminal. A set of phone designs was drawn for it and this is the app rebuilt to them: one
dark surface, one flat list, two bottom sheets, and the update screen where Service was. The work is visual and
structural — no route, no table and no script changed — but it decided a screen away, so it is recorded here.

## D1 — Three screens, and the gear is the only navigation

The **sessions screen** is `/`: the app bar (the mark, the wordmark, the version this machine runs, the gear), an
`Sessions` eyebrow, the flat list, and a bottom bar with `New project` and `Add MCP` above `New session`.

**The Computers screen is gone.** Its subject — the host registry — is still the API's and still what the sessions
screen reads to find a peer's rows (`GET /api/hosts`), and a session on a peer is still a row and a terminal. What is
retired is the screen: register, remove and force-remove were the CLI's (`holosmith host`), and the screen's three
sentences about reach, skew and what a machine that forwards nothing can read were a second telling of facts the
sessions screen draws where they bite. Nothing else read them, so `copy.ts` lost `COMPUTERS_INTRO`, `reachText`,
`lastCheckText`, `skewNote`, `forwardingNote`, `hostFailure`, `hostForceOffered`, `sessionCounts` and the host-form
labels with the screen.

**Service is the Update screen, at `/update`, reached from the gear's one item.** The word changes and nothing else
does: the machine and `scripts/deploy.sh` still call it a promotion, and `service.ts`'s own identifiers say so; every
sentence an operator reads says "update" (`UPDATE_LABEL`, `UPDATE_HELP`, `UPDATE_NOTE`, `UPDATE_FOOT`, `UPDATE_HUB`,
`UPDATE_DRAINING`, `UPDATE_RUNNING`, the three status lines). The screen keeps ADR-0158's shape — the candidate, one
button, one status line, the ending's `detail`, the log's last lines while a run is going — under the design's two
cards: `Running here` (the version, the role, the uptime) and `Candidate` (the line, then the checkout with its mark).
The footer's sentence is the run's state's, because "the page reads the log until it ends" is the question a reader has
only while it does.

**The session's terminal is untouched**, app bar included: no header, no back link, a left-edge swipe, the pane filling
the column (ADR-0153). The designs draw no session screen, and a bar above a grid of cells costs the pane a row.

**Amended on the navigation, by ADR-0181.** "The gear is the only navigation" became "the gear and the mark" (ADR-0161
D2), and what a press does changed again since: every press — the bar, the gear's item, a row, the back swipe, and
back/forward — is drawn by the page rather than loaded, so the three screens are also the three addresses
`screens.ts`'s `screenFor` knows. What this point decided about the gear and the mark — the two controls in the bar, and
which screen each leads to — is untouched; what changed is that a press on either is the page's draw and not a load.

## D2 — One dark surface, and the faces are files the binary serves

The palette is the design's: `#00021c` paper, `#0a1130` card, `#1b2547` line, `#e8edfb` ink, `#98a5c8` and `#6b7799`
the two dimmer inks, `#0e7efd` the action. **Light mode is dropped** — `color-scheme: dark` and one set of values,
because the design is one surface and a light twin of it would be a second design nobody drew. The terminal's eighteen
colours are still `:root` properties derived from that palette, so a pane and the list around it are still one product
and one mapping exists (`terminal.ts`).

**Three faces are vendored under `web/public/fonts`, latin subset, five files:** Manrope 600/700 for names and
headings, Inter 400/600 for prose and buttons, JetBrains Mono 400 for the machine's own facts. They are files and not an
npm package or a CDN: the app is served out of the binary and a session has no network, and a dependency would make the
vendored npm cache this project's image carries stale — a rebuild of `hs-holosmith:<digest>` rather than a UI change
(ADR-0127). The same rule is why every glyph is an inline `<svg>` in `main.ts` and not an icon set. `web.rs` already maps
`woff2` to `font/woff2`, so the asset type was the one thing this needed from the server, and it was there.

**The icons and the mark are new.** `images/holosmith_icon.png` is the source: the app bar's 36-pixel tile, the four
manifest icons (the maskable one with the mark inside the 80% safe zone), and `favicon-32.png`. `favicon.svg` is gone and
`http_contract`'s "a shipped asset is served with its content type" now measures `/icons/icon-192.png` — a shipped file
that is not the shell, and the `png` arm of the content-type map rather than the `svg` one.

## D3 — A row is one line, and its mark means nothing

A row is the project's name over `machine · state · age` in the mono face, with a mark and the trash. **The mark's
colour says nothing about the state**: five colours are handed out by a hash of the session's id, so two sessions are
told apart at a glance and the state reaches the reader as the word in the line. A hash rather than the row's index,
because a row's place moves when another session is created and a colour that moved under the operator would be a
second signal pretending to be the first.

**Amended by ADR-0219 D2.** A row is the derived **session name** over `<project> · <state> · <age>` in the mono face:
the machine's name is gone from the row (`machineLabel` is removed, rows carry no `dataset.machine`, and `rowMeta`
takes the project rather than a machine), so the flat list below no longer names a machine per row, and the row's
`title` is the exact local last-active timestamp (`lastActiveTitle`). The mark's colour rule and the trash are
unchanged.

**What the four-line row carried and this one does not:** the session's id, its model, the provisioning step, the
retention countdown, the stopped-reason sentence, and the Resume button. Resume is the session screen's box (ADR-0145),
which is where a session without a terminal is a screenful of one sentence and its action; a delete is still the row's
button. `expiryText`, `stoppedDetail`, `NO_DETAIL`'s row use, `stateText`, `headline` and `REASON_MAX` left `copy.ts`
with the row — the server still keeps the window and still removes a row the job reaches, and the box still says why a
session stopped (`stoppedNotice`, `paneText`). A stop's reason is the screen's now, not the list's.

The list is **flat**: every row names its own machine, peers' rows are appended after this machine's in the registry's
order (each answer buffered so the order is the registry's and not the network's), and the group headings are gone. A
machine that is away is one sentence under the list, and a machine that forwards nothing is not read at all
(ADR-0074's route exists only where a machine forwards).

## D4 — Two sheets, and the delete has no force path (the button comes back in ADR-0164)

The new-session form and the delete confirmation are bottom sheets: a native `<dialog>` with `showModal()`, so the
focus trap, Escape and the top layer are the platform's, and a tap on the backdrop is the way out with no Cancel
button. Only these two are sheets; the resume-failure dialog and the Changes sheet keep their shapes. **The third sheet
came later**: `New project` opens a sheet of its own, which is graphics with no route behind it (ADR-0162), so "two"
below and in this decision's title is the count this change decided.

**The form is the design's four fields.** `Project` is a picker of the names the list already knows (`projectOptions`),
and `holosmith` when it knows none: a project list of its own is a route this build does not have, and a name the create
refuses is one the operator has not got in front of them anyway. `Model` is one hardcoded id — `deepseek-v4.1-flash`,
the machine's key and the product's pair — because a catalog is a route and a route is not scaffolding. `Thinking` is
three real radios under three pills, `Low`/`Medium`/`High`, defaulting to `Medium` as the design draws it. `Internet
access` is a checkbox and the sentence that says what no tick means. **The machine picker survives the design and is
drawn only when there is more than one machine**: a create names its machine in the path (ADR-0074), so a form with no
picker could only ever create here, and a hub that reaches one peer would have nowhere to create at all.

**Amended: there is no synthetic project and no fallback.** `Project` offers only the real project names the list
knows (`projectOptions`); the `holosmith` option above is gone, and no placeholder takes its place. On a machine with
no projects the bottom bar's `New session` button is disabled, so the sheet cannot be opened; the sheet's `Start
session` is disabled and its submit guarded as a defence, because a disabled button is the gate and the guard is the
second lock. No explanatory text is added: the disabled button is the whole of it. What this point got right and
keeps: a project list of its own is a route this build does not have, and a name the create refuses is one the
operator has not got in front of them anyway.

**The delete sheet is the design's two buttons and one sentence, and the force path is gone from the app.** A delete
refused with `409 unsaved_work` keeps the session and its own sentence is drawn in the sheet; `UNSAVED_WORK_NOTICE`,
`FORCED_DELETE_LABEL` and the second request left with them. The API's `?force=true` is unchanged — the CLI still has
it (wrong — see the note below: no CLI verb sends a forced delete) — but a screen whose one sentence is "this can't be
undone" is not the place to offer it. So the sheet draws the refusal's sentence without its advice: `copy.ts`'s
`unsavedWorkNotice` keeps the machine's own explanation — the work could not be snapshotted, so the session was not
deleted — and drops the clause that names `?force=true`, because the app has no second request while the API's flag
stays the CLI's.

**Superseded on the button, by ADR-0164.** The force is back as the sheet's third button, revealed only by a refusal and
named `Delete anyway`, and `unsavedWorkNotice` now cuts the message at the advice instead of dropping clauses that hold
a `?`. What this point got right and keeps: the question's one sentence is unchanged, and no screen offers a force
before the machine has refused the ordinary request. What it got wrong is the claim that the CLI has `?force=true` — no
CLI verb does, and the documented way past a refusal is the button or a curl (`docs/troubleshooting.md`).

**The button is gone again, and the refusal with it (ADR-0182).** There is no `409 unsaved_work` any more, so there is
nothing for a third button to force: `FORCED_DELETE_LABEL`, `unsavedWorkNotice` and the second request left the app a
second time, and this time no refusal can bring them back. The sheet asks **twice** instead — the confirmation, and a
second dialog that appears iff the branch has commits its base does not (`GET …/commits`) — and the first sentence now
says the worktree's uncommitted work goes with it. What this point got right and keeps for good: the question names the
session and says the request cannot be undone, and a button that discards work is not the thing a thumb finds first.

**Amended on the second dialog's condition, by ADR-0190.** The second dialog no longer appears "iff the branch has
commits its base does not": `GET …/commits` answers `{"ahead": n, "unmerged": n}`, and the dialog appears only when
`unmerged > 0` — commits no existing local `main` or `master` holds — and its sentence names that count ("N commits that
are not on main or master"). A branch whose work already landed in a target is deleted after one confirmation. What this
point got right and keeps: the sheet asks twice, the second question is a different one, and the operator is told before
the press.

**Amended by ADR-0219 D3.** Both dialogs' sentences lead with the session's name: `deleteQuestion(name)` and
`commitsQuestion(name, commits)`, the latter reading "<name> has N commits that are not on main or master. Deleting the
session deletes them too. This can't be undone." — with the singular throughout for one commit. The count and the
condition are unchanged.

## D5 — Two scaffolds that do nothing, and what the gate measures instead

**`Add MCP` is still drawn and inert** — MCP is one machine-level key (`[linear] mcp`), so the button stands where a
route will go and the code says so where it is built. `New project` is no longer inert: it opens the design's drawer,
which draws its three frames and makes no request (ADR-0162). A project is still created by the command that clones
(`holosmith project add <url>`), and the sheet's press is where that route will land.

The gate follows the app rather than the other way round. `case_pwa`'s bundle needles are the screens that exist —
`id="session-list"`, `app-bar`, `id="new-session"`, `id="new-project"`, `id="delete-dialog"`, `id="terminal"`,
`id="box-screen"` — and
`case_computers`' section 9 (which is about the bytes, not the API) now proves the retired address still serves the
app's shell, that the bundle carries the sessions screen, and that **none of the retired screen's ids is in it**. The
delete case greps `Keep session` for the button the forced path used to have, and the expiry case no longer greps a
countdown the page does not draw. `npm test` keeps every sentence that survived, and gains the new rules: the compact
age, the id's mark, the state's word, the row's line, the project list's order, and the sheet's three levels and one
model.
