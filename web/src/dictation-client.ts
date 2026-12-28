// The dictation hold/stream state machine. Every browser effect — status fetch, socket, microphone, feedback cue,
// terminal insertion, timers and the view — is injected as a seam, so the rules (`press`, `release`, `cancel`, status
// classification, notices and the 300 s cap) are driven by `npm test` without a DOM, a socket or a timer.

import {
  DICTATION_EMPTY_NOTICE,
  DICTATION_FAILED_NOTICE,
  DICTATION_MAX_NOTICE,
  DICTATION_MIC_DENIED_NOTICE,
  DICTATION_NOTICE_MS,
  DICTATION_TERMINAL_GONE_NOTICE,
  dictationErrorNotice,
  dictationRefusalNotice,
} from "./copy.ts";
import {
  DICTATION_MAX_HOLD_MS,
  DICTATION_STOP_FRAME,
  parseDictationFrame,
  sanitizeDictation,
  type DictationStatus,
} from "./dictation.ts";
import {
  MicrophoneError,
  micErrorKind,
  type AudioPreparation,
} from "./dictation-audio.ts";

// How long capture may deliver no audio at all before the controller treats the stream as dead. A live AudioWorklet
// posts blocks continuously (silence included), so this bounds a dead track or context rather than speech pauses. The
// watchdog is one timer armed on entering `listening`; each tick re-arms for another interval while non-empty chunks
// arrived since the previous tick, so a stalled stream is detected within 2 * DICTATION_CAPTURE_STALL_MS of its last
// chunk without recreating a timer per chunk.
export const DICTATION_CAPTURE_STALL_MS = 1500;

export type AudioHandle = {
  /**
   * Stop capture synchronously and answer with any final PCM. No `onChunk` callback fires after `stop()` is called or
   * returns, so chunks arriving in `stopping` after the stop frame are a seam violation the controller ignores.
   */
  stop(): Uint8Array[];
};

export type DictationSocket = {
  send(data: string | Uint8Array): boolean;
  close(): void;
};

export type SocketEvent =
  | { kind: "open" }
  | { kind: "message"; data: unknown }
  | { kind: "error" }
  | { kind: "close" };

export type DictationView = {
  available: boolean;
  holding: boolean;
  /** True while a released hold has sent its stop frame and waits for the final, error or socket loss. */
  processing: boolean;
  /** True while microphone capture is running, from audio resolution until the hold leaves the `listening` phase. */
  listening: boolean;
  /** The sanitized accumulated partial transcript, or the empty string when empty. */
  draft: string;
  notice: string | null;
};

export type DictationFeedback = {
  /** Fired once when capture enters `listening`. */
  start(): void;
  /** Fired once when the hold leaves `listening` for any reason, with the identical cue as `start`. */
  stop(): void;
};

export type DictationSeam = {
  status(): Promise<DictationStatus | null>;
  socket(onEvent: (event: SocketEvent) => void): DictationSocket;
  /** Build and resume the AudioContext synchronously inside the press gesture; permission waits for socket open. */
  prepareAudio(): AudioPreparation;
  feedback: DictationFeedback;
  insert(text: string): boolean;
  setTimer(cb: () => void, ms: number): number;
  clearTimer(handle: number): void;
  show(view: DictationView): void;
};

export type DictationController = {
  press(): void;
  release(): void;
  cancel(): void;
  refreshStatus(): Promise<void>;
  dispose(): void;
};

type Phase = "idle" | "connecting" | "listening" | "stopping";

function errorIsDenied(error: unknown): boolean {
  if (typeof error === "object" && error !== null && "kind" in error) {
    const kind = (error as { kind?: unknown }).kind;
    if (kind === "denied") {
      return true;
    }
    if (kind === "failed") {
      return false;
    }
  }
  return micErrorKind(error) === "denied";
}

export function dictationController(
  seam: DictationSeam,
  noticeMs = DICTATION_NOTICE_MS,
): DictationController {
  let phase: Phase = "idle";
  let generation = 0;
  let statusGeneration = 0;
  let available = false;
  let holding = false;
  let draft = "";
  let notice: string | null = null;
  let noticeTimer: number | null = null;
  let maxTimer: number | null = null;
  let stallTimer: number | null = null;
  let chunksSinceStallCheck = false;
  let socket: DictationSocket | null = null;
  let audioPreparation: AudioPreparation | null = null;
  let audioHandle: AudioHandle | null = null;
  let opened = false;
  let closed = false;
  let capturedBytes = 0;
  let maxReached = false;
  let finalHandled = false;
  let disposed = false;

  function emit(): void {
    if (disposed) {
      return;
    }
    seam.show({
      available,
      holding,
      processing: phase === "stopping",
      listening: phase === "listening",
      draft,
      notice,
    });
  }

  function setPhase(next: Phase): void {
    const previous = phase;
    phase = next;
    if (previous === "listening" && next !== "listening") {
      clearStallTimer();
    }
    if (disposed) {
      return;
    }
    if (previous !== "listening" && next === "listening") {
      seam.feedback.start();
    } else if (previous === "listening" && next !== "listening") {
      seam.feedback.stop();
    }
  }

  function clearNoticeTimer(): void {
    if (noticeTimer !== null) {
      seam.clearTimer(noticeTimer);
      noticeTimer = null;
    }
  }

  function clearNotice(): void {
    clearNoticeTimer();
    notice = null;
  }

  function setNotice(text: string): void {
    clearNoticeTimer();
    notice = text;
    let handle = 0;
    handle = seam.setTimer(() => {
      if (noticeTimer !== handle) {
        return;
      }
      noticeTimer = null;
      notice = null;
      emit();
    }, noticeMs);
    noticeTimer = handle;
  }

  function clearMaxTimer(): void {
    if (maxTimer !== null) {
      seam.clearTimer(maxTimer);
      maxTimer = null;
    }
  }

  function clearStallTimer(): void {
    if (stallTimer !== null) {
      seam.clearTimer(stallTimer);
      stallTimer = null;
    }
  }

  function armStallWatch(token: number): void {
    chunksSinceStallCheck = false;
    let handle = 0;
    handle = seam.setTimer(() => {
      if (stallTimer !== handle) {
        return;
      }
      stallTimer = null;
      if (disposed || token !== generation || !holding || phase !== "listening") {
        return;
      }
      if (chunksSinceStallCheck) {
        armStallWatch(token);
        return;
      }
      handleCaptureLost(token);
    }, DICTATION_CAPTURE_STALL_MS);
    stallTimer = handle;
  }

  function safeClose(sock: DictationSocket | null): void {
    if (sock === null) {
      return;
    }
    try {
      sock.close();
    } catch {
      // Closing an already-closed transport is the same rest state.
    }
  }

  function closeOwnSocket(): void {
    if (closed) {
      return;
    }
    closed = true;
    const sock = socket;
    socket = null;
    safeClose(sock);
  }

  function cancelPreparedAudio(): void {
    const preparation = audioPreparation;
    audioPreparation = null;
    if (preparation === null) {
      return;
    }
    try {
      preparation.cancel();
    } catch {
      // The preparation was already released.
    }
  }

  function stopAudio(): Uint8Array[] {
    cancelPreparedAudio();
    const handle = audioHandle;
    audioHandle = null;
    if (handle === null) {
      return [];
    }
    try {
      return handle.stop();
    } catch {
      return [];
    }
  }

  async function refreshStatus(): Promise<void> {
    if (disposed) {
      return;
    }
    const seq = ++statusGeneration;
    let result: DictationStatus | null = null;
    try {
      result = await seam.status();
    } catch {
      result = null;
    }
    if (disposed || seq !== statusGeneration) {
      return;
    }
    available = result !== null && result.available === true;
    emit();
  }

  async function classifyRefusal(token: number): Promise<void> {
    const seq = ++statusGeneration;
    let result: DictationStatus | null = null;
    try {
      result = await seam.status();
    } catch {
      result = null;
    }
    if (disposed || seq !== statusGeneration) {
      return;
    }
    available = result !== null && result.available === true;
    if (token === generation && phase === "idle" && !holding) {
      setNotice(dictationRefusalNotice(result === null ? null : result.available));
    }
    emit();
  }

  function startMaxTimer(token: number): void {
    clearMaxTimer();
    let handle = 0;
    handle = seam.setTimer(() => {
      if (maxTimer !== handle) {
        return;
      }
      maxTimer = null;
      if (disposed || token !== generation || !holding) {
        return;
      }
      if (phase !== "connecting" && phase !== "listening") {
        return;
      }
      reachMaxHold();
    }, DICTATION_MAX_HOLD_MS);
    maxTimer = handle;
  }

  /** End the current hold, resetting the listening view and applying only the requested notice and refresh. */
  function endHold(options: { notice?: string; refresh?: boolean } = {}): void {
    clearMaxTimer();
    stopAudio();
    closeOwnSocket();
    setPhase("idle");
    holding = false;
    draft = "";
    if (options.notice !== undefined) {
      setNotice(options.notice);
    }
    emit();
    if (options.refresh === true) {
      void refreshStatus();
    }
  }

  /** Stop capture and flush its tail; enqueue the stop frame and answer true when any audio was captured. */
  function commitCapture(): boolean {
    clearMaxTimer();
    const flushed = stopAudio();
    for (const chunk of flushed) {
      if (chunk.length === 0) {
        continue;
      }
      capturedBytes += chunk.length;
      if (!closed) {
        socket?.send(chunk);
      }
    }
    if (capturedBytes === 0) {
      return false;
    }
    if (!closed) {
      socket?.send(DICTATION_STOP_FRAME);
    }
    setPhase("stopping");
    emit();
    return true;
  }

  function reachMaxHold(): void {
    maxReached = true;
    setNotice(DICTATION_MAX_NOTICE);
    if (commitCapture()) {
      return;
    }
    endHold({ refresh: true });
  }

  function handleSocketLoss(token: number, sock: DictationSocket | null, closeTransport: boolean): void {
    if (disposed || token !== generation || closed) {
      return;
    }
    closed = true;
    if (socket === sock) {
      socket = null;
    }
    if (closeTransport) {
      safeClose(sock);
    }
    if (!opened) {
      endHold();
      void classifyRefusal(token);
      return;
    }
    endHold({
      notice: maxReached ? DICTATION_MAX_NOTICE : DICTATION_FAILED_NOTICE,
      refresh: true,
    });
  }

  function handleAudioFailure(token: number, error: unknown): void {
    if (disposed || token !== generation) {
      return;
    }
    if (!holding || phase !== "connecting") {
      return;
    }
    endHold({
      notice: errorIsDenied(error) ? DICTATION_MIC_DENIED_NOTICE : DICTATION_FAILED_NOTICE,
      refresh: true,
    });
  }

  function handleCaptureLost(token: number): void {
    if (
      disposed ||
      token !== generation ||
      closed ||
      !holding ||
      (phase !== "connecting" && phase !== "listening")
    ) {
      return;
    }
    generation += 1;
    endHold({ notice: DICTATION_FAILED_NOTICE, refresh: true });
  }

  function handleAudioResolved(
    token: number,
    handle: AudioHandle,
    sock: DictationSocket | null,
    preparation: AudioPreparation,
  ): void {
    if (audioPreparation === preparation) {
      audioPreparation = null;
    }
    if (disposed || token !== generation) {
      try {
        handle.stop();
      } catch {
        // Already stopped.
      }
      safeClose(sock);
      return;
    }
    if (!holding || phase !== "connecting" || closed) {
      try {
        handle.stop();
      } catch {
        // Already stopped.
      }
      closeOwnSocket();
      return;
    }
    audioHandle = handle;
    setPhase("listening");
    capturedBytes = 0;
    armStallWatch(token);
    emit();
  }

  function onAudio(token: number, bytes: Uint8Array): void {
    if (disposed || token !== generation || closed) {
      return;
    }
    // `stopping` means stop() already flushed and the stop frame is on the wire; the seam forbids chunks after stop(),
    // and sending any later would put binary PCM after the stop frame.
    if (phase !== "listening") {
      return;
    }
    if (bytes.length === 0) {
      return;
    }
    capturedBytes += bytes.length;
    socket?.send(bytes);
    chunksSinceStallCheck = true;
  }

  function handleMessage(token: number, data: unknown): void {
    if (disposed || token !== generation || closed) {
      return;
    }
    if (typeof data !== "string") {
      return;
    }
    const frame = parseDictationFrame(data);
    if (frame === null) {
      return;
    }
    if (frame.kind === "partial") {
      if (finalHandled) {
        return;
      }
      draft = sanitizeDictation(frame.text);
      emit();
      return;
    }
    if (frame.kind === "final") {
      if (finalHandled) {
        return;
      }
      finalHandled = true;
      const text = sanitizeDictation(frame.text);
      let inserted = false;
      if (text !== "") {
        try {
          inserted = seam.insert(text);
        } catch {
          inserted = false;
        }
      }
      endHold({
        notice:
          text === ""
            ? DICTATION_EMPTY_NOTICE
            : !inserted
              ? DICTATION_TERMINAL_GONE_NOTICE
              : undefined,
        refresh: true,
      });
      return;
    }
    endHold({ notice: dictationErrorNotice(frame.message), refresh: true });
  }

  function onSocketEvent(
    token: number,
    event: SocketEvent,
    sock: DictationSocket | null,
  ): void {
    if (disposed || token !== generation) {
      if (event.kind === "open") {
        safeClose(sock);
      }
      return;
    }
    if (closed) {
      return;
    }
    if (event.kind === "open") {
      if (!holding || phase !== "connecting") {
        closeOwnSocket();
        return;
      }
      opened = true;
      startMaxTimer(token);
      const preparation = audioPreparation;
      if (preparation === null) {
        handleAudioFailure(token, new MicrophoneError("failed"));
        return;
      }
      let result: Promise<AudioHandle>;
      try {
        result = preparation.start(
          (bytes) => onAudio(token, bytes),
          () => handleCaptureLost(token),
        );
      } catch (error) {
        try {
          preparation.cancel();
        } catch {
          // Already cancelled.
        }
        if (audioPreparation === preparation) {
          audioPreparation = null;
        }
        handleAudioFailure(token, error);
        return;
      }
      Promise.resolve(result).then(
        (handle) => handleAudioResolved(token, handle, sock, preparation),
        (error) => {
          if (audioPreparation === preparation) {
            audioPreparation = null;
          }
          handleAudioFailure(token, error);
        },
      );
      return;
    }
    if (event.kind === "message") {
      handleMessage(token, event.data);
      return;
    }
    if (event.kind === "error") {
      handleSocketLoss(token, sock, true);
      return;
    }
    handleSocketLoss(token, sock, false);
  }

  function press(): void {
    if (disposed || !available || phase !== "idle") {
      return;
    }
    clearNotice();
    draft = "";
    holding = true;
    setPhase("connecting");
    const token = ++generation;
    opened = false;
    closed = false;
    capturedBytes = 0;
    maxReached = false;
    finalHandled = false;
    audioPreparation = null;
    audioHandle = null;
    socket = null;
    clearMaxTimer();
    emit();

    let created: DictationSocket | null = null;
    let queued: SocketEvent[] | null = [];
    const handler = (event: SocketEvent): void => {
      if (queued !== null) {
        queued.push(event);
        return;
      }
      onSocketEvent(token, event, created);
    };
    try {
      created = seam.socket(handler);
    } catch {
      queued = null;
      if (disposed || token !== generation) {
        return;
      }
      endHold({ notice: DICTATION_FAILED_NOTICE, refresh: true });
      return;
    }
    socket = created;
    try {
      audioPreparation = seam.prepareAudio();
    } catch {
      queued = null;
      endHold({ notice: DICTATION_FAILED_NOTICE, refresh: true });
      return;
    }
    const early = queued;
    queued = null;
    for (const event of early) {
      if (disposed || token !== generation) {
        break;
      }
      onSocketEvent(token, event, created);
    }
  }

  function release(): void {
    if (disposed || !holding) {
      return;
    }
    if (phase === "connecting") {
      endHold();
      return;
    }
    if (phase !== "listening") {
      return;
    }
    if (commitCapture()) {
      return;
    }
    endHold({ notice: DICTATION_EMPTY_NOTICE, refresh: true });
  }

  function cancel(): void {
    if (disposed) {
      return;
    }
    generation += 1;
    endHold();
  }

  function dispose(): void {
    if (disposed) {
      return;
    }
    disposed = true;
    generation += 1;
    endHold();
    clearNoticeTimer();
    notice = null;
  }

  emit();
  return {
    press,
    release,
    cancel,
    refreshStatus,
    dispose,
  };
}
