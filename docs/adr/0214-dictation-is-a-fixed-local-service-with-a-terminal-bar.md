# Dictation is a fixed local service with a terminal bar

**Amended by ADR-0220:** the terminal bar is no longer dictation's alone. While a live terminal exists it carries a
Changes icon immediately left of the still-rightmost microphone; where no live terminal exists the Box carries the
Changes trigger only for `stopped` and `error` (ADR-0221), and the Changes sheet's top toggle is gone. D1's "one microphone button" and "No future helper
buttons" are amended accordingly; hold semantics, the live draft, the overlay and the rest of D1-D6 stand.

**Amended by ADR-0222:** D1's hold semantics are amended: `lostpointercapture` now releases and commits like
pointer-up instead of cancelling, while pointer cancel, blur, visibility loss and pagehide still cancel and discard; a
release with no captured audio now shows `DICTATION_EMPTY_NOTICE` and refreshes status instead of doing nothing; and
pointer capture is released and cleared when a hold is cancelled or the bar is hidden or disposed. D4's energy VAD is
an adaptive integer gate (`SPEECH_RMS_MIN_S16 = 128` plus a 40 RMS margin over a learned noise floor, the floor
smoothed over 8 non-speech frames only while no segment is active), and a listening stream has a 30 s inbound
read-idle timeout that emits `{"error":"idle_timeout"}`, closes with 1011 reason `dictation idle timeout`, resets on
inbound binary audio and Ping/Pong while listening, is disabled while stopping, and releases the machine-wide hold.
D6's verification gains the new capture-liveness, adaptive-VAD, pointer-capture and idle-timeout tests; the gate
cases and the browser facts it lists stand, and the rest of D1-D6 stands.

Dictation adds hold-to-talk speech input to a live session's terminal: a **terminal bar** at the bottom of the
**session screen** records a held utterance in the browser, a fixed machine-wide **dictation service** transcribes it
locally with an operator-provided model, and the released, sanitized text is inserted once through the existing
terminal WebSocket. The bar deliberately reintroduces bottom chrome on the session screen that ADR-0152 removed; the
header removal of ADR-0153 stands and the retired key row does not return (ADR-0149, ADR-0152, ADR-0153).

## D1 — The terminal bar is a deliberate exception to ADR-0152's empty chrome

The session screen gets one persistent **terminal bar** at the bottom of the visual viewport, shown only while a
live terminal exists (`idle` or `running`); it is hidden for `starting`, `stopped`, `error` and `deleting`. It sits
almost flush above the on-screen keyboard when open (the visual viewport's shrink is the keyboard signal, so a
safe-area inset the platform still reports does not keep a home-indicator margin above it) and above the safe area
when closed, and at the bottom of the column on desktop.

The bar holds one microphone button, rightmost, labelled to hold. It is disabled with no explanation when dictation
is off or the service/status is unavailable, with no distinction between off and down. While a released hold waits
for its final transcript, the button is disabled and shows a spinning circle instead of the microphone; it returns to
the microphone once the final, error or socket loss ends that wait. No future helper buttons are
added. A non-interactive **live draft** bubble sits immediately above the bar and shows the latest lines of the
current hold's accumulated partial text; partials never touch the terminal.

Hold semantics are: pointer capture; release anywhere commits; pointer cancel, blur, visibility loss or navigation
cancels and discards; microphone permission is requested on the first press; a hold with no captured audio does
nothing. One hold exists machine-wide and a second stream is refused busy. The server enforces the 300 s maximum
hold and then auto-finalizes and closes with a max-duration notice.

**Why this does not restore ADR-0152's rejected row.** ADR-0152 removed a row that duplicated keys for typing and
took fixed height above a phone keyboard. This is a single voice-input control with draft feedback immediately above
it. It reintroduces bottom chrome knowingly because speech input has no hardware-key substitute. ADR-0153's header
removal and the no-prompt, terminal-only typing rule stay.

## D2 — One fixed service, one operator-provided model, no session reach

`dictation` is a fixed, always-on Compose service and container with its own image, its own bridge network, a
loopback-only publish of `127.0.0.1:8091:8091` and a listener on `0.0.0.0:8091` inside the container. The controller
dials loopback. It is never on the `egress` network or any `agents_<id>` session network; the broker never attaches
it and sessions never reach it. It is not one of the four session **proxy services** and not a project **Companion**.

The speech model is an operator-provided file at the fixed layout path `<data_root>/dictation/model.bin`: the fixed
layout directory is `/var/lib/holosmith/data/dictation`, owned by the operator as `0700` with the model file `0600`.
Compose mounts that directory read-only with `create_host_path: false`, and the directory must exist even while
dictation is disabled. The model is not built into any image and is never downloaded by the service.

The service reads `[dictation]` once at startup and the controller snapshots `enabled` and `gpu` at startup.
Disabled or a missing model leaves the listener up, reports unavailable and starts no worker; enabled with a model
starts the inference worker and loads the model once. An `enabled` or `gpu` change requires `docker compose restart
controller dictation`, while a `language`-only change requires `docker compose restart dictation`. A worker that
cannot start, reports a different compiled backend or dies fails closed and is not respawned or replaced by a CPU
worker.

The service shape is fixed: 2 CPUs, 2 inference threads, no memory cap, one in-flight inference, `cap_drop: [ALL]`,
`no-new-privileges:true`, run as `HOLOSMITH_UID:HOLOSMITH_GID` (plus GPU overlay groups), no healthcheck, and
`restart: unless-stopped`. Its availability is the controller's status answer.

No audio, raw transcript or sanitized transcript is logged, persisted, put in the database, events or session
record. Only non-content metadata (duration, size, status, latency, backend) may be logged.

## D3 — Config and AMD-only GPU backends, fail closed

Dictation has no config keys outside `[dictation]`: `enabled = false`, `language = "en"` (`"auto"` or a lowercase two-letter
Whisper language code) and `gpu = "off"` (`off`, `vulkan` or `rocm`). Unknown keys are refused. No model-path,
device-selection, gfx-target or other dictation key exists.

CPU is the default and the only backend in the ordinary stack. Optional tracked overlays `compose.vulkan.yaml` and
`compose.rocm.yaml` switch the `dictation` build target, map `/dev/dri` for Vulkan or `/dev/kfd` and `/dev/dri` for
ROCm, and add `group_add` from the optional `.env` keys `HOLOSMITH_VIDEO_GID` and `HOLOSMITH_RENDER_GID` (the base
stack still requires only `HOLOSMITH_UID` and `HOLOSMITH_GID`, and ignores the optional pair). The ROCm target and
runtime use the pinned ROCm base image in `compose.yaml`'s `x-build-args` (whisper.cpp requires HIP >= 6.1).

AMD only: Vulkan or ROCm, no NVIDIA or CUDA backend. A requested GPU backend whose overlay is absent, mismatched or
cannot start or load the model fails closed with no CPU fallback.

The updater selects the overlay from `[dictation] gpu`; manual starts pass the matching `-f` overlay. `doctor`
reports a missing or unreadable model as `info` under `--quick` and `fail` under `--full` when dictation is enabled
and prints nothing when it is disabled; `doctor --full` also compares the controller's `GET /api/dictation` backend
with `gpu` and reports a config/overlay/backend mismatch. `GET /api/dictation` reports `{"available", "backend"}`
with `backend` one of `cpu`, `vulkan` or `rocm`.

## D4 — Streaming is controller-orchestrated with server-side VAD

The browser captures 16 kHz mono signed 16-bit PCM through an AudioWorklet and sends binary chunks of at most 64 KiB
over the same-origin, Origin-checked WebSocket `GET /api/dictation/stream`. `GET /api/dictation` is the one status
read, asked on entering the live screen and after a hold or error; there is no background polling.

One hold exists machine-wide; a second stream is refused busy. Release sends the explicit `{"kind":"stop"}` text
frame; closing the socket without stop cancels and discards. Server frames are text-only `{"partial"}`, `{"final"}`
and `{"error"}`; an unavailable or busy refusal before upgrade is the normal JSON error envelope. The client uses the
existing terminal channel for insertion and never sends partials there.

The controller owns reading PCM framing, energy VAD segmentation (about 200 ms of speech before a segment opens, a
silence gap of about 350 ms that closes it, and a 15 s hard cut), partial scheduling (a first partial after about
600 ms of speech, then roughly every 1 s while new audio exists), one in-flight inference, final assembly and the hold
cap. The dictation service remains an independent one-worker inference boundary. No partial or inference overlap
crosses a hold. The controller never writes a pty or terminal.

## D5 — Authoritative sanitization and insertion through the terminal channel

One shared sanitizer rule is authoritative on the server and mirrored for draft display: NFC normalize, collapse all
whitespace, newlines and tabs to single spaces, trim, drop all C0/C1 controls, DEL and Unicode format, bidi and
zero-width characters, and preserve letters, marks, numbers, punctuation and symbols including shell punctuation
`; | & $ " '`. A sanitized-empty result inserts nothing.

The final text is inserted once by the browser through the existing terminal WebSocket as the keyboard bytes of
typing, with no Enter; the session remains a terminal and no prompt or command is executed implicitly. If the pane is
gone or disconnected, the final is discarded and a notice says so.

Named transient notices cover microphone permission denied, already recording elsewhere on the machine, no speech or
an empty transcript, service failure or unavailability, maximum hold reached, and the terminal being gone. The status
refreshes when the hold ends or errors (a final, socket loss, audio failure or an error frame), and a notice
auto-clears on its own timer. Errors never persist audio or transcript text.

## D6 — Verification and rejected alternatives

Coverage lives at each layer: core sanitizer and config tests; proxy service tests with a fake worker; controller
tests for status, the handshake, the hold, VAD and WebSocket behaviour with a fake service; pure node tests for copy,
audio math and the hold/stream rules; and gate cases for the stack and overlays (`case_compose_stack`), doctor
model/backend findings (`case_doctor_quick`'s dictation arms; the `--full` missing-model `fail` is integration-tested),
updater overlay selection (`case_update`) and the tracked Compose contract and pin checks. Browser microphone capture, pointer capture, safe-area/keyboard placement,
live draft rendering and final insertion UX are browser facts and are not measured by the gate (no browser in the
gate).

Rejected: NVIDIA/CUDA or a general GPU picker (scope is AMD only); putting `dictation` on `egress` or a session
network (it would become a session-reachable service); per-session dictation containers or companions (one model load
and one hold are machine-wide); a model in the image (size, licensing and no operator control); direct pty writes
from the controller (bypasses the pane channel and ordering); CPU fallback on a GPU failure (hides misconfiguration);
keeping ADR-0152's empty bottom strip by putting dictation elsewhere (no input affordance beside a phone keyboard);
persisting transcripts or audio (privacy and no schema change); and a config key for the model path, device selection
or ROCm target.
