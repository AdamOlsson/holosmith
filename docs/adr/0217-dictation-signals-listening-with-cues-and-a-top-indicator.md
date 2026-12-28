# Dictation signals listening with cues and a top indicator

**Amended by ADR-0222:** D1's `listening` exits and cancellation paths are amended: lost pointer capture is no longer
a cancellation — it releases and commits like pointer-up — and `listening` also ends when a captured track ends or
mutes, the capture context leaves `running`, or the no-chunk watchdog reaches its failing check 1.5 s–3.0 s after the
last non-empty chunk; those capture-loss and stall exits show the failure notice, close without a stop frame, refresh
status and play the stop cue if the start cue fired. A zero-audio release now ends with the empty notice and a status
refresh while its stop cue on leaving `listening` stands. D4's node and DOM tests extend the same stubs for capture
loss, the stall watchdog and `lostpointercapture` commit paths. D2's cues and top indicator, D3's always-on rule, D4's
remaining coverage and D5's rejected alternatives stand.

ADR-0214 gave the live session screen a **terminal bar** with a hold-to-talk microphone and a **live draft**; ADR-0152
had otherwise removed the screen's chrome. The bar shows the hold and the post-release wait, but it does not say when
audio capture actually begins: a press passes through `connecting` while the socket opens and microphone permission
resolves, and a release that captured audio passes through `stopping` until the final, error or socket loss, or a
cancel on pointer cancel, lost pointer capture, blur, visibility loss or pagehide ends the hold. With a thumb over the
bar, a muted phone and eyes off the screen, entering and leaving the actual `listening` phase has no perceptible signal.

This ADR adds always-on feedback on two channels for that phase: a short audio cue and a vibration on its entry and
exit, and a small translucent indicator at the top of the terminal while and only while `listening` is active. It adds
no setting, no layout row and no terminal refit; it narrows ADR-0152's empty-chrome rule only for this transient state
feedback, on the same deliberate-exception terms as ADR-0214's terminal bar.

## D1 — Cues mark the actual `listening` phase edges

`web/src/dictation-client.ts` is the one owner of the four dictation phases — `idle`, `connecting`, `listening` and
`stopping` — and stays so. `DictationView` gains `listening: boolean`, true only in the `listening` phase, with
`processing` remaining the `stopping` view flag, rather than letting the DOM infer capture from `holding`, `processing`
or the button's CSS class.

`listening` is entered only when the socket is open and the microphone's `AudioPreparation.start()` resolves
(`handleAudioResolved`). Pointer down, socket open, the permission request and the whole `connecting` phase are not
listening. `listening` is left on every exit from it: release, whether it flushes captured bytes into `stopping` or
closes with none into `idle`; cancellation on pointer cancel, lost pointer capture, blur, visibility loss or pagehide;
the maximum-hold auto-finalize; an error frame; and socket loss. `dispose()` also leaves `listening`, but it tears the
bar down without a stop cue: the controller suppresses feedback once disposed, and the bar closes the cue context right
after `controller.dispose()`.

The start cue fires once on entering `listening` and the stop cue once on leaving it, through `seam.feedback.start()`
and `seam.feedback.stop()`. A hold that is refused, fails or is released during `connecting` plays neither cue. One
hold plays one start and at most one stop: later partials, the final frame, an error notice, a status refresh or a stop
after leaving `listening` do not replay either. Every exit from `listening` except `dispose()` gets the stop cue,
while a hold that never reached `listening` gets none.

Each edge uses two independent browser cues. Audio is a dedicated Web Audio `AudioContext` for cues, separate from the
capture context, created if needed and resumed synchronously in the press pointer gesture — the transient user
activation the browser's autoplay policy requires; the asynchronous `listening` edge itself may no longer carry it.
Both edges play the same short cue: about 80 ms of an 880 Hz sine with a short attack/release envelope. Vibration is a
30 ms pulse through a feature-detected `navigator.vibrate`, also the same on both edges.

Every cue is best-effort and silent on failure. An absent or throwing cue capability, a rejected `resume()`, an
oscillator that cannot start, unsupported vibration or a device that ignores it never changes the socket, microphone
capture, stop frame, final insertion, phase or notice; the hold proceeds as if the cue were absent. Feedback is an
observation of the state machine, not part of it.

## D2 — The top indicator is a transient overlay shown only while listening

While the same `listening` phase is active, the screen shows one small pill at the top centre of `#app`'s visible page,
not the bare layout viewport: its fixed top adds `var(--screen-visible-top)` and the top safe-area inset, so a notch,
status area or keyboard-panned page does not cover or hide it. The pill contains a circle and three CSS bars. It is
translucent, so terminal text beneath remains readable where it overlaps.

It is an overlay, not a layout row. It sits over the terminal pane with `position: fixed` and the offset above, so
showing and hiding it on each hold does not change the pane's box, refit the terminal grid or reflow scrollback — the
contrast with ADR-0214's `.terminal-dock`, which is deliberately a flex child beneath the pane and does resize the pane.
The pill is non-interactive and carries no content: `pointer-events: none` passes touches and clicks through to what
is beneath, it takes no focus and no keyboard bytes, and it is `aria-hidden="true"` with no live-region role or
announcement. The audio and vibration cues already signal the edges and the terminal stays the screen's content.

It is shown only in `listening` — hidden in `idle`, `connecting` and `stopping`, including while a released hold waits
for transcription with the bar's spinner. Under `prefers-reduced-motion: reduce` its bars are static rather than
animated or hidden. It disappears with the phase and does not restore the header ADR-0153 removed, the key row
ADR-0152 removed or the facts row ADR-0150 removed. It is not the overlay sentence ADR-0149 rejected: that was a
persistent state sentence over the rows, and a sentence drawn over a terminal's rows hides the record it is warning
about; this is instead a non-textual, transient live-capture pill that vanishes with the `listening` phase.

## D3 — The feedback is always on, with no setting

Both cues and the indicator are always on whenever dictation is available and a hold is underway. There is no
`[dictation]` config key, CLI flag, app toggle, cookie or `localStorage` preference, per-device opt-out, or separate
on/off state. ADR-0214 D3's `[dictation]` surface remains `enabled`, `language` and `gpu` only.

A muted device, silent mode, a muted browser tab, an unsupported vibration API, an autoplay refusal or the platform's
own haptics switch are external conditions, not Holosmith preferences; the browser app neither hides a control to mute
feedback nor stores a choice. Feedback is part of knowing that a hold is recording, so there is no mode where capture
runs silently without the indicator and cues being attempted.

## D4 — Verification

Coverage is pure node tests in `web/test/`, with browser APIs stubbed as they are for the rest of the dictation UI.
Client seam tests in `dictation-client.test.ts` drive `dictationController` over a fake seam and assert the start cue
fires once on entering `listening` and the stop cue once on leaving it; no cue on pointer press, socket open,
`connecting`, connecting failure, cancel during `connecting`, partials, the final frame itself or repeated emits while
`stopping`; and a stop cue on each path that leaves `listening` (release, cancel, blur/visibility, maximum hold, error
frame, socket loss) only when the start cue fired; `dispose` tears down without a stop cue and suppresses all later
views and feedback.

DOM adapter tests in `dictation-bar.test.ts` assert the dedicated cue context is created and resumed inside the press
gesture and is distinct from the capture context, the same ~80 ms 880 Hz sine with the short attack/release envelope is
attempted at both edges, vibration is 30 ms and feature-detected, and any throw or missing capability is swallowed
without altering the hold. DOM tests in `dictation-bar.test.ts` assert the indicator is a hidden non-text child of the
dock, shown only for `listening` and hidden on every other exit, with `aria-hidden="true"`, a dot and three bars, and
that showing and hiding it does not call the layout callback. Sheet tests in `session-screen.test.ts` read the
`.dictation-overlay` rule text and assert `position: fixed`, `left: 50%`, a `top` containing
`var(--screen-visible-top` and `env(safe-area-inset-top`, `pointer-events: none`, a translucent `rgb()` background, a
pill `border-radius`, a `dictation-bar-pulse` animation on the bars with an `animation-delay` on each of the three
bars, and a `prefers-reduced-motion: reduce` rule setting `animation: none`.

No `scripts/verify.sh` case is added: the gate has no browser (ADR-0018's rule) and the bundle serves the same app.

## D5 — Rejected alternatives

- **Reusing the capture `AudioContext` for cues.** The capture context belongs to the hold's audio graph and its
  track/worklet teardown; using it for the stop cue would race capture cleanup and couple cue lifetime to microphone
  code. A dedicated cue context is unlocked in the press gesture, can outlive capture stop and leaves the capture path
  untouched.
- **Reserving a layout row above the terminal.** A flex row would mirror `.terminal-dock` at the top: it shrinks the
  pane on every hold and refits the terminal grid and scrollback for transient feedback, and it would restore chrome
  ADR-0152 removed. The overlay leaves the pane unchanged.
- **A bundled audio asset.** A WAV or MP3 under `web/public` costs bytes, a fetch and decode, and an asset to unlock
  for one tone that an oscillator generates inline without a new dependency.
- **A setting or mute toggle.** Always-on is the decision: capture feedback that can be switched off leaves an operator
  unable to tell recording from a dead hold, adds config and storage surface beyond ADR-0214 D3, and duplicates the
  device's own mute controls.
- **Cues on pointer down or `connecting`.** Those moments are only the intent to record: socket open, a busy refusal,
  the permission prompt and microphone start can still fail or be cancelled. Cueing there would confirm a hold that
  captured nothing; `listening` entry is the truthful edge.
- **Distinct start and stop sounds or haptic patterns.** The press/release gesture and the indicator make direction
  unambiguous, and the same short sound and pulse on both edges is one cue path with no extra tuning or asset.
- **Showing the overlay while `stopping`.** The `stopping` wait already has the bar's spinner and disabled microphone,
  reflected by the `processing` view flag; the overlay means capture is live. Keeping it up while the final is awaited
  would claim the microphone is still listening after it stopped and duplicate the spinner state.

## Consequences

- **The change is browser-only.** No Rust, controller, broker, proxy, Compose, config, schema or `scripts/verify.sh`
  change is expected; no new npm package and no audio asset are added. The work lives in the dictation client view and
  seam (`web/src/dictation-client.ts`), the DOM adapter (`web/src/dictation-bar.ts`, which keeps the cue, vibration and
  overlay adapters — no separate `dictation-cue.ts`), `web/src/style.css` and their node tests.
- **`DictationView` gains `listening: boolean`, and `DictationSeam` gains
  `feedback: { start(): void; stop(): void }`.** The state machine remains the single authority for when capture is
  live, calling `feedback.start()` once on entering `listening` and `feedback.stop()` once on leaving it, so the DOM
  and tests cannot drift into a second definition.
- **The terminal bar, live draft, notices, insertion path and server protocols are unchanged.** An unsupported or
  failing cue channel removes only that channel; capture and the indicator proceed.
- **The session screen has one transient overlay while dictation listens.** It may briefly cover the top terminal
  rows; that is accepted to avoid refitting the grid. No lasting chrome or setting is added: ADR-0214's terminal bar
  remains the one persistent control, and ADR-0152's empty-chrome rule stands outside the terminal bar and this
  listening-only feedback.

## What this does not measure

- **No browser has exercised the cues or the indicator.** The gate has no browser (ADR-0018's rule, one screen over),
  and the node tests assert seam calls, attributes and stylesheet rules against stubs, not audio or layout. Audible
  frequency, loudness and latency of the 880 Hz tone; whether it is audible over device mute, silent mode, route
  changes or an autoplay refusal; whether the dedicated context is unlocked on each target browser; vibration support,
  silent-mode suppression and whether a 30 ms pulse is perceptible; and whether the indicator clears a notch, status
  bar and on-screen keyboard, stays legible while translucent over terminal text, or truly passes touches through are
  manual device facts.
- **The overlay's terminal coverage is a judgment.** Whether briefly covering the top rows costs an operator more than
  a pane refit on each hold cannot be measured by a test; the choice follows the no-refit decision. Whether a static
  reduced-motion pill still reads as live feedback is also a visual judgment.
- **Rendered geometry and pointer pass-through are browser facts.** Node tests read the CSS rule text, not rendered
  geometry; `pointer-events: none`, `var(--screen-visible-top)`, safe-area `env()` values and visual viewport placement
  hold only as far as the target browser and PWA shell apply them.
