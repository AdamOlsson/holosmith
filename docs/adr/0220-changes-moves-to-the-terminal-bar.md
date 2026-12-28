# Changes moves to the terminal bar

**Amended by ADR-0221:** the Box carries Changes only for `stopped` and `error`, not while `starting` (a session
being provisioned, including an image build) or `deleting`.

The session screen drew a full-width Changes button at the top above the terminal (ADR-0067 D1). It was the only
thing between the session screen's top edge and the terminal, and closed it still reserved a row's height and bottom
margin; when opened, it pushed the terminal down and its merge controls sat below the file list, so landing a branch
meant scrolling past the diff. This ADR moves the Changes trigger out of the top of the screen: the **terminal bar**
carries an icon while a live terminal exists, the **Box** carries a compact button when no live terminal exists, the
open **Changes sheet** keeps its folded section above the terminal, and closed Changes occupies no height. The session
screen still draws no header and no **session name** (ADR-0153, ADR-0219).

## D1 — No top toggle; closed Changes takes no space

Remove `.changes-toggle` and the section's top button entirely. The section still lives at the top of the session
screen, above the terminal and between the drain line and the pane's notices, and its `.session-screen > .changes`
flex/scroll rule is unchanged (`flex: 0 1 auto; min-height: 0; overflow-y: auto`). Closed, both the section and its
body carry `hidden`, so the existing `[hidden] { display: none; }` removes its height and bottom margin; the terminal
receives the full column. Open, the body unfolds above the terminal as before.

## D2 — Terminal-bar Changes icon, left of the microphone

While a live terminal exists (`idle` or `running`, the existing `dictationBarVisible` predicate), the terminal bar
carries a new 48 px round icon button immediately left of the dictation microphone. It reuses the microphone's size,
border, circular shape, card background and ink, has an inline SVG branch/compare glyph drawn through `main.ts`'s
existing `Glyph` helper (no icon dependency) and has no visible text. Its accessible name is `CHANGES_LABEL`'s
`Changes` from `copy.ts`, with `aria-controls="changes-body"` and `aria-expanded` synced to the body;
`aria-expanded="true"` highlights the button in the action colour (`.changes-bar-toggle[aria-expanded="true"]`). The
button's id is `changes-bar-toggle`.

`dictation-bar.ts` gains one optional `leading?: HTMLElement` option, appended immediately before the microphone in
`.terminal-bar`; the bar knows nothing about Changes. The microphone no longer carries `margin-left: auto` —
`justify-content: flex-end` keeps the two controls right-aligned as a pair. Disposal removes the dock and the leading
control with it.

## D3 — The Box carries Changes when there is no live terminal

The Box's action row draws two buttons: Resume where `paneText` offers it (the transition table's rule, `stopped`
and `error`), and a compact `.box-changes` button matching the Box's 40 px actions. While a live terminal exists the
terminal bar carries Changes and the Box's action row is hidden; when no live terminal exists (`starting`, `stopped`,
`error`, `deleting`) the Box shows Changes, since the bar is absent. Resume remains visible only where offered, and
the row is visible when at least one of the two is visible. The Box button's id is `changes-box-toggle`, its visible
text is `CHANGES_LABEL`, and it also carries `aria-controls="changes-body"` and a synced `aria-expanded`.

## D4 — One owner for `opened`, and both triggers are the sheet's

`main.ts`'s `changesSection` remains the single owner of the open state and the folded body, and creates both
triggers, returning `triggers: { bar: HTMLButtonElement; box: HTMLButtonElement }`. `sessionScreen` places
`triggers.bar` as the dictation bar's `leading` and `triggers.box` in `.box-actions`; neither screen code nor the
dictation bar knows how the sheet opens. One `setOpened` writes `section.hidden`, `body.hidden` and both triggers'
`aria-expanded`, and on opening clears the notice and calls `load()` as the old toggle did; each trigger click flips
the same state. A state transition that swaps which trigger is shown leaves `aria-expanded` correct on both.

## D5 — The body's order puts merge controls before files

The wrapped body's children are now: the notice, the counts and CI warning, the target picker, the strategy picker,
the Merge button with its disabled reason (the `.changes-actions` group), the conflict block, the file list, the
Unified diff and last the Publish block. Merge controls above the file list and diff mean an operator can land a
branch without scrolling to the bottom of the body; the Publish block stays last because it is the outward-facing
action after the branch is landed.

## D6 — Verification

No browser is in the gate (ADR-0018). `web/test/copy.test.ts` pins `CHANGES_LABEL === "Changes"` and its
six-state `changesBoxVisible` test pins true for `starting`, `stopped`, `error`, `deleting` and false for `idle`,
`running`; `web/test/dictation-bar.test.ts` stubs the DOM and asserts an optional leading control sits immediately
before the microphone, a bar without one has only the microphone, and disposal removes the dock and the leading
control; `web/test/session-screen.test.ts` reads `style.css` and asserts `.changes-toggle` is gone,
`.changes-bar-toggle` is a 48 px round 50%-radius grid in the action colour when `aria-expanded="true"`, `.box-changes`
is 40 px with the Box actions' shape and active colour, `.dictation-mic` no longer has `margin-left`, the terminal bar
stays `justify-content: flex-end`, and the `.session-screen > .changes` flex/scroll rule remains. It also reads
`main.ts` and asserts the body's source order: `body.append` takes `notice`, `counts`, `warning`, `actions`,
`conflict`, `files`, `diff`, `publish`, and `actions.append` takes `targetField`, `strategyField`, `merge`, `reason`.
`scripts/verify.sh`'s
`case_changes_screen` shipped-bundle needle loop names `id="changes-bar-toggle"` and `id="changes-box-toggle"` instead
of the removed `id="changes-toggle"`, and keeps every other sheet needle.

Rejected: keeping a top toggle and only hiding it live (the closed row still costs vertical height and the terminal
still loses it); putting the Changes trigger in a fixed overlay or a menu (the terminal bar is the screen's one
persistent control row and an overlay would cover terminal text); letting `dictation-bar.ts` create or know the
Changes button (the bar remains a generic dock with one leading slot, and the sheet keeps one owner); duplicating the
open state in both triggers or in the Box (two writers would drift `aria-expanded` and `hidden`); leaving the merge
controls below the file list (scrolling to merge is the problem this change solves); showing the session name or
restoring any header (ADR-0153 and ADR-0219 stand).

**Amends ADR-0214:** D1's "The bar holds one microphone button, rightmost" and "No future helper buttons are added"
are amended: the bar holds the Changes icon immediately left of the rightmost microphone while a live terminal
exists. The rest of ADR-0214 D1 — hold semantics, the live draft, notices, the bar's placement and resizing
behavior — stands.
