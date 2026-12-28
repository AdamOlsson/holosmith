# The delete affordance is on the row, behind one dialog

**Amended by ADR-0160 and ADR-0182.** The affordance is still the row's, and it is still behind confirmations; what has
retired is every refusal this record's words were built around. There is no snapshot before a delete and no
`409 unsaved_work`, so `UNSAVED_WORK_NOTICE`, `FORCED_DELETE_LABEL`, the sheet's second request and
`deletedNotice(kept)` are all gone: the 202 carries no `kept`, and the row's sentence is `DELETED_NOTICE` (ADR-0160's
rebuilt app draws it, and the second dialog now counts the branch's commits). **Amended by ADR-0219:** the row's
sentence is `deletedNotice(name)`, naming the session (ADR-0219 D3), rather than the un-named `DELETED_NOTICE`, and the
trash's accessible label is `deleteSessionLabel(name)` rather than one built from the row's id. The decisions below are
kept as the record of what was built and why the affordance is where it is.

The session screen's last section was a `.danger-zone`: a *Delete session* button, an inline `.confirm`, and a
*Delete anyway* button for the refused snapshot. So an operator who wanted to delete a session had to open it first,
and an operator looking at the list — the screen the sessions are actually on — had no way to delete anything at all.
The affordance was in the one place the operator is committed to the session and least likely to want it gone.

This decision moves it: a trash button at the far right of **every row** on the sessions screen, on this machine's
rows and on a peer's alike, behind one confirmation in a pop-up. The request does not change — `DELETE
/api/sessions/<id>`, `?force=true` for the refused snapshot, `sessionPath(host, id)` for a peer's row — so no server
code and no API answer moved with it.

## D1 — the list is the right place, and a button is not the row

An operator deletes what they can see. On the list, a session is one line of facts and a state badge: that is where
"this one is finished with" is decided, and the screen's own footer made a read look like a workspace — opening a
session to delete it is a navigation the operator did not want.

The button is therefore the row's **sibling**, never its child: a `button` inside an `<a>` is invalid nesting, and a
tap meant for the row would open the session (or, worse, a tap meant for the trash would navigate). The row's link
still opens the session, and the trash never navigates — a mis-tap on the row is a read, not a delete. That is the
whole safety argument, and it is why the button is not the row and not a long-press or a swipe.

## D2 — an icon-only button, inline SVG, named for its row

`<button type="button" class="session-delete" aria-label="Delete session <id>" title="Delete session">` holding a
trash glyph drawn as an inline `<svg>` with `stroke="currentColor"` and `aria-hidden="true"`. The app ships no icon
set and this adds no dependency: the glyph is one path in `main.ts`, and `currentColor` is what makes it follow the
row's colour in either theme and under a row's muted opacity.

The `aria-label` carries the row's id because a screen reader would otherwise hear one button called "Delete
session" per row with no way to tell which row it is on — and because it keeps the words "Delete session" in the
shipped bundle, where a case greps for them (D7).

## D3 — the confirmation is a native `<dialog>`, one per page

`showModal()` gives the backdrop, the focus trap, Escape and the top layer with no CSS stack and no dependency. The
alternative — the inline `.confirm` inside the row's `li` — reflows a phone's list, has no room for the refused
snapshot's sentence, and gives nothing back.

One element is created lazily on first use and reused, and the row it was opened for is held in the element's
`dataset` (`session`, `host`), because `main.ts` keeps no state beyond the DOM (ADR-0017) and a `dataset` is how a
row already carries its identity. Every open resets the element to the question state, so nothing the last open left
— a refusal notice, a visible *Delete anyway*, a disabled pair — can survive into the next one.

*Cancel* is the default focus, not *Delete*: a destructive default is the wrong thing under a thumb on a phone.
*Cancel* and Escape both close it and clear the `dataset`, and nothing is requested until *Delete* is pressed.

`<dialog>` needs Safari 15.4+. The fallback, if that floor is ever unacceptable, is a `div role="alertdialog"`
with a manual focus trap — the rest of the design does not change. That is a review question and not a silent
choice, and no other browser on the supported list is close to the floor.

## D4 — the words are `transcript.ts` rules

`DELETE_QUESTION`, `DELETE_LABEL`, `CANCEL_LABEL` and `deleteSessionLabel(id)` join `deletedNotice`,
`UNSAVED_WORK_NOTICE` and `FORCED_DELETE_LABEL`, because `npm test` is the only gate that can read a word: `main.ts`
has no harness, and `web/test/` has no DOM and must not grow one.

The question gained a clause. A row on the list can be `running`, and the delete flow ends the turn before it
removes anything (ADR-0023), so it now reads: *"Delete this session? A running turn is ended, its container and its
worktree are removed, and uncommitted work is snapshotted first."* The order is the request's own. One sentence,
one test.

## D5 — after the 202 the row is patched from the answer and stays until the next read

The answer carries the row (`deleting`) and `kept`. The state span is written by `patchRowState`, the same function
a `session.status` frame goes through — extracted so a frame and an answer cannot say different things, the way
`stoppedDetail` already serves the row's build and its patch — the trash is hidden with the state, the row's stream
is closed (the server already treats `deleting` as not live), and `deletedNotice(kept)` is written into the row under
its meta line.

The list is **not** re-read. A reload is the honest way to see a finished teardown's row gone. Removing the row on
the 202 was the alternative, and it loses the recovery sentence's home while telling the operator the teardown
finished when it has only been accepted. The counts line is the last read's, so it is stale until reload — the
row's own `deleting` badge is what the operator sees in the meantime.

**Amended by ADR-0181:** a navigation away and back re-reads the list, so a reload is one way and no longer the only one.

## D6 — the trash is on every row, `deleting` excepted

A `stopped` session is deletable (the daily expiry deletes exactly those), a `running` one is deletable because the
flow ends its turn itself, and a peer's row is deletable because the hub forwards the same `DELETE` route the
session screen already used (ADR-0074) — the row's `dataset.host` is what `sessionPath(host, id)` needs. The one
excluded state is `deleting`, whose transition table has no way out (ADR-0023). `patchRowState` is what enforces it,
so a row that becomes `deleting` on another page's frame loses its button too.

## D7 — the session screen loses the section, and no gate case is added

`deleteSection`, its `deleted` state reader, and its `.danger-zone` rule are gone; `showState`'s comment no longer
counts the delete affordance as a reader, and the screen keeps drawing `deleting` from its badge like any other
state. `.confirm`/`.question` stay: the host card and the publish step draw them.

`case_delete_keeps/page` greps the **served** bundle for four strings and all four survive — the trash's
`aria-label` and title, `FORCED_DELETE_LABEL`, and `deletedNotice`'s two halves — so no needle is added. A needle
would prove presence and not placement, which is the mistake this decision exists to correct in the other direction.

## D8 — the ADR-0023 sentence is superseded, and why

ADR-0023's "No UI" paragraph deferred the affordance with a reason: *"A page that fired this request from a row
would be the mis-tap the story's own 'as/so that' is about."* That sentence is superseded.

The request is fired by a **button that is not the row's link**, behind exactly the confirmation ADR-0023 named as
the condition for having a UI at all, and behind the "the snapshot failed — delete anyway?" path it also named. A
mis-tap on the row is still a read: the row's link is what occupies the row's width, and the trash is a 2.5rem
target at its far edge, outside the link. What ADR-0023 was protecting — that a destructive request cannot be fired
by the gesture that reads — is what D1 keeps, on the screen where the sessions actually are.

## What is not measured

`npm test` proves the words and the labels. The gate proves the shipped bundle carries them and that the session
screen no longer draws the section, and the API's delete round trip is unchanged and already measured.

Nothing proves the **dialog works**: `web/test/` has no DOM by rule, so no case can open one, trap focus in it, or
press Escape. One manual browser pass is owed, and it is stated here so it is not mistaken for a green gate: open
the dialog from a row, Cancel, Escape, delete an idle session and read the `kept` sentence on the row, delete a
session with uncommitted work and take *Delete anyway*, delete a peer's row through the hub, and check a phone
viewport for the hit area and for the dialog against the keyboard.

One risk is accepted with that pass: the row is a link and the button is beside it, and the only silent violation
would be a tap that navigates instead of opening the dialog.
