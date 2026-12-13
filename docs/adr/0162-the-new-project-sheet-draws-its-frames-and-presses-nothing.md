# The new-project sheet draws its frames, and its press requests nothing

ADR-0160 D5 left the sessions bar's `New project` drawn and inert, because a project is created by a command that
clones (`holosmith project add <url>`) and this build has no route behind the button. A design followed that drew the
flow's sheet in three frames — empty with the name focused, filled with an optional address, and a name refused beside
the field it is about — and the frames are worth having on the screen before the route exists, because the shape is what
an operator judges the flow by. So the button opens a third sheet, and **the sheet is graphics and nothing else**: the
press makes no request, writes no row and closes nothing.

## D1 — A third sheet, and it is the design's

`openProjectSheet` is `main.ts`'s, drawn in the same shape as the two sheets beside it: a native `<dialog>` with
`showModal()`, so the focus trap, Escape, the top layer and the tap on the backdrop are the platform's. Its words are
`copy.ts`'s (`NEW_PROJECT_TITLE`, the two placeholders, and the two rules below), so `npm test` can read them without a
browser; its markup is the sheet's, so the gate reads it out of the served bundle.

**The one difference from the create sheet is where the focus starts.** That sheet focuses itself, because a dialog that
takes focus is what a screen reader announces. This one focuses its name field, because the design's first frame is the
field ringed with the keyboard already up.

## D2 — The one rule the page can answer, and the sentence it draws

The design's third frame is a name **the machine refused** — "already exists under the projects root" — which is a fact
the page cannot know before it asks, and the route that would answer is the one this build does not have.

**So the shape is implemented and the rule is the page's copy of the machine's.** `projectNameRefusal` asks the one
question a page can answer with no round trip: the one `projects.rs`'s `name_is_valid` already owns, because the
checkout lands at `projects/<name>` and the name is therefore one path segment — 1 to 255 characters of letters, digits,
dot, underscore and dash, and not `.` or `..`, the two segments that leave the projects root while being spelled like a
name, nor the reserved `.worktrees`, the directory every session's worktree lives in. The sentence is `project add`'s
own, less the value it names (the field is already showing it) and the markdown a terminal reads and a phone does
not; the comment beside it names `projects.rs` as the rule's owner, and a `bad_project` answer from the route this
press will call is what replaces it.

**The field's value is the name, untrimmed.** Trimming would accept `" atlas"` — which `name_is_valid` refuses — and
print `projects/atlas` for a directory the machine would never create, so the hint quotes exactly what was typed and
the rule is asked of exactly that.

**An empty name is not a refusal** — the press is off until a character is typed, which is the design's frame one — so
the red sentence only ever answers a name that was typed and pressed.

**The refusal is drawn beside the field, as the design draws it**: the well turns `--danger-button`, the sentence sits
under it in the same ink, and the sheet grows rather than the sentence moving the button. Typing again takes it away,
because a sentence about a name the operator has already changed is a sentence about nothing: `clear` empties the node
as well as hiding it, since `aria-describedby` names it for the field's whole life and a hidden node still describes
what it holds. The pill beside the address is a description too — it is the only place the form says the field may stay
empty — so `aria-describedby` names the pill and the hint, in that order.

**The press is off, not hidden**, until there is a name: `.button-primary:disabled`'s half-strength is the design's
`o(0.5)`, and a button that appeared would be a layout that moves under the thumb. Nothing else happens on that press —
a `null` from `projectNameRefusal` returns, and the route that would turn this sheet into a create is what a later
build adds.

## D3 — A well's ring is `:focus`, not `:focus-visible`

`.well` is the sheet's text control — 44 pixels, one line, the paper well, `--ink` for typed text and `--ink-faint` for
the placeholder, the mono face for the address because a URL is a machine fact.

**Its ring is drawn on `:focus` while the rest of the app's is on `:focus-visible`** (the `:root` block's one rule).
`:focus-visible` is a heuristic about *how* a control was focused, and this sheet focuses its own field with a script:
Chromium answers `false` for that focus and for a pointer's, so the design's first frame — the ring, drawn around the
name as the sheet opens — would have been the one frame shipped without one. A text field is focused only when it is
about to be typed in, whichever hand did it, so the ring belongs to the state and not to the history. The global
`:focus-visible` rule still covers a keyboard's way through the pickers and the two buttons.

## D4 — What the gate measures

The bundle needles follow the app, as ADR-0160 D5 says they do: `case_pwa` and `case_computers`' §9 now require
`id="new-project"` in the served bundle, beside `id="new-session"` and `id="delete-dialog"`. `npm test` carries the
sheet's words (its title against the create sheet's, and both placeholders) and both rules — the sentence that follows
the name and the refusal's one path segment — which is the half a gate with no browser can see.

**Not measured, and it should be said**: that the refusal is *reachable* is `main.ts`'s, and no case presses a button.
The sheet was checked against the design by hand, frame by frame, in a headless browser — the ring on open, the sentence
following the name, the red well and the sentence under it — and that check is not part of any gate.
