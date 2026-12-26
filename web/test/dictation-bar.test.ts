// The dictation terminal bar's browser adapter: pointer capture and release, gesture-time audio preparation,
// cancellation on blur/visibility/pagehide, setLive's dock lifecycle and the final-frame insert wiring. No browser is
// in the gate, so the DOM, WebSocket, AudioContext and permission prompt are stubs installed for each test and removed
// afterwards.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  DICTATION_TERMINAL_GONE_NOTICE,
} from "../src/copy.ts";
import type { DictationStatus } from "../src/dictation.ts";
import { mountDictationBar } from "../src/dictation-bar.ts";

const tick = () => new Promise<void>((resolve) => setImmediate(resolve));

type Listener = (event: any) => void;

function installGlobals(values: Record<string, unknown>): () => void {
  const saved = new Map<string, PropertyDescriptor | undefined>();
  for (const [name, value] of Object.entries(values)) {
    saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  }
  return () => {
    for (const [name, descriptor] of saved) {
      if (descriptor === undefined) {
        delete (globalThis as Record<string, unknown>)[name];
      } else {
        Object.defineProperty(globalThis, name, descriptor);
      }
    }
  };
}

function eventTarget() {
  const listeners = new Map<string, Listener[]>();
  return {
    addEventListener(type: string, listener: Listener) {
      const list = listeners.get(type) ?? [];
      list.push(listener);
      listeners.set(type, list);
    },
    removeEventListener(type: string, listener: Listener) {
      const list = listeners.get(type) ?? [];
      listeners.set(
        type,
        list.filter((entry) => entry !== listener),
      );
    },
    dispatch(type: string, event: unknown) {
      for (const listener of [...(listeners.get(type) ?? [])]) {
        listener(event);
      }
    },
    count(type?: string): number {
      if (type !== undefined) {
        return listeners.get(type)?.length ?? 0;
      }
      return [...listeners.values()].reduce((sum, list) => sum + list.length, 0);
    },
  };
}

type StubElement = ReturnType<typeof element>;

function element(tag: string) {
  const target = eventTarget();
  const attrs = new Map<string, string>();
  const classes = new Set<string>();
  const captured = new Set<number>();
  const released: number[] = [];
  const children: StubElement[] = [];
  let removed = false;
  return {
    tag,
    className: "",
    hidden: false,
    disabled: false,
    type: "",
    textContent: "",
    scrollTop: 0,
    scrollHeight: 0,
    attrs,
    children,
    captured,
    released,
    get removed() {
      return removed;
    },
    classList: {
      toggle(name: string, force?: boolean): boolean {
        const next = force === undefined ? !classes.has(name) : force;
        if (next) classes.add(name);
        else classes.delete(name);
        return next;
      },
      contains(name: string): boolean {
        return classes.has(name);
      },
    },
    setAttribute(name: string, value: string): void {
      attrs.set(name, value);
    },
    getAttribute(name: string): string | null {
      return attrs.get(name) ?? null;
    },
    append(...nodes: StubElement[]): void {
      children.push(...nodes);
    },
    addEventListener: target.addEventListener,
    removeEventListener: target.removeEventListener,
    dispatch: target.dispatch,
    listenerCount: target.count,
    setPointerCapture(id: number): void {
      captured.add(id);
    },
    releasePointerCapture(id: number): void {
      released.push(id);
    },
    remove(): void {
      removed = true;
    },
  };
}

function findByClass(root: StubElement, className: string): StubElement {
  if (root.className.split(/\s+/).includes(className)) {
    return root;
  }
  for (const child of root.children) {
    const found = findByClassOrNull(child, className);
    if (found !== null) return found;
  }
  assert.fail(`no element with class ${className}`);
}

function findByClassOrNull(root: StubElement, className: string): StubElement | null {
  if (root.className.split(/\s+/).includes(className)) {
    return root;
  }
  for (const child of root.children) {
    const found = findByClassOrNull(child, className);
    if (found !== null) return found;
  }
  return null;
}

function pointerEvent(overrides: Record<string, unknown> = {}) {
  const event = {
    pointerId: 1,
    isPrimary: true,
    button: 0,
    prevented: false,
    preventDefault() {
      event.prevented = true;
    },
    ...overrides,
  };
  return event;
}

function browserEnv(options: { status?: DictationStatus; audio?: boolean } = {}) {
  const events: string[] = [];
  const worklets: { port: { onmessage: ((event: { data: unknown }) => void) | null } }[] = [];
  const sockets: {
    url: string;
    readyState: number;
    binaryType: string;
    sent: (string | Uint8Array)[];
    closeCount: number;
    open(): void;
    message(data: unknown): void;
    error(): void;
    closeFromServer(): void;
  }[] = [];
  const contexts: { sampleRate: number; state: string; resumes: number; closes: number }[] = [];
  const statusCalls: number[] = [];
  const inserts: string[] = [];
  const layouts: number[] = [];
  const timers = new Map<number, { cb: () => void; ms: number }>();
  let nextTimer = 0;
  let getUserMediaCalls = 0;
  let statusResult: DictationStatus | null = options.status ?? {
    available: true,
    backend: "cpu",
  };
  let insertResult = true;

  class StubAudioContext {
    sampleRate: number;
    state = "suspended";
    destination = {};
    audioWorklet = { addModule: async () => {} };
    constructor(opts?: { sampleRate?: number }) {
      this.sampleRate = opts?.sampleRate ?? 48000;
      events.push("audio-context");
    }
    createMediaStreamSource() {
      return { connect() {}, disconnect() {} };
    }
    createGain() {
      return { gain: { value: 0 }, connect() {}, disconnect() {} };
    }
    resume() {
      events.push("resume");
      this.state = "running";
      return Promise.resolve();
    }
    close() {
      events.push("close");
      return Promise.resolve();
    }
  }
  class CountingAudioContext extends StubAudioContext {
    record: { sampleRate: number; state: string; resumes: number; closes: number };
    constructor(opts?: { sampleRate?: number }) {
      super(opts);
      this.record = { sampleRate: this.sampleRate, state: this.state, resumes: 0, closes: 0 };
      contexts.push(this.record);
    }
    resume() {
      this.record.resumes += 1;
      this.record.state = "running";
      return super.resume();
    }
    close() {
      this.record.closes += 1;
      return super.close();
    }
  }

  class StubAudioWorkletNode {
    port = { onmessage: null as ((event: { data: unknown }) => void) | null };
    constructor() {
      events.push("worklet-node");
      worklets.push(this);
    }
    connect() {}
    disconnect() {}
  }

  class StubWebSocket {
    static OPEN = 1;
    url: string;
    readyState = 0;
    binaryType = "";
    sent: (string | Uint8Array)[] = [];
    closeCount = 0;
    target = eventTarget();
    constructor(url: string) {
      this.url = url;
      events.push("websocket");
      sockets.push(this);
    }
    addEventListener(type: string, listener: Listener): void {
      this.target.addEventListener(type, listener);
    }
    send(data: string | Uint8Array): void {
      this.sent.push(data);
    }
    close(): void {
      this.closeCount += 1;
      this.readyState = 3;
    }
    open(): void {
      this.readyState = StubWebSocket.OPEN;
      this.target.dispatch("open", {});
    }
    message(data: unknown): void {
      this.target.dispatch("message", { data });
    }
    error(): void {
      this.target.dispatch("error", {});
    }
    closeFromServer(): void {
      this.readyState = 3;
      this.target.dispatch("close", {});
    }
  }

  const windowTarget = eventTarget();
  const documentTarget = eventTarget();
  const document = {
    hidden: false,
    createElement(tag: string): StubElement {
      return element(tag);
    },
    createElementNS(_ns: string, tag: string): StubElement {
      return element(tag);
    },
    addEventListener: documentTarget.addEventListener,
    removeEventListener: documentTarget.removeEventListener,
    dispatch: documentTarget.dispatch,
    listenerCount: documentTarget.count,
  };
  const window = {
    addEventListener: windowTarget.addEventListener,
    removeEventListener: windowTarget.removeEventListener,
    dispatch: windowTarget.dispatch,
    listenerCount: windowTarget.count,
    setTimeout(cb: () => void, ms: number): number {
      nextTimer += 1;
      const id = nextTimer;
      timers.set(id, { cb, ms });
      return id;
    },
    clearTimeout(id: number): void {
      timers.delete(id);
    },
  };

  const restore = installGlobals({
    document,
    window,
    location: { protocol: "http:", host: "holosmith.test" },
    WebSocket: StubWebSocket,
    AudioContext: CountingAudioContext,
    AudioWorkletNode: StubAudioWorkletNode,
    navigator: {
      mediaDevices: {
        getUserMedia: async () => {
          getUserMediaCalls += 1;
          events.push("getUserMedia");
          if (!options.audio) {
            return new Promise(() => {});
          }
          return { getTracks: () => [] };
        },
      },
    },
  });

  const bar = mountDictationBar({
    status: async () => {
      statusCalls.push(1);
      return statusResult;
    },
    insert: (text) => {
      inserts.push(text);
      return insertResult;
    },
    onLayout: () => layouts.push(1),
  });
  const dock = bar.element;
  const mic = findByClass(dock, "dictation-mic");
  const notice = findByClass(dock, "dictation-notice");
  const draft = findByClass(dock, "dictation-draft");

  return {
    bar,
    dock,
    mic,
    notice,
    draft,
    sockets,
    contexts,
    worklets,
    statusCalls,
    inserts,
    layouts,
    events,
    timers,
    document,
    window,
    get getUserMediaCalls() {
      return getUserMediaCalls;
    },
    setStatus(status: DictationStatus | null) {
      statusResult = status;
    },
    setInsertResult(result: boolean) {
      insertResult = result;
    },
    cleanup() {
      try {
        bar.dispose();
      } finally {
        restore();
      }
    },
  };
}

async function mountedReady() {
  const env = browserEnv();
  env.bar.setLive(true);
  await tick();
  assert.equal(env.mic.disabled, false);
  return env;
}

test("a disabled bar ignores pointerdown and still suppresses its context menu", async () => {
  const env = browserEnv({ status: { available: false, backend: "cpu" } });
  try {
    env.bar.setLive(true);
    await tick();
    assert.equal(env.mic.disabled, true);
    env.mic.dispatch("pointerdown", pointerEvent());
    assert.equal(env.sockets.length, 0);
    assert.equal(env.contexts.length, 0);
    const menu = pointerEvent();
    env.mic.dispatch("contextmenu", menu);
    assert.equal(menu.prevented, true);
  } finally {
    env.cleanup();
  }
});

test("pointerdown requires a primary left press and prepares audio synchronously before socket open", async () => {
  const env = await mountedReady();
  try {
    env.mic.dispatch("pointerdown", pointerEvent({ isPrimary: false }));
    env.mic.dispatch("pointerdown", pointerEvent({ button: 2 }));
    assert.equal(env.sockets.length, 0);
    assert.equal(env.contexts.length, 0);
    assert.equal(env.events.length, 0);

    const press = pointerEvent({ pointerId: 7 });
    env.mic.dispatch("pointerdown", press);
    assert.equal(press.prevented, true);
    assert.deepEqual([...env.mic.captured], [7]);
    assert.equal(env.sockets.length, 1);
    const ws = env.sockets[0]!;
    assert.equal(ws.url, "ws://holosmith.test/api/dictation/stream");
    assert.equal(ws.binaryType, "arraybuffer");
    assert.equal(env.contexts.length, 1);
    assert.equal(env.contexts[0]!.sampleRate, 16000);
    assert.equal(env.contexts[0]!.resumes, 1);
    assert.equal(env.getUserMediaCalls, 0, "permission was requested before the socket opened");
    assert.equal(env.mic.getAttribute("aria-pressed"), "true");
    assert.equal(env.mic.classList.contains("holding"), true);

    ws.open();
    assert.equal(env.getUserMediaCalls, 1, "permission was not requested after the socket opened");
  } finally {
    env.cleanup();
  }
});

test("pointerup releases capture from anywhere and the button's own pointerup also commits", async () => {
  const env = await mountedReady();
  try {
    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 11 }));
    const ws = env.sockets[0]!;
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 12 }));
    assert.deepEqual(env.mic.released, []);
    assert.equal(env.mic.getAttribute("aria-pressed"), "true");
    assert.equal(ws.closeCount, 0);

    env.window.dispatch("pointerup", pointerEvent({ pointerId: 11 }));
    assert.deepEqual(env.mic.released, [11]);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.mic.classList.contains("holding"), false);
    assert.equal(ws.closeCount, 1);
    assert.equal(env.contexts[0]!.closes, 1);

    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 12 }));
    const second = env.sockets[1]!;
    env.mic.dispatch("pointerup", pointerEvent({ pointerId: 12 }));
    assert.deepEqual(env.mic.released, [11, 12]);
    assert.equal(second.closeCount, 1);
  } finally {
    env.cleanup();
  }
});

test("cancel sources close without stop, discard the draft and ignore late frames", async () => {
  const sources = [
    "pointercancel",
    "lostpointercapture",
    "blur",
    "visibilitychange",
    "pagehide",
  ] as const;
  for (const source of sources) {
    const env = await mountedReady();
    try {
      env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 5 }));
      const ws = env.sockets[0]!;
      ws.open();
      ws.message('{"partial":"draft"}');
      assert.equal(env.draft.textContent, "draft");

      if (source === "visibilitychange") {
        env.document.hidden = false;
        env.document.dispatch("visibilitychange", {});
        assert.equal(env.mic.getAttribute("aria-pressed"), "true", source);
        env.document.hidden = true;
        env.document.dispatch("visibilitychange", {});
      } else if (source === "blur" || source === "pagehide") {
        env.window.dispatch(source, {});
      } else {
        env.mic.dispatch(source, pointerEvent({ pointerId: 5 }));
      }

      assert.equal(ws.closeCount, 1, source);
      assert.equal(ws.sent.length, 0, source);
      assert.equal(env.mic.getAttribute("aria-pressed"), "false", source);
      assert.equal(env.draft.textContent, "", source);
      assert.equal(env.draft.hidden, true, source);
      ws.message('{"final":"late"}');
      assert.equal(env.inserts.length, 0, source);
    } finally {
      env.cleanup();
    }
  }
});

test("setLive shows and refreshes, hides and cancels, and is idempotent; dispose removes the dock and listeners", async () => {
  const env = browserEnv();
  try {
    assert.equal(env.dock.hidden, true);
    assert.equal(env.statusCalls.length, 0);
    assert.equal(env.layouts.length, 0);

    env.bar.setLive(true);
    assert.equal(env.dock.hidden, false);
    assert.equal(env.statusCalls.length, 1);
    assert.equal(env.layouts.length, 1);
    await tick();
    assert.equal(env.mic.disabled, false);

    env.bar.setLive(true);
    assert.equal(env.statusCalls.length, 1);
    assert.equal(env.layouts.length, 1);

    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 3 }));
    const ws = env.sockets[0]!;
    const layoutsBeforeHide = env.layouts.length;
    env.bar.setLive(false);
    assert.equal(env.dock.hidden, true);
    assert.equal(ws.closeCount, 1);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.layouts.length, layoutsBeforeHide + 1);

    env.bar.setLive(false);
    assert.equal(env.statusCalls.length, 1);
    env.bar.setLive(true);
    assert.equal(env.statusCalls.length, 2);
    assert.equal(env.dock.hidden, false);

    const micListeners = env.mic.listenerCount();
    const windowListeners = env.window.listenerCount();
    const documentListeners = env.document.listenerCount();
    assert.ok(micListeners > 0);
    assert.ok(windowListeners > 0);
    assert.ok(documentListeners > 0);
    env.bar.dispose();
    assert.equal(env.dock.removed, true);
    assert.equal(env.mic.listenerCount(), 0);
    assert.equal(env.window.listenerCount(), 0);
    assert.equal(env.document.listenerCount(), 0);
  } finally {
    env.cleanup();
  }
});

test("processing disables the button and swaps to the spinner until the final arrives", async () => {
  const env = browserEnv({ audio: true });
  try {
    env.bar.setLive(true);
    await tick();
    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 3 }));
    const ws = env.sockets[0]!;
    ws.open();
    await tick();
    assert.equal(env.worklets.length, 1);
    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    assert.equal(ws.sent.length, 1, "the worklet did not capture a chunk");
    assert.equal(env.mic.classList.contains("processing"), false);

    env.window.dispatch("pointerup", pointerEvent({ pointerId: 3 }));
    assert.equal(env.mic.disabled, true);
    assert.equal(env.mic.classList.contains("processing"), true);
    assert.equal(env.mic.getAttribute("aria-busy"), "true");
    const socketsBefore = env.sockets.length;
    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 4 }));
    assert.equal(env.sockets.length, socketsBefore, "a press during processing started another hold");

    ws.message('{"final":"done"}');
    assert.deepEqual(env.inserts, ["done"]);
    assert.equal(env.mic.disabled, false);
    assert.equal(env.mic.classList.contains("processing"), false);
    assert.equal(env.mic.getAttribute("aria-busy"), "false");
  } finally {
    env.cleanup();
  }
});

test("a final frame inserts sanitized text once through the terminal seam and shows the gone notice on refusal", async () => {
  const env = await mountedReady();
  try {
    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 2 }));
    const ws = env.sockets[0]!;
    ws.open();
    const layoutsBeforeDraft = env.layouts.length;
    ws.message('{"partial":"  hi\\n"}');
    assert.equal(env.draft.textContent, "hi");
    assert.equal(env.draft.hidden, false);
    assert.ok(env.layouts.length > layoutsBeforeDraft);

    ws.message('{"final":"  hi; there  "}');
    assert.deepEqual(env.inserts, ["hi; there"]);
    assert.equal(env.draft.hidden, true);
    assert.equal(env.draft.textContent, "");
    assert.equal(ws.closeCount, 1);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    env.mic.dispatch("pointerup", pointerEvent({ pointerId: 2 }));

    env.mic.dispatch("pointerdown", pointerEvent({ pointerId: 4 }));
    const second = env.sockets[1]!;
    second.open();
    env.setInsertResult(false);
    second.message('{"final":"kept"}');
    assert.deepEqual(env.inserts, ["hi; there", "kept"]);
    assert.equal(env.notice.hidden, false);
    assert.equal(env.notice.textContent, DICTATION_TERMINAL_GONE_NOTICE);
  } finally {
    env.cleanup();
  }
});
