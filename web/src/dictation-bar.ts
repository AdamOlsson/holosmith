// The dictation terminal bar: the DOM dock under the terminal pane, its optional leading control, microphone button (or
// processing spinner), the live draft bubble, the notice line, the listening overlay, the feedback cue, pointer capture
// and the browser adapters for the controller's seam. The rules live in `dictation-client.ts`; this file owns the
// elements and the one WebSocket/audio adapter they are wired to.

import { DICTATION_MIC_LABEL, dictationStreamPath } from "./copy.ts";
import { type DictationStatus } from "./dictation.ts";
import { prepareMicrophone } from "./dictation-audio.ts";
import {
  dictationController,
  type DictationSeam,
  type DictationView,
} from "./dictation-client.ts";

export type DictationBarOptions = {
  // A caller-owned control placed immediately left of the microphone; the bar does not inspect or remove it itself.
  leading?: HTMLElement;
  status(): Promise<DictationStatus | null>;
  insert(text: string): boolean;
  onLayout(): void;
};

export type DictationBar = {
  element: HTMLElement;
  setLive(live: boolean): void;
  dispose(): void;
};

const SVG_NS = "http://www.w3.org/2000/svg";

const CUE_FREQUENCY_HZ = 880;
const CUE_DURATION_S = 0.08;
const CUE_ATTACK_S = 0.008;
const CUE_RELEASE_S = 0.025;
const CUE_PEAK_GAIN = 0.08;
const VIBRATION_MS = 30;

type FeedbackCue = {
  prepare(): void;
  play(): void;
  dispose(): void;
};

// The cue context is separate from the 16 kHz capture context: it is created and resumed in the press gesture so the
// listening cue can play later, without waiting on microphone permission or sharing capture's lifecycle.
function createFeedbackCue(): FeedbackCue {
  let context: AudioContext | null = null;

  function prepare(): void {
    if (typeof AudioContext === "undefined") {
      return;
    }
    try {
      if (context === null || context.state === "closed") {
        context = new AudioContext();
      }
      if (context.state === "suspended") {
        void context.resume().catch(() => {});
      }
    } catch {
      // A browser that refuses the cue context is silent, never a failed press.
    }
  }

  function play(): void {
    const current = context;
    if (current === null || current.state !== "running") {
      return;
    }
    try {
      const now = current.currentTime;
      const oscillator = current.createOscillator();
      oscillator.type = "sine";
      oscillator.frequency.setValueAtTime(CUE_FREQUENCY_HZ, now);
      const gain = current.createGain();
      gain.gain.setValueAtTime(0, now);
      gain.gain.linearRampToValueAtTime(CUE_PEAK_GAIN, now + CUE_ATTACK_S);
      gain.gain.setValueAtTime(CUE_PEAK_GAIN, now + CUE_DURATION_S - CUE_RELEASE_S);
      gain.gain.linearRampToValueAtTime(0, now + CUE_DURATION_S);
      oscillator.connect(gain);
      gain.connect(current.destination);
      oscillator.start(now);
      oscillator.stop(now + CUE_DURATION_S);
    } catch {
      // A refused cue leaves the hold silent and never throws out of the gesture.
    }
  }

  function dispose(): void {
    const current = context;
    context = null;
    if (current === null) {
      return;
    }
    try {
      void current.close().catch(() => {});
    } catch {
      // Closing a context that is already closed is the rest state.
    }
  }

  return { prepare, play, dispose };
}

function pulseVibration(): void {
  if (typeof navigator === "undefined" || typeof navigator.vibrate !== "function") {
    return;
  }
  try {
    navigator.vibrate(VIBRATION_MS);
  } catch {
    // Vibration is optional; a refused call leaves the cue silent.
  }
}

export function mountDictationBar(options: DictationBarOptions): DictationBar {
  const dock = document.createElement("div");
  dock.className = "terminal-dock";
  dock.hidden = true;

  const notice = document.createElement("p");
  notice.className = "dictation-notice";
  notice.setAttribute("role", "status");
  notice.setAttribute("aria-live", "polite");
  notice.hidden = true;

  const draft = document.createElement("div");
  draft.className = "dictation-draft";
  draft.setAttribute("role", "status");
  draft.setAttribute("aria-live", "polite");
  draft.hidden = true;

  const bar = document.createElement("div");
  bar.className = "terminal-bar";

  const overlay = document.createElement("div");
  overlay.className = "dictation-overlay";
  overlay.setAttribute("aria-hidden", "true");
  overlay.hidden = true;
  const overlayDot = document.createElement("span");
  overlayDot.className = "dictation-overlay-dot";
  const overlayBars = document.createElement("span");
  overlayBars.className = "dictation-overlay-bars";
  for (let index = 0; index < 3; index += 1) {
    const overlayBar = document.createElement("span");
    overlayBar.className = "dictation-overlay-bar";
    overlayBars.append(overlayBar);
  }
  overlay.append(overlayDot, overlayBars);

  const mic = document.createElement("button");
  mic.className = "dictation-mic";
  mic.type = "button";
  mic.setAttribute("aria-label", DICTATION_MIC_LABEL);
  mic.setAttribute("aria-pressed", "false");
  mic.disabled = true;

  const icon = document.createElementNS(SVG_NS, "svg");
  icon.setAttribute("class", "dictation-mic-icon");
  icon.setAttribute("viewBox", "0 0 24 24");
  icon.setAttribute("width", "22");
  icon.setAttribute("height", "22");
  icon.setAttribute("fill", "none");
  icon.setAttribute("stroke", "currentColor");
  icon.setAttribute("stroke-width", "1.8");
  icon.setAttribute("stroke-linecap", "round");
  icon.setAttribute("stroke-linejoin", "round");
  icon.setAttribute("aria-hidden", "true");
  const iconPath = document.createElementNS(SVG_NS, "path");
  iconPath.setAttribute(
    "d",
    "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3ZM5 11a7 7 0 0 0 14 0M12 18v3",
  );
  icon.append(iconPath);
  const spinner = document.createElement("span");
  spinner.className = "dictation-spinner";
  spinner.setAttribute("aria-hidden", "true");
  mic.append(icon, spinner);
  if (options.leading !== undefined) {
    bar.append(options.leading);
  }
  bar.append(mic);
  dock.append(notice, draft, bar, overlay);

  let currentView: DictationView = {
    available: false,
    holding: false,
    processing: false,
    listening: false,
    draft: "",
    notice: null,
  };
  let draftVisible = false;
  let noticeVisible = false;
  let live = false;
  let disposed = false;
  let activePointer: number | null = null;
  let capturedPointer = false;

  function renderView(view: DictationView): void {
    const wasListening = currentView.listening;
    currentView = { ...view };
    mic.disabled = !view.available || view.processing;
    mic.classList.toggle("holding", view.holding);
    mic.classList.toggle("processing", view.processing);
    mic.setAttribute("aria-pressed", view.holding ? "true" : "false");
    mic.setAttribute("aria-busy", view.processing ? "true" : "false");

    let layout = false;
    const nextDraft = view.draft !== "";
    if (nextDraft !== draftVisible) {
      draftVisible = nextDraft;
      draft.hidden = !nextDraft;
      layout = true;
    }
    draft.textContent = view.draft;
    if (nextDraft) {
      draft.scrollTop = draft.scrollHeight;
    }

    const nextNotice = view.notice !== null;
    if (nextNotice !== noticeVisible) {
      noticeVisible = nextNotice;
      notice.hidden = !nextNotice;
      layout = true;
    }
    notice.textContent = view.notice ?? "";
    if (view.listening !== wasListening) {
      overlay.hidden = !view.listening;
    }
    if (layout) {
      options.onLayout();
    }
  }

  const cue = createFeedbackCue();
  function playFeedback(): void {
    cue.play();
    pulseVibration();
  }

  const seam: DictationSeam = {
    status: options.status,
    insert: options.insert,
    socket: (onEvent) => {
      const protocol = location.protocol === "https:" ? "wss:" : "ws:";
      const ws = new WebSocket(`${protocol}//${location.host}${dictationStreamPath()}`);
      ws.binaryType = "arraybuffer";
      let closeSent = false;
      ws.addEventListener("open", () => {
        onEvent({ kind: "open" });
      });
      ws.addEventListener("message", (event) => {
        onEvent({ kind: "message", data: event.data });
      });
      ws.addEventListener("error", () => {
        onEvent({ kind: "error" });
      });
      ws.addEventListener("close", () => {
        if (closeSent) {
          return;
        }
        closeSent = true;
        onEvent({ kind: "close" });
      });
      return {
        send: (data) => {
          if (ws.readyState !== WebSocket.OPEN) {
            return false;
          }
          try {
            ws.send(data);
            return true;
          } catch {
            return false;
          }
        },
        close: () => {
          try {
            ws.close();
          } catch {
            // The socket already closed or never opened.
          }
        },
      };
    },
    prepareAudio: () => prepareMicrophone(),
    feedback: {
      start: playFeedback,
      stop: playFeedback,
    },
    setTimer: (cb, ms) => window.setTimeout(cb, ms),
    clearTimer: (handle) => window.clearTimeout(handle),
    show: renderView,
  };
  const controller = dictationController(seam);

  function detachActivePointer(): { pointer: number; captured: boolean } | null {
    const pointer = activePointer;
    const captured = capturedPointer;
    activePointer = null;
    capturedPointer = false;
    return pointer === null ? null : { pointer, captured };
  }

  function releaseActivePointer(): void {
    const active = detachActivePointer();
    if (active === null || !active.captured) {
      return;
    }
    try {
      mic.releasePointerCapture(active.pointer);
    } catch {
      // Pointer capture was already released by the platform.
    }
  }

  function onPointerDown(event: PointerEvent): void {
    if (disposed || mic.disabled || activePointer !== null) {
      return;
    }
    if (event.isPrimary === false || event.button !== 0) {
      return;
    }
    event.preventDefault();
    activePointer = event.pointerId;
    capturedPointer = false;
    try {
      mic.setPointerCapture(event.pointerId);
      capturedPointer = true;
    } catch {
      capturedPointer = false;
    }
    cue.prepare();
    controller.press();
  }

  function releasePointer(event: PointerEvent): void {
    if (activePointer === null || event.pointerId !== activePointer) {
      return;
    }
    releaseActivePointer();
    controller.release();
  }

  function onPointerUp(event: PointerEvent): void {
    releasePointer(event);
  }

  function onPointerCancel(event: PointerEvent): void {
    if (activePointer === null || event.pointerId !== activePointer) {
      return;
    }
    releaseActivePointer();
    controller.cancel();
  }

  function onLostPointerCapture(event: PointerEvent): void {
    if (activePointer === null || event.pointerId !== activePointer) {
      return;
    }
    // The platform already released capture, so detach without releasing it again.
    detachActivePointer();
    controller.release();
  }

  function onCancelHold(): void {
    releaseActivePointer();
    controller.cancel();
  }

  function onBlur(): void {
    onCancelHold();
  }

  function onVisibilityChange(): void {
    if (document.hidden) {
      onCancelHold();
    }
  }

  function onPageHide(): void {
    onCancelHold();
  }

  function onContextMenu(event: Event): void {
    event.preventDefault();
  }

  mic.addEventListener("pointerdown", onPointerDown);
  mic.addEventListener("pointerup", onPointerUp);
  mic.addEventListener("pointercancel", onPointerCancel);
  mic.addEventListener("lostpointercapture", onLostPointerCapture);
  mic.addEventListener("contextmenu", onContextMenu);
  window.addEventListener("pointerup", onPointerUp, true);
  window.addEventListener("pointercancel", onPointerCancel, true);
  window.addEventListener("blur", onBlur);
  window.addEventListener("pagehide", onPageHide);
  document.addEventListener("visibilitychange", onVisibilityChange);

  function setLive(next: boolean): void {
    if (disposed || next === live) {
      return;
    }
    live = next;
    if (next) {
      dock.hidden = false;
      renderView(currentView);
      void controller.refreshStatus();
      options.onLayout();
      return;
    }
    releaseActivePointer();
    dock.hidden = true;
    controller.cancel();
    options.onLayout();
  }

  function dispose(): void {
    if (disposed) {
      return;
    }
    disposed = true;
    mic.removeEventListener("pointerdown", onPointerDown);
    mic.removeEventListener("pointerup", onPointerUp);
    mic.removeEventListener("pointercancel", onPointerCancel);
    mic.removeEventListener("lostpointercapture", onLostPointerCapture);
    mic.removeEventListener("contextmenu", onContextMenu);
    window.removeEventListener("pointerup", onPointerUp, true);
    window.removeEventListener("pointercancel", onPointerCancel, true);
    window.removeEventListener("blur", onBlur);
    window.removeEventListener("pagehide", onPageHide);
    document.removeEventListener("visibilitychange", onVisibilityChange);
    releaseActivePointer();
    controller.dispose();
    cue.dispose();
    dock.remove();
  }

  return {
    element: dock,
    setLive,
    dispose,
  };
}
