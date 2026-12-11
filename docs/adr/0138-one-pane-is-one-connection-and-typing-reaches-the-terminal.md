# One pane is one connection, and typing reaches the terminal

ADR-0135 made the session's screen a terminal and left the browser↔server channel as an open item: a terminal needs one
lifetime for both directions, which the event stream is not, and the guard layer had nothing to say about a connection
that outlives its request. ADR-0137 then put the pty inside the container and pi on it, so the server had a terminal's
bytes and one way to write into it and nothing that reached either from a browser. This is that channel: one WebSocket
per **pane**, bytes in both directions, a session that survives a pane's end, and the four choices the ticket left to
be made here — the protocol, the guard sentence, who owns the pty, and what a reload means.

## D1 — The channel is a WebSocket, and one connection carries both directions

`GET /api/sessions/{id}/terminal`, one connection per pane, binary messages in both directions: a binary message down is
bytes the terminal receives, a binary message up is bytes it drew. axum's `ws` feature is the route
(`WebSocketUpgrade`, `WebSocket`, `Message`), and 0.8's `WebSocket` has inherent `recv()`/`send()`, so no `futures-util`
or `futures-sink` direct dependency was added; `futures-sink` arrives in `Cargo.lock` through the feature's own
`tokio-tungstenite` and is not spelled by this crate.

**The constraint that decides it is the ticket's first bullet, and it is a lifetime rather than a taste.** SSE plus a
`POST` is two requests with two lifetimes: the stream a `GET` that ends when the tab does, the write a `POST` that ends
when it is answered. A keystroke written into a pty that has gone is a keystroke lost with no error — the `POST` answers
`202` whether or not anybody is reading the other half — and the two ends can disagree about whether the pane is open at
all with nothing in the system able to say which is right. One connection has one end.

**What it costs.** `axum`'s `ws` feature brings `tokio-tungstenite`, `tungstenite`, `sha1`, `base64`, `data-encoding`
and their dependencies into `Cargo.lock` — twenty-five packages, none of which this build already carried — so a project
image built from an older lock cannot compile this tree: rebuilding the image its sessions run is the project's act
(`docker/Dockerfile`, one `sha256sum` clause, ADR-0127) and nothing here adds a config key for it. And a WebSocket is not
a request a per-request layer can police: the guard's answer had to be made explicit, which is D2.

## D2 — The guard sentence lives in `http/guard.rs`, and it is Origin

`Guards::check` applies the origin check only to non-`GET` requests, so a handshake passed with `Host`, the owner and the
trust check alone. That was right for the routes it was written for and wrong for this one: **a WebSocket is not
protected by CORS** — a page on any origin can open one — and a browser cannot put `X-Holosmith-Client` or a JSON
content type on a handshake. So the origin comparison became one spelling, `Guards::origin_accepted`, which `check`
keeps using for every mutating route; the terminal's handshake asks the same function explicitly and refuses with
`bad_origin`'s code and status, in a sentence of its own (`ApiError::bad_origin_handshake`), because the request is not
the same request.

**What stands in place of the two headers is Origin, and it is the only thing that could.** It is the only header a
browser's handshake carries that this app configured a value for, and no page can add a header to a handshake a browser
makes for it. **The handshake is checked once, at the request; the bytes after it are not re-checked**, because there is
nothing left to compare them against — the connection is the grant, and re-asking would need a per-message header the
framing does not have. "No CORS header, ever" is unchanged and matters less here than anywhere: a browser cannot read a
WebSocket's response headers at all, and a refused handshake is an ordinary `403` through the same strip.

The guards reach the route as a request extension that `edge` inserts, rather than a second `Guards` in `AppState`:
`App::new` is the one place the checks are resolved, and a route that built its own would be a second reading of one
config. `edge` also still runs `check` first, so nothing was weakened — a handshake from a foreign `Host`, or from a
tailnet user who is not the owner, is refused before this route is reached.

## D3 — There is exactly one pty per session, and a pane attaches to it

ADR-0135 D4 and ADR-0137 put the pty inside the container as the container's own main process — `holosmith pty
--protocol 1 -- pi …` — created by the launch under the per-session start lock ADR-0037 defines. **So a pane never
spawns anything, and two panes cannot make two ptys because there is nothing to spawn.** The ticket's "`docker exec -it`
takes the lock" is satisfied structurally rather than mechanically: `SessionBackend::terminal` hands out a handle to the
launch that already exists, the backend's registry entry *is* the session's current generation, and two panes are two
handles on one pty. A second lock would be a lock around something nothing calls.

A session with no live terminal answers ADR-0008's envelope with one new code and one sentence —
`409 no_terminal`, "this session has no live terminal, so there is nothing for a pane to attach to; resume the session
and open the pane again" — and the four facts behind it are one fact for the client: stopped, exited, a backend that
runs no containers (the stub, unless a test gives it a stand-in), and a machine that drained the session away. A
`GET` that is not a handshake is a second, smaller code — `400 bad_handshake` — so that axum's plain-text rejection does
not become the one plain-text answer under `/api/`.

## D4 — The pane's lifetime is the pane's; the session's is not

Closing a pane writes nothing. The row's `last_active_at` is not bumped, its `status` does not move, and no event is
recorded: **a pane is a view of a session, and a browser leaving is not something that happened to the session.** What
survives a browser reload, in order: the session's row, the container, the pty inside it, and the agent's work in it.
What does not survive is the connection — a reloaded page opens a **new** pane on the **same** pty, and typing continues
where it left off, because the terminal never had an end.

**A reloaded pane is blank until the durable recording lands, and that is this change's honest limit.** Replay is the
milestone's own ticket, so the pane's bytes are the bytes from the moment it connected; a browser that reconnects gets a
new subscription at the current end of the stream and no scrollback. What an operator sees either way: a terminal that
takes typing, and a screen whose first line is the next thing the agent draws.

## D5 — Backpressure: a bounded fan-out, and a pane that falls behind is closed

The terminal's bytes go through one bounded `tokio::sync::broadcast` (`agent::PANE_BUFFER`, 64 chunks of the reader's
8 KiB), fed by `read_terminal`, the one reader of the helper's stdout, and subscribed to by each pane. Two properties
are the whole of it:

- **`send` never waits**, so a pane that stopped reading can neither stall the reader nor the program — the same rule
  ADR-0013's event writer lives by, and for the same reason: a full pipe stalls the process whose pipe it is.
- **A pane that falls behind is closed, not given a gap.** `RecvError::Lagged` ends that pane's connection with one
  close reason naming the loss (`AGAIN`, "this pane fell behind the terminal and was closed; reconnect to continue"),
  because a gap in a terminal's bytes is a screen that is subtly wrong while everything else is fine. The session
  survives it, so reconnecting is the recovery; the rule is proved in `agent.rs`'s unit tests, where it can fail, rather
  than by pushing half a megabyte through a socket.

The inbound side is bounded by one name, `http::MAX_MESSAGE` (64 KiB), passed to the upgrade as both
`max_message_size` and `max_frame_size`, so a message over it ends the pane rather than being buffered. `Agent::frame`'s
`INPUT_TIMEOUT` is the other half of the inbound bound — a helper that stopped reading its stdin is an error and not a
pinned mutex — and it is untouched.

**The outbound bound is the write's as well as the ring's.** `Lagged` is only ever reached by a pane that is still
reading, so a browser that stopped draining its socket would never see it: the pane would park inside `WebSocket::send`
and end only when the transport errored, which on a half-open connection is never — the lag's close would be delivered
only once that stalled write drained, and that may be nobody's lifetime. So every write to a pane is bounded by
`WRITE_TIMEOUT` (30 s): a frame that has not reached the socket in that time ends the pane with the lag's own reason,
and the close frame is the one thing a socket that is not draining cannot carry, so what the peer eventually sees is the
connection ending rather than a `1000`. Memory was bounded either way — one chunk in the task and a bounded ring behind
it — and the reader and the program were never affected; what the bound buys is the end of a task and its `panes` count
that a half-open connection would otherwise hold for the life of the process. There is deliberately no ping and no idle
bound: a pane that is reading is a pane that is fine, however quiet the terminal is.

**The control-frame set is one frame, and a text message is it.** Binary is still the terminal's bytes and nothing
else; a text message is the pane's grid, `{"cols": …, "rows": …}`, and ADR-0139 is the whole of that decision. What
this ADR decided is what happens to a text message that is *not* that frame: it is refused with one sentence and a
close (`1003`), because a `{"resize": …}` must not be guessed out of a keystroke and neither must a frame this
protocol does not have.

**Amended by ADR-0180:** the frame set has a second direction and therefore two frames. Upward is still the pane's
grid and nothing else; downward is `{"seq": n}`, one after each message the terminal's bytes are sent as, naming the
seq those bytes carried. The discriminator is unchanged — binary is the terminal's bytes and text is a frame — and a
text message *up* that is not the grid is still refused exactly as this ADR says.

## Out of scope, by name

The durable output row and the reconnect replay; xterm.js and the web app — `web/` is untouched by this change, so the
browser half of the pane does not exist yet; the chrome; the quiet rule; the retirement of the prompt route; and push and
spend. **The grid's own rule is ADR-0139's**, which fills this channel's one control frame in without changing the
channel: a text message carries it, and a binary message is still only the terminal's bytes. **The hub's forwarding of
an upgrade is out of scope and unowned.** A hub's only path to a peer's API is `/api/hosts/{name}/{*rest}`, whose handler
is `forward::respond` — one buffered HTTP call that copies a response — so it can answer neither `101` nor tunnel bytes,
and a browser driving a peer's session through a hub gets no pane at all. No ticket owns that; naming it here is the
record, and the forwarding route is where it lands.

## Consequences

- **`agent::Terminal` is the pane's whole surface**: `subscribe()` for what the terminal draws (`Output::Bytes`, then
  `Output::Ended`), `end_signal()` for the pane that subscribed after that end — the broadcast replays nothing, so a
  pane opened a moment too late would otherwise wait on a terminal that has gone — and `write()` for the one way in,
  which is `Agent::frame(TAG_DATA, …)` and therefore the one writer. A write into a terminal that has gone is an `Err`,
  answered to the pane as a close frame — the keystroke is not lost quietly. `resize()` is the second way in, the same
  mutex and the same `Err`, and the grid it carries is the session's rather than the pane's (ADR-0139).
- **`agent::StandIn` is the terminal with no process behind it**, and `StubBackend::with_terminals` gives every stub
  session one: the stub's panes are drivable with no daemon, which is what lets this change's two integration tests be
  facts about the route rather than about a container. The production stub has none, so a `serve --backend stub`
  session's pane is `no_terminal`.
- **`AppState` gains `panes`**, a second `StreamRegistry`. One registry used twice rather than a second implementation:
  a pane is one connection to one session and the guard's `Drop` is the only thing that needs to know when it ends. Its
  module doc no longer claims to count SSE streams, and the "who is attached" reading is the later quiet ticket's.
- **The route manifest records the terminal `ReadOnly`, and that is honest about HTTP rather than about the channel.**
  A handshake is a `GET`, so `Routes::get` is the only helper that can register it; what travels after the upgrade is
  not read-only at all — the pane writes into the pty — and what bounds that is D2's handshake check plus D5's message
  size, not a method.
- **ADR-0010's four checks are unchanged.** `origin_accepted` is the same comparison `check` already made, and
  `tests/guards.rs` still proves every refusal it proved before.

## What this does not measure

- **No browser has opened a pane.** `web/` is untouched, so the tests speak the protocol: `tests/terminal.rs` does the
  handshake by hand (a fixed `Sec-WebSocket-Key`, masked client frames, unmasked server frames) over a real socket
  against the real `App`, and the frame codec is test-side rather than a `tokio-tungstenite` dev-dependency — one route
  does not need a second implementation of the protocol the server is being measured on.
- **The pty in those tests is a stand-in, not a container.** What a real helper does with a `TAG_DATA` frame is
  `tests/pty.rs`'s and ADR-0136's subject, and the two ends are one protocol by construction. What a real session's pane
  costs — a `docker run`'s stdout at a browser's pace — is nobody's measurement yet.
- **Nothing measures a pane's bytes being the *screen* an operator wants**: legibility is a browser's and an
  emulator's, and neither exists here.
- **The lag rule is measured at the fan-out and not through a socket**, deliberately: a route-level version of it would
  have to push half a megabyte into a socket and hope the kernel did not absorb it, which is a slow test of a fact the
  unit test settles. The message-size bound is the opposite case and *is* route-level, because the transport is what
  enforces it.

## Amendments this record makes

Each of these is a **note in the amended file**, in the shape the ADRs beside them use, so a reader of that decision
meets this change where the question was left open rather than only here.

- **ADR-0010** — its four checks are unchanged, and its second one has one spelling: `Guards::origin_accepted`, which
  `check` uses for mutating routes and a route may use itself. The sentence it lacked — a handshake is checked once, and
  Origin is what stands where `X-Holosmith-Client` and the JSON content type stand — is in `http/guard.rs`'s module doc.
- **ADR-0014** — its registry now counts two kinds of connection. The registry's name and its SSE-era doc said "event
  stream"; the value is one connection to one session, and a pane is the second kind.
- **ADR-0135** — the "browser↔server channel" open item is this file: one lifetime for both directions is a WebSocket,
  the guard's answer is Origin, and the replay D2 promised is the next ticket's, so a reloaded pane is blank for now.
  Its D6 note that typing retires the prompt route is unchanged and still waiting on the transcript.
- **ADR-0137** — "a prompt typed at a docker session ends that session in `error`" keeps its code and its exact
  sentence, which `scripts/verify.sh`'s `case_agent_launch` asserts verbatim. What changed is what the sentence is
  *about*: typing no longer lacks a channel — this file is it — while the prompt route still has none, and retiring it
  is the transcript ticket's. The words are left where they are, and named here, because rewording them would mean
  editing the gate's assertion in a change that adds no behaviour to that route (`AGENTS.md` carries the honest
  sentence instead).
