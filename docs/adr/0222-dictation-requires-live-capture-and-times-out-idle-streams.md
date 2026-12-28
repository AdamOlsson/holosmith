# Dictation requires live capture and times out idle streams

ADR-0214 made dictation a fixed local service behind a hold-to-talk terminal bar, and ADR-0217 added cues and a top
indicator for its `listening` phase. Four cases still let a dead or ending hold be misreported: a press could reach
`listening` with a muted or ended microphone track, a suspended capture context or no audio chunks at all; lost
pointer capture cancelled a hold the operator still intended, where release-anywhere commits; a fixed RMS threshold
dropped quiet speech; and a listening socket that went silent kept the one machine-wide hold until the 300 s maximum.
This ADR requires verified live capture, commits on lost pointer capture, replaces the fixed energy threshold with an
adaptive integer floor, and gives a listening stream a 30 s inbound read-idle timeout. It adds no config key, Compose,
schema, sanitizer, dictation-service or notice-copy change; the protocol gains one error token and one close reason.

## D1 — `listening` requires verified live capture

`prepareMicrophone().start()` attaches `ended` and `mute` listeners to every captured track and a `statechange`
listener to the capture `AudioContext`. `start()` rejects with `MicrophoneError("failed")` — stopping the tracks and
closing the context — when the context is not `running` or a track is already `ended` or `muted`. `listening` is
entered only when the socket is open, `AudioPreparation.start()` resolves and that liveness check has passed. A track
`ended`/`mute` or a context `statechange` away from `running` reports loss at most once per capture, never after
`stop()` or after a first report.

The controller ends the current hold on capture loss while `connecting` or `listening`: it stops capture, closes the
socket without a stop frame, discards the draft, returns to `idle`, sets `DICTATION_FAILED_NOTICE` and refreshes
status. Loss during `stopping` is ignored so the final inference still lands, and loss after `dispose()` is ignored. A
late `start()` result or late chunk after loss is ignored, and a later press is accepted.

A no-chunk watchdog guards the other half of live capture. `DICTATION_CAPTURE_STALL_MS = 1500` is armed once on
entering `listening`; each tick re-arms for another interval only if a non-empty chunk arrived since the previous tick,
and the timer is cleared on leaving `listening` or on `dispose()`. A live AudioWorklet posts blocks continuously,
silence included, so an empty stream means a dead track or suspended transport rather than a speech pause; silent
non-empty PCM keeps the hold alive. With that tick schedule a stalled stream ends between 1.5 s and 3.0 s after its
last non-empty chunk. On a stall the controller flushes nothing, stops capture, closes without a stop frame, shows
`DICTATION_FAILED_NOTICE` and refreshes status.

A release with no captured audio now ends the hold with `DICTATION_EMPTY_NOTICE` and a status refresh instead of doing
nothing. The notice text already exists and no new copy string is added.

## D2 — Lost pointer capture commits; stale capture is cleared

`lostpointercapture` is now a release, not a cancellation. The bar detaches the active pointer without calling
`releasePointerCapture` again — the platform has already released it — and calls `controller.release()`, which flushes
any captured audio and sends the stop frame into `stopping`; a zero-byte release uses D1's empty-notice ending, and a
release while still `connecting` closes the pending hold cleanly. A press whose platform capture ends early (for
example an OS gesture or interruption) is therefore treated as the release the operator intended.

`pointercancel`, `blur`, `visibilitychange` to hidden and `pagehide` still cancel and discard. Pointer capture is
actively released and the pointer state cleared by one helper (`releaseActivePointer`) on cancellation, when the bar
is hidden by `setLive(false)` and on `dispose()`; `pointerup` releases capture once and detaches, while
`lostpointercapture` detaches without a second release. Clearing the active pointer lets a later press be accepted
rather than refused as still held.

## D3 — Adaptive integer energy VAD

`SPEECH_RMS_S16 = 500` is replaced by an adaptive integer gate. A frame's RMS is `isqrt` of its mean squared sample
amplitude (`u32`, no floating point). A frame counts as speech when its RMS is at least
`max(SPEECH_RMS_MIN_S16, noise_rms.saturating_add(NOISE_MARGIN_RMS_S16))`, with `SPEECH_RMS_MIN_S16 = 128` and
`NOISE_MARGIN_RMS_S16 = 40`. The gate never falls below 128 and rises with learned device noise.

`Vad` carries a learned `noise_rms`, starting at 0. A frame is classified against the current floor first; only a
non-speech frame that arrives while no segment is active smooths the floor,
`noise_rms = (noise_rms * (NOISE_SMOOTH_FRAMES - 1) + rms) / NOISE_SMOOTH_FRAMES` with `NOISE_SMOOTH_FRAMES = 8`.
Speech frames and trailing silence inside an active segment leave the floor unchanged, so a segment's own trailing
silence does not lower the gate and let steady ambient noise reopen a segment. Segmentation timing (`MIN_SPEECH_FRAMES`,
`SILENCE_GAP_FRAMES`, the hard cut and partial scheduling) is unchanged.

## D4 — A listening stream has a 30 s inbound read-idle timeout

`DictationLimits` gains `idle_timeout`, defaulting to `IDLE_TIMEOUT = 30 s`; tests shorten it per run. The stream
driver starts an idle timer beside the max-hold timer and selects it only while `Session::listening()`. Inbound binary
audio and Ping/Pong frames reset the timer while listening; text stop moves the session into `stopping`, where the
guarded timer never fires, so a stopping final inference is protected. A live browser AudioWorklet posts PCM blocks
continuously, so 30 s with no inbound frame on a listening stream is a dead client or transport, not a pause in speech.

On expiry, `Session::on_idle_timeout()` acts only in `Phase::Listening`: it emits `{"error":"idle_timeout"}`
(`ERROR_IDLE_TIMEOUT`), closes with `CLOSE_CODE_ERROR` (1011) and reason `"dictation idle timeout"`
(`CLOSE_REASON_IDLE_TIMEOUT`), clears session state, and the stream driver aborts any in-flight partial inference and
releases the machine-wide hold instead of waiting for the 300 s max hold. A refused concurrent stream stays 409 busy
until the idle stream releases, then accepts the next. `on_idle_timeout()` is a no-op outside `listening`, including
`stopping` and closed.

The browser receives `idle_timeout` on the existing `{"error"}` frame; `dictationErrorNotice` maps any
non-`unavailable` token to `DICTATION_FAILED_NOTICE`, and the existing error-frame path ends the hold and refreshes
status. No new copy string is added.

## D5 — Verification

Pure node tests in `web/test/` add 17 tests and extend two existing ones over stubbed browser APIs:

- `dictation-audio.test.ts` (3): track end/mute and a context leaving `running` report loss once; a `statechange`
  while the context remains `running` is not loss and `stop()` removes every listener; `start()` rejects `failed` when
  the context is not running or a track is muted or ended.
- `dictation-client.test.ts` (7 new plus 1 amended): release with no captured audio closes without stop, shows the
  empty notice and refreshes status; the no-chunk watchdog ends `listening` with the failure notice and accepts a new
  press; silent PCM keeps the hold alive across watchdog checks; adapter loss during `connecting`, `listening`,
  `stopping` and after `dispose()` behaves as D1 requires; `dispose()` clears the watchdog; and a throwing terminal
  insertion still ends the hold with the terminal-gone notice.
- `dictation-bar.test.ts` (7 new plus 1 amended): a zero-audio release hides the overlay, cues stop, shows the empty
  notice and refreshes; track or context loss and the stall watchdog end `listening`, hide the overlay, cue stop and
  close without a stop frame; `lostpointercapture` commits captured audio, empties a zero-byte hold through release
  once and closes a `connecting` hold once; and `setLive(false)` or `dispose()` releases pointer capture and a later
  press is accepted.

Rust adds 16 tests:

- `crates/holosmith-controller/src/dictation/vad.rs` (7 unit tests): adaptive threshold boundary at zero and learned
  floor; integer RMS at the boundary over alternating and constant samples; steady low noise never opens a segment;
  quiet speech opens and closes; speech over learned noise opens and closes; the learned floor survives trailing
  silence inside an active segment; and a short quiet burst is discarded.
- `crates/holosmith-controller/src/dictation/session.rs` (3 unit tests): quiet speech reaches the first partial and
  final; idle timeout emits `idle_timeout` and a 1011 close, clears session state and ignores later effects; and idle
  timeout is ignored in `stopping` and closed.
- `crates/holosmith-controller/tests/dictation.rs` (6 integration tests over a fake service): quiet speech produces
  partial and final; an idle open socket times out, releases the hold and keeps 409 busy refused until then; binary
  audio resets the idle timer; Ping and Pong reset the idle timer; idle timeout does not abort a stopping final
  inference; and idle timeout aborts an in-flight partial and releases the hold.

No `scripts/verify.sh` case is added: the gate has no browser (ADR-0018's rule) and the controller and node tests are
the measured layers. The browser facts below remain manual.

## D6 — Rejected alternatives

- **Keeping the fixed RMS 500 threshold.** Quiet speech around RMS 150–250 never opened a segment and was silently
  dropped, while one fixed number could not adapt to a device's noise floor. The adaptive integer gate keeps quiet
  speech above the 128 minimum while lifting above learned ambient noise.
- **Trusting `listening` without checking capture liveness.** The phase was entered from socket open plus a resolved
  `start()` even if a track was muted or ended or the context suspended, and a stalled stream was invisible until
  release; the operator saw listening feedback and held the machine-wide hold while nothing arrived. Track/context
  listeners and the watchdog end a dead hold at the capture boundary.
- **Cancelling on `lostpointercapture`.** Platforms can release capture while the press is still intentional (a system
  gesture, notification or touch interruption), and ADR-0214 D1 says release anywhere commits. Treating capture loss
  as release commits; explicit pointer cancel, blur, visibility loss and pagehide still cancel and discard.
- **Waiting for the 300 s maximum hold to reap a dead stream.** An open listening socket with no client traffic
  blocked every other hold on the machine for up to five minutes. A live browser posts PCM continuously, so 30 s
  without an inbound frame is a dead connection; a read-idle timeout releases the hold promptly while leaving a
  stopping final inference alone.
- **A new browser heartbeat protocol.** The protocol already carries continuous binary audio and WebSocket Ping/Pong
  frames; an application heartbeat would add frames, state and compatibility surface to detect a condition binary
  silence already proves. Binary audio and Ping/Pong reset the existing timer, and the browser needs no new frame.
- **Distinct copy for `idle_timeout`.** `dictationErrorNotice` already maps an unknown error token to
  `DICTATION_FAILED_NOTICE`, which tells the operator dictation failed and nothing was inserted and refreshes status;
  a new string adds copy surface without a different operator action.

## Consequences

- **One protocol addition, no config or service change.** Server frames remain text-only `partial`, `final` and
  `error`; `idle_timeout` is a new error token and `dictation idle timeout` a new 1011 close reason. `DictationLimits`
  gains `idle_timeout`, defaulting to 30 s; `[dictation]` still has only `enabled`, `language` and `gpu`. No Compose,
  schema, sanitizer or dictation-service change is made, and no new notice copy is added.
- **Dead or stalled holds end promptly and release the one machine-wide hold.** Capture loss, the no-chunk watchdog
  and the server's idle timeout all leave `listening`, close without a stop frame and let the next press or stream
  proceed; loss during `stopping` and expiry while `stopping` never discard a final.
- **The browser-only facts stay manual.** Node tests stub tracks, contexts and timers, and controller tests use
  synthetic tones, so real device behavior is listed below.

## What this does not measure

- **Real microphone and audio-context failures.** Node tests stub tracks, contexts and timers; whether a real device
  fires `mute` when hardware or the OS mutes a microphone, whether its `readyState` reports ended, and whether an
  `AudioContext` suspends or resumes on calls and route changes are browser and device facts.
- **The watchdog's real timing.** Under background-tab timer throttling the 1.5 s tick may run later than wall-clock
  1.5 s; node tests drive a fake timer and prove the schedule, not browser throttling.
- **Pointer-capture loss across OS touch interruptions.** DOM tests dispatch `lostpointercapture` synthetically;
  whether a system gesture, notification or incoming call releases capture while the press is still intended is a
  browser and OS fact.
- **The 30 s read-idle timeout over a real network.** Controller tests shorten `idle_timeout` over a loopback socket;
  real phone browsers, tab suspension, network handoff and proxy idle behavior exercise the 30 s default only by hand.
- **Adaptive VAD against real device noise and speech.** Rust tests use synthetic constant and alternating tones;
  threshold tuning for a real microphone, room noise and quiet speakers remains a hands-on check.

**Amends ADR-0214 and ADR-0217:** ADR-0214 D1's hold semantics change (lost pointer capture releases and commits;
pointer cancel, blur, visibility loss and pagehide still cancel; zero-audio release shows the empty notice and
refreshes; capture is released and cleared on cancel, hide and dispose), D4's energy VAD is the adaptive integer gate
and a listening stream has the 30 s read-idle timeout, and D6's verification gains the new node and controller
coverage. ADR-0217 D1's `listening` exits and cancellation paths change accordingly, and D4's node and DOM tests
extend for capture loss, the stall watchdog and `lostpointercapture` commit paths. The rest of ADR-0214 (D2, D3, D5 and
the unchanged parts of D1, D4 and D6) and of ADR-0217 (D2, D3, D5 and the unchanged parts of D1 and D4) stands.
