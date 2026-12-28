# Changes is not offered while provisioning

ADR-0220 D3 put the Changes trigger in the Box whenever no live terminal existed, including `starting` and
`deleting`. A newly launched session whose project image is still building is `starting`; its Box therefore showed a
plain Changes button on the screen that otherwise only says the session is being provisioned. `STARTING_NOTICE` and
`DELETING_NOTICE` already establish that neither state offers an action, and neither has a worktree to inspect.

## D1 — The Box offers Changes only in the recorded states

`changesBoxVisible(state)` is true only for `stopped` and `error` — the two states whose container is gone but whose
record the route may still serve and where Resume is offered. It is false for `starting`, `idle`, `running` and
`deleting`. The terminal-bar icon still carries Changes while a live terminal exists (`idle`, `running`), and the
Box's `.box-changes` button remains for a stopped or failed session with a branch to review. The Box action row is
hidden when neither Resume nor Changes is visible, so provisioning and deleting show only the state sentence.

## D2 — Verification

`web/test/copy.test.ts`'s six-state `changesBoxVisible` test pins true for `stopped` and `error` and false for
`starting`, `idle`, `running` and `deleting`. The shipped-bundle needle for `id="changes-box-toggle"` stays because
the element still exists for the recorded states.

Rejected: removing the Box trigger entirely (a stopped or failed session would lose its only access to Changes while
its terminal bar is absent); keeping it for `starting` (a provisioning screen offers no action and the session has no
worktree yet).
