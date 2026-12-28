// The dictation terminal bar's browser adapter: pointer capture and release, gesture-time audio preparation,
// cancellation on blur/visibility/pagehide, setLive's dock lifecycle and the final-frame insert wiring. No browser is
// in the gate, so the DOM, WebSocket, AudioContext and permission prompt are stubs installed for each test and removed
// afterwards.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  DICTATION_EMPTY_NOTICE,
  DICTATION_FAILED_NOTICE,
  DICTATION_MAX_NOTICE,
  DICTATION_TERMINAL_GONE_NOTICE,
} from "../src/copy.ts";
import {
  DICTATION_MAX_HOLD_MS,
  DICTATION_STOP_FRAME,
  type DictationStatus,
} from "../src/dictation.ts";
import { DICTATION_CAPTURE_STALL_MS } from "../src/dictation-client.ts";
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
      captured.delete(id);
      target.dispatch("lostpointercapture", { pointerId: id });
    },
    remove(): void {
      removed = true;
      for (const child of children) {
        child.remove();
      }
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

type AudioParamCall = { method: string; value: number; time: number };

type StubAudioParam = {
  value: number;
  calls: AudioParamCall[];
  setValueAtTime(value: number, time: number): void;
  linearRampToValueAtTime(value: number, time: number): void;
};

type StubOscillator = {
  type: string;
  frequency: StubAudioParam;
  connections: unknown[];
  startedAt: number | null;
  stoppedAt: number | null;
  connect(target: unknown): void;
  start(time: number): void;
  stop(time: number): void;
};

type StubGain = {
  gain: StubAudioParam;
  connections: unknown[];
  connect(target: unknown): void;
  disconnect(): void;
};

type AudioContextRole = "cue" | "capture";

type AudioContextRecord = {
  role: AudioContextRole;
  sampleRate: number;
  state: string;
  setState(state: string): void;
  resumes: number;
  closes: number;
  currentTime: number;
  destination: object;
  oscillators: StubOscillator[];
  gains: StubGain[];
  target: ReturnType<typeof eventTarget>;
};

function stubAudioParam(initial: number): StubAudioParam {
  const param: StubAudioParam = {
    value: initial,
    calls: [],
    setValueAtTime(value: number, time: number) {
      param.calls.push({ method: "setValueAtTime", value, time });
      param.value = value;
    },
    linearRampToValueAtTime(value: number, time: number) {
      param.calls.push({ method: "linearRampToValueAtTime", value, time });
      param.value = value;
    },
  };
  return param;
}

function browserEnv(
  options: {
    status?: DictationStatus;
    audio?: boolean;
    track?: { readyState?: string; muted?: boolean };
    cue?: "normal" | "suspended" | "rejected" | "throws";
    captureFallback?: boolean;
    audioContext?: boolean;
    vibrate?: "normal" | "absent" | "throws";
    leading?: boolean;
  } = {},
) {
  const events: string[] = [];
  const expectedContextRoles: AudioContextRole[] = [];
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
  const contexts: AudioContextRecord[] = [];
  const vibrations: number[] = [];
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
  const tracks: {
    readyState: string;
    muted: boolean;
    stopCalls: number;
    stop(): void;
    addEventListener(type: string, listener: Listener): void;
    removeEventListener(type: string, listener: Listener): void;
    dispatch(type: string, event: unknown): void;
    listenerCount(type?: string): number;
  }[] = [];
  if (options.audio && options.track !== undefined) {
    const target = eventTarget();
    const track = {
      readyState: options.track.readyState ?? "live",
      muted: options.track.muted ?? false,
      stopCalls: 0,
      stop() {
        track.stopCalls += 1;
      },
      addEventListener: target.addEventListener,
      removeEventListener: target.removeEventListener,
      dispatch: target.dispatch,
      listenerCount: target.count,
    };
    tracks.push(track);
  }

  class StubAudioContext {
    sampleRate: number;
    state = "suspended";
    currentTime = 10;
    destination = {};
    audioWorklet = { addModule: async () => {} };
    target = eventTarget();
    isCue: boolean;
    record: AudioContextRecord;
    addEventListener(type: string, listener: Listener): void {
      this.target.addEventListener(type, listener);
    }
    removeEventListener(type: string, listener: Listener): void {
      this.target.removeEventListener(type, listener);
    }
    constructor(opts?: { sampleRate?: number }) {
      const role = expectedContextRoles[0];
      if (role === undefined) {
        throw new Error("unexpected AudioContext construction");
      }
      if (
        role === "capture" &&
        options.captureFallback === true &&
        opts?.sampleRate !== undefined
      ) {
        throw new Error("sample-rate audio context refused");
      }
      expectedContextRoles.shift();
      this.isCue = role === "cue";
      if (this.isCue && options.cue === "throws") {
        throw new Error("cue audio context refused");
      }
      this.sampleRate = opts?.sampleRate ?? 48000;
      const self = this;
      this.record = {
        role,
        sampleRate: this.sampleRate,
        state: this.state,
        setState(next: string) {
          self.state = next;
          self.record.state = next;
        },
        resumes: 0,
        closes: 0,
        currentTime: this.currentTime,
        destination: this.destination,
        oscillators: [],
        gains: [],
        target: this.target,
      };
      contexts.push(this.record);
      events.push("audio-context");
    }
    createMediaStreamSource() {
      return { connect() {}, disconnect() {} };
    }
    createGain(): StubGain {
      const node: StubGain = {
        gain: stubAudioParam(1),
        connections: [],
        connect(target: unknown) {
          node.connections.push(target);
        },
        disconnect() {},
      };
      this.record.gains.push(node);
      return node;
    }
    createOscillator(): StubOscillator {
      const node: StubOscillator = {
        type: "square",
        frequency: stubAudioParam(440),
        connections: [],
        startedAt: null,
        stoppedAt: null,
        connect(target: unknown) {
          node.connections.push(target);
        },
        start(time: number) {
          node.startedAt = time;
        },
        stop(time: number) {
          node.stoppedAt = time;
        },
      };
      this.record.oscillators.push(node);
      return node;
    }
    resume() {
      events.push("resume");
      this.record.resumes += 1;
      if (this.isCue && options.cue === "rejected") {
        return Promise.reject(new Error("audio resume refused"));
      }
      if (this.isCue && options.cue === "suspended") {
        return Promise.resolve();
      }
      this.state = "running";
      this.record.state = this.state;
      return Promise.resolve();
    }
    close() {
      events.push("close");
      this.record.closes += 1;
      this.state = "closed";
      this.record.state = this.state;
      return Promise.resolve();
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

  const navigatorStub: Record<string, unknown> = {
    mediaDevices: {
      getUserMedia: async () => {
        getUserMediaCalls += 1;
        events.push("getUserMedia");
        if (!options.audio) {
          return new Promise(() => {});
        }
        return { getTracks: () => tracks };
      },
    },
  };
  if (options.vibrate !== "absent") {
    navigatorStub.vibrate = (pattern: number) => {
      vibrations.push(pattern);
      if (options.vibrate === "throws") {
        throw new Error("vibration refused");
      }
      return true;
    };
  }

  const restore = installGlobals({
    document,
    window,
    location: { protocol: "http:", host: "holosmith.test" },
    WebSocket: StubWebSocket,
    AudioContext: options.audioContext === false ? undefined : StubAudioContext,
    AudioWorkletNode: StubAudioWorkletNode,
    navigator: navigatorStub,
  });

  const leading = options.leading === true ? document.createElement("button") : undefined;
  const bar = mountDictationBar({
    leading,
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
  const overlay = findByClass(dock, "dictation-overlay");

  return {
    bar,
    dock,
    leading,
    mic,
    notice,
    draft,
    overlay,
    sockets,
    contexts,
    tracks,
    press(roles: AudioContextRole[], overrides: Record<string, unknown> = {}) {
      expectedContextRoles.push(...roles);
      const event = pointerEvent(overrides);
      mic.dispatch("pointerdown", event);
      assert.equal(
        expectedContextRoles.length,
        0,
        "a press did not construct every expected AudioContext",
      );
      return event;
    },
    vibrations,
    worklets,
    statusCalls,
    inserts,
    layouts,
    events,
    timers,
    document,
    window,
    fireTimer(ms: number) {
      const entry = [...timers.entries()].find(([, timer]) => timer.ms === ms);
      assert.notEqual(entry, undefined, `no timer for ${ms} ms`);
      const [id, timer] = entry!;
      timers.delete(id);
      timer.cb();
    },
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

function cueContextOf(env: ReturnType<typeof browserEnv>): AudioContextRecord {
  const cue = env.contexts.find((context) => context.role === "cue");
  assert.notEqual(cue, undefined, "no cue AudioContext");
  return cue!;
}

function microphoneContextOf(env: ReturnType<typeof browserEnv>): AudioContextRecord {
  const microphone = env.contexts.find((context) => context.role === "capture");
  assert.notEqual(microphone, undefined, "no microphone AudioContext");
  return microphone!;
}

function cueShape(context: AudioContextRecord, index: number) {
  const oscillator = context.oscillators[index]!;
  const gain = context.gains[index]!;
  return {
    type: oscillator.type,
    frequency: oscillator.frequency.calls,
    gain: gain.gain.calls,
    start: oscillator.startedAt,
    stop: oscillator.stoppedAt,
    oscillatorToGain: oscillator.connections.length === 1 && oscillator.connections[0] === gain,
    gainToDestination: gain.connections.length === 1 && gain.connections[0] === context.destination,
  };
}

function assertCueTimes(calls: AudioParamCall[], expected: AudioParamCall[]): void {
  assert.equal(calls.length, expected.length);
  for (let index = 0; index < expected.length; index += 1) {
    const actual = calls[index]!;
    const want = expected[index]!;
    assert.equal(actual.method, want.method, `cue call ${index} method`);
    assert.equal(actual.value, want.value, `cue call ${index} value`);
    assert.ok(
      Math.abs(actual.time - want.time) < 1e-9,
      `cue call ${index} time ${actual.time} is not ${want.time}`,
    );
  }
}

async function beginHold(
  env: ReturnType<typeof browserEnv>,
  pointerId = 1,
  roles: AudioContextRole[] = ["cue", "capture"],
) {
  env.press(roles, { pointerId });
  const ws = env.sockets.at(-1);
  assert.notEqual(ws, undefined, "no socket was opened");
  ws!.open();
  await tick();
  assert.equal(env.overlay.hidden, false, "the hold did not enter listening");
  return ws!;
}

async function mountedReady(options: Parameters<typeof browserEnv>[0] = {}) {
  const env = browserEnv(options);
  env.bar.setLive(true);
  await tick();
  assert.equal(env.mic.disabled, false);
  return env;
}

test("an optional leading control sits immediately before the microphone and leaves with the dock", () => {
  const plain = browserEnv();
  try {
    const bar = findByClass(plain.dock, "terminal-bar");
    assert.deepEqual(bar.children, [plain.mic]);
  } finally {
    plain.cleanup();
  }

  const env = browserEnv({ leading: true });
  try {
    const bar = findByClass(env.dock, "terminal-bar");
    assert.equal(env.leading !== undefined, true);
    assert.deepEqual(bar.children, [env.leading, env.mic]);
    env.bar.dispose();
    assert.equal(env.dock.removed, true);
    assert.equal(env.leading!.removed, true);
  } finally {
    env.cleanup();
  }
});

test("a disabled bar ignores pointerdown and still suppresses its context menu", async () => {
  const env = browserEnv({ status: { available: false, backend: "cpu" } });
  try {
    env.bar.setLive(true);
    await tick();
    assert.equal(env.mic.disabled, true);
    env.press([]);
    assert.equal(env.sockets.length, 0);
    assert.equal(env.contexts.length, 0);
    assert.equal(env.vibrations.length, 0);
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
    env.press([], { isPrimary: false });
    env.press([], { button: 2 });
    assert.equal(env.sockets.length, 0);
    assert.equal(env.contexts.length, 0);
    assert.equal(env.events.length, 0);

    const press = env.press(["cue", "capture"], { pointerId: 7 });
    assert.equal(press.prevented, true);
    assert.deepEqual([...env.mic.captured], [7]);
    assert.equal(env.sockets.length, 1);
    const ws = env.sockets[0]!;
    assert.equal(ws.url, "ws://holosmith.test/api/dictation/stream");
    assert.equal(ws.binaryType, "arraybuffer");
    assert.equal(env.contexts.length, 2);
    const cue = cueContextOf(env);
    const microphone = microphoneContextOf(env);
    assert.notEqual(cue, microphone);
    assert.equal(cue.sampleRate, 48000);
    assert.equal(cue.state, "running");
    assert.equal(cue.resumes, 1);
    assert.equal(microphone.sampleRate, 16000);
    assert.equal(microphone.resumes, 1);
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
    env.press(["cue", "capture"], { pointerId: 11 });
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
    assert.equal(microphoneContextOf(env).closes, 1);

    env.press(["capture"], { pointerId: 12 });
    const second = env.sockets[1]!;
    env.mic.dispatch("pointerup", pointerEvent({ pointerId: 12 }));
    assert.deepEqual(env.mic.released, [11, 12]);
    assert.equal(second.closeCount, 1);
    assert.equal(env.contexts.filter((context) => context.role === "capture").length, 2);
    assert.equal(cueContextOf(env).closes, 0);
  } finally {
    env.cleanup();
  }
});

test("cancel sources close without stop, discard the draft and ignore late frames", async () => {
  const sources = [
    "pointercancel",
    "blur",
    "visibilitychange",
    "pagehide",
  ] as const;
  for (const source of sources) {
    const env = await mountedReady({ audio: true });
    try {
      env.press(["cue", "capture"], { pointerId: 5 });
      const ws = env.sockets[0]!;
      ws.open();
      await tick();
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
      assert.deepEqual(env.mic.released, [5], source);
      assert.equal(env.mic.getAttribute("aria-pressed"), "false", source);
      assert.equal(env.draft.textContent, "", source);
      assert.equal(env.draft.hidden, true, source);
      assert.equal(env.overlay.hidden, true, source);
      assert.equal(cueContextOf(env).oscillators.length, 2, source);
      assert.deepEqual(env.vibrations, [30, 30], source);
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

    env.press(["cue", "capture"], { pointerId: 3 });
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
    env.press(["cue", "capture"], { pointerId: 3 });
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
    env.press([]);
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
    env.press(["cue", "capture"], { pointerId: 2 });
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

    env.press(["capture"], { pointerId: 4 });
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

test("the overlay is a hidden non-text child of the dock, shown only while listening without a layout", async () => {
  const env = await mountedReady({ audio: true });
  try {
    assert.ok(env.dock.children.includes(env.overlay));
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.overlay.getAttribute("aria-hidden"), "true");
    assert.equal(env.overlay.textContent, "");
    findByClass(env.overlay, "dictation-overlay-dot");
    const bars = findByClass(env.overlay, "dictation-overlay-bars");
    assert.equal(
      bars.children.filter((child) =>
        child.className.split(/\s+/).includes("dictation-overlay-bar"),
      ).length,
      3,
    );
    assert.equal(env.overlay.children.length, 2);

    const layoutsBefore = env.layouts.length;
    const ws = await beginHold(env, 3);
    assert.equal(env.overlay.hidden, false);
    assert.equal(env.layouts.length, layoutsBefore, "showing the overlay refit the terminal");

    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 3 }));
    assert.equal(env.mic.classList.contains("processing"), true);
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.layouts.length, layoutsBefore, "hiding the overlay refit the terminal");

    ws.message('{"final":"ok"}');
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.layouts.length, layoutsBefore);
  } finally {
    env.cleanup();
  }
});

test("the overlay hides on max hold, socket loss, final and setLive(false)", async () => {
  {
    const env = await mountedReady({ audio: true });
    try {
      await beginHold(env, 4);
      env.fireTimer(DICTATION_MAX_HOLD_MS);
      assert.equal(env.overlay.hidden, true);
    } finally {
      env.cleanup();
    }
  }
  for (const source of ["error", "close"] as const) {
    const env = await mountedReady({ audio: true });
    try {
      const ws = await beginHold(env, 4);
      if (source === "error") {
        ws.error();
      } else {
        ws.closeFromServer();
      }
      assert.equal(env.overlay.hidden, true, source);
    } finally {
      env.cleanup();
    }
  }
  {
    const env = await mountedReady({ audio: true });
    try {
      const ws = await beginHold(env, 4);
      ws.message('{"final":"done"}');
      assert.equal(env.overlay.hidden, true);
    } finally {
      env.cleanup();
    }
  }
  {
    const env = await mountedReady({ audio: true });
    try {
      await beginHold(env, 4);
      env.bar.setLive(false);
      assert.equal(env.dock.hidden, true);
      assert.equal(env.overlay.hidden, true);
    } finally {
      env.cleanup();
    }
  }
});

test("max hold while connecting closes the pending hold without feedback and keeps the overlay hidden", async () => {
  const env = await mountedReady();
  try {
    env.press(["cue", "capture"], { pointerId: 14 });
    const cue = cueContextOf(env);
    const microphone = microphoneContextOf(env);
    const ws = env.sockets[0]!;
    ws.open();
    await tick();
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.classList.contains("holding"), true);
    assert.equal(cue.oscillators.length, 0);
    assert.deepEqual(env.vibrations, []);

    env.fireTimer(DICTATION_MAX_HOLD_MS);
    assert.equal(ws.closeCount, 1);
    assert.equal(microphone.closes, 1);
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.classList.contains("holding"), false);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.notice.hidden, false);
    assert.equal(env.notice.textContent, DICTATION_MAX_NOTICE);
    assert.equal(cue.oscillators.length, 0);
    assert.deepEqual(env.vibrations, []);
  } finally {
    env.cleanup();
  }
});

test("releasing a listening hold with no captured audio hides the overlay, shows the empty notice and refreshes", async () => {
  const env = await mountedReady({ audio: true });
  try {
    const ws = await beginHold(env, 15);
    assert.equal(env.overlay.hidden, false);
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 15 }));
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.classList.contains("processing"), false);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(ws.sent.length, 0);
    assert.equal(ws.closeCount, 1);
    assert.equal(cueContextOf(env).oscillators.length, 2);
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.equal(env.notice.hidden, false);
    assert.equal(env.notice.textContent, DICTATION_EMPTY_NOTICE);
    await tick();
    assert.equal(env.statusCalls.length, 2);
  } finally {
    env.cleanup();
  }
});

test("a 16 kHz-less capture fallback is tagged as the microphone, not the cue", async () => {
  const env = await mountedReady({ audio: true, captureFallback: true });
  try {
    const ws = await beginHold(env, 13);
    const cue = cueContextOf(env);
    const microphone = microphoneContextOf(env);
    assert.notEqual(cue, microphone);
    assert.equal(cue.sampleRate, 48000);
    assert.equal(microphone.sampleRate, 48000);
    assert.equal(cue.oscillators.length, 1);
    assert.equal(microphone.oscillators.length, 0);
    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 13 }));
    assert.equal(microphone.closes, 1);
    assert.equal(cue.closes, 0);
    assert.equal(cue.oscillators.length, 2);
    ws.message('{"final":"ok"}');
  } finally {
    env.cleanup();
  }
});

test("listening plays one 880 Hz sine cue and a 30 ms vibration, and release stops with the identical cue", async () => {
  const env = await mountedReady({ audio: true });
  try {
    const layoutsBefore = env.layouts.length;
    env.press(["cue", "capture"], { pointerId: 3 });
    const cue = cueContextOf(env);
    assert.equal(cue.oscillators.length, 0, "cue played before listening");
    assert.deepEqual(env.vibrations, [], "vibration fired before listening");
    const ws = env.sockets[0]!;
    ws.open();
    assert.equal(cue.oscillators.length, 0, "cue played before audio resolved");
    assert.deepEqual(env.vibrations, []);
    await tick();
    assert.equal(env.overlay.hidden, false);
    assert.equal(cue.oscillators.length, 1);
    assert.deepEqual(env.vibrations, [30]);

    const now = cue.currentTime;
    const first = cueShape(cue, 0);
    assert.equal(first.type, "sine");
    assert.equal(first.start, now);
    assert.ok(first.stop !== null && Math.abs(first.stop - (now + 0.08)) < 1e-9);
    assert.equal(first.oscillatorToGain, true);
    assert.equal(first.gainToDestination, true);
    assertCueTimes(first.frequency, [{ method: "setValueAtTime", value: 880, time: now }]);
    assertCueTimes(first.gain, [
      { method: "setValueAtTime", value: 0, time: now },
      { method: "linearRampToValueAtTime", value: 0.08, time: now + 0.008 },
      { method: "setValueAtTime", value: 0.08, time: now + 0.055 },
      { method: "linearRampToValueAtTime", value: 0, time: now + 0.08 },
    ]);

    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 3 }));
    assert.equal(env.overlay.hidden, true);
    assert.equal(cue.oscillators.length, 2);
    assert.equal(cue.gains.length, 2);
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.deepEqual(cueShape(cue, 1), first);

    ws.message('{"final":"ok"}');
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 3 }));
    assert.equal(cue.oscillators.length, 2, "a stop cue played twice");
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.equal(env.layouts.length, layoutsBefore);
  } finally {
    env.cleanup();
  }
});

test("a hold that stays connecting fires no start or stop feedback", async () => {
  const env = await mountedReady();
  try {
    env.press(["cue", "capture"], { pointerId: 9 });
    const cue = cueContextOf(env);
    const ws = env.sockets[0]!;
    ws.open();
    await tick();
    assert.equal(env.overlay.hidden, true);
    assert.equal(cue.oscillators.length, 0);
    assert.deepEqual(env.vibrations, []);
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 9 }));
    assert.equal(env.overlay.hidden, true);
    assert.equal(cue.oscillators.length, 0);
    assert.deepEqual(env.vibrations, []);
  } finally {
    env.cleanup();
  }
});

test("a suspended or resume-rejecting cue context is a silent no-op and never blocks the hold", async () => {
  for (const cueOption of ["suspended", "rejected"] as const) {
    const env = await mountedReady({ audio: true, cue: cueOption });
    try {
      env.press(["cue", "capture"], { pointerId: 6 });
      const cue = cueContextOf(env);
      assert.equal(cue.state, "suspended", cueOption);
      assert.equal(cue.resumes, 1, cueOption);
      const ws = env.sockets[0]!;
      ws.open();
      await tick();
      assert.equal(env.overlay.hidden, false, cueOption);
      assert.equal(cue.oscillators.length, 0, cueOption);
      assert.deepEqual(env.vibrations, [30], cueOption);
      env.window.dispatch("pointerup", pointerEvent({ pointerId: 6 }));
      assert.equal(env.overlay.hidden, true, cueOption);
      assert.equal(cue.oscillators.length, 0, cueOption);
      assert.deepEqual(env.vibrations, [30, 30], cueOption);
    } finally {
      env.cleanup();
    }
  }
});

test("a refused cue context construction is swallowed while the hold and microphone still work", async () => {
  const env = await mountedReady({ audio: true, cue: "throws" });
  try {
    const ws = await beginHold(env, 5);
    assert.equal(env.contexts.filter((context) => context.role === "cue").length, 0);
    assert.equal(env.overlay.hidden, false);
    assert.deepEqual(env.vibrations, [30]);
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 5 }));
    assert.equal(env.overlay.hidden, true);
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.equal(ws.closeCount, 1);
  } finally {
    env.cleanup();
  }
});

test("pointerdown without AudioContext does not throw and shows the failure with no feedback", async () => {
  const env = await mountedReady({ audioContext: false });
  try {
    env.press([], { pointerId: 8 });
    assert.equal(env.sockets.length, 1);
    assert.equal(env.sockets[0]!.closeCount, 1);
    assert.equal(env.notice.hidden, false);
    assert.equal(env.notice.textContent, DICTATION_FAILED_NOTICE);
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.contexts.length, 0);
    assert.deepEqual(env.vibrations, []);
  } finally {
    env.cleanup();
  }
});

test("missing or throwing navigator.vibrate is swallowed while the cue and hold still work", async () => {
  for (const vibrateOption of ["absent", "throws"] as const) {
    const env = await mountedReady({ audio: true, vibrate: vibrateOption });
    try {
      await beginHold(env, 7);
      const cue = cueContextOf(env);
      assert.equal(env.overlay.hidden, false, vibrateOption);
      assert.equal(cue.oscillators.length, 1, vibrateOption);
      assert.deepEqual(env.vibrations, vibrateOption === "absent" ? [] : [30], vibrateOption);
      env.window.dispatch("pointerup", pointerEvent({ pointerId: 7 }));
      assert.equal(env.overlay.hidden, true, vibrateOption);
      assert.equal(cue.oscillators.length, 2, vibrateOption);
      assert.deepEqual(
        env.vibrations,
        vibrateOption === "absent" ? [] : [30, 30],
        vibrateOption,
      );
    } finally {
      env.cleanup();
    }
  }
});

test("dispose closes the cue context, suppresses stop feedback and removes the dock with its overlay", async () => {
  const env = await mountedReady({ audio: true });
  try {
    await beginHold(env, 9);
    const cue = cueContextOf(env);
    assert.equal(cue.closes, 0);
    assert.equal(cue.oscillators.length, 1);
    assert.deepEqual(env.vibrations, [30]);
    env.bar.dispose();
    assert.equal(env.dock.removed, true);
    assert.ok(env.dock.children.includes(env.overlay));
    assert.equal(cue.closes, 1);
    assert.equal(cue.state, "closed");
    assert.equal(cue.oscillators.length, 1, "dispose played a stop cue");
    assert.deepEqual(env.vibrations, [30], "dispose vibrated");
    assert.equal(env.mic.listenerCount(), 0);
    assert.equal(env.window.listenerCount(), 0);
    assert.equal(env.document.listenerCount(), 0);
    env.bar.dispose();
    assert.equal(cue.closes, 1, "a second dispose closed the cue context twice");
  } finally {
    env.cleanup();
  }
});

test("the cue context is reused across holds and closed on dispose while each hold gets its own capture context", async () => {
  const env = await mountedReady({ audio: true });
  try {
    await beginHold(env, 11);
    const cue = cueContextOf(env);
    assert.equal(env.contexts.length, 2);
    assert.equal(cue.resumes, 1);
    const firstMic = microphoneContextOf(env);
    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 11 }));
    assert.equal(firstMic.closes, 1);
    assert.equal(cue.closes, 0);
    env.sockets[0]!.message('{"final":"one"}');

    await beginHold(env, 12, ["capture"]);
    assert.equal(env.contexts.length, 3);
    assert.equal(env.contexts.filter((context) => context.role === "cue").length, 1);
    assert.equal(cue.resumes, 1, "the running cue context was resumed again");
    const microphones = env.contexts.filter((context) => context.role === "capture");
    assert.equal(microphones.length, 2);
    assert.notEqual(microphones[1], firstMic);
    env.window.dispatch("pointerup", pointerEvent({ pointerId: 12 }));
    assert.equal(microphones[1]!.closes, 1);
    assert.equal(cue.oscillators.length, 4);
    assert.deepEqual(env.vibrations, [30, 30, 30, 30]);
    assert.equal(cue.closes, 0);

    env.bar.dispose();
    assert.equal(cue.closes, 1);
  } finally {
    env.cleanup();
  }
});

test("track end or mute or capture context suspension ends listening, hides the overlay, cues stop and closes without stop", async () => {
  for (const cause of ["ended", "mute", "suspended"] as const) {
    const env = await mountedReady({ audio: true, track: {} });
    try {
      const ws = await beginHold(env, 21);
      assert.equal(env.overlay.hidden, false, cause);
      assert.equal(cueContextOf(env).oscillators.length, 1, cause);
      assert.deepEqual(env.vibrations, [30], cause);
      env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
      assert.equal(ws.sent.length, 1, cause);
      ws.message('{"partial":"draft"}');
      assert.equal(env.draft.textContent, "draft", cause);

      const microphone = microphoneContextOf(env);
      if (cause === "ended") {
        env.tracks[0]!.dispatch("ended", {});
      } else if (cause === "mute") {
        env.tracks[0]!.dispatch("mute", {});
      } else {
        microphone.setState("suspended");
        microphone.target.dispatch("statechange", {});
      }

      assert.equal(env.overlay.hidden, true, cause);
      assert.equal(env.mic.classList.contains("holding"), false, cause);
      assert.equal(env.mic.classList.contains("processing"), false, cause);
      assert.equal(env.mic.getAttribute("aria-pressed"), "false", cause);
      assert.equal(env.draft.hidden, true, cause);
      assert.equal(env.draft.textContent, "", cause);
      assert.equal(env.notice.hidden, false, cause);
      assert.equal(env.notice.textContent, DICTATION_FAILED_NOTICE, cause);
      assert.equal(ws.closeCount, 1, cause);
      assert.equal(ws.sent.length, 1, `${cause} sent the flushed tail or a stop frame`);
      assert.equal(cueContextOf(env).oscillators.length, 2, cause);
      assert.deepEqual(env.vibrations, [30, 30], cause);
      assert.equal(microphone.closes, 1, cause);
      assert.equal(env.tracks[0]!.stopCalls, 1, cause);
      assert.equal(env.tracks[0]!.listenerCount(), 0, cause);
      assert.equal(microphone.target.count("statechange"), 0, cause);

      env.tracks[0]!.dispatch("ended", {});
      env.tracks[0]!.dispatch("mute", {});
      microphone.setState("suspended");
      microphone.target.dispatch("statechange", {});
      assert.equal(cueContextOf(env).oscillators.length, 2, `${cause} fired a second stop cue`);
      assert.equal(ws.closeCount, 1, cause);
      await tick();
      assert.equal(env.statusCalls.length, 2, cause);
    } finally {
      env.cleanup();
    }
  }
});

test("the capture stall watchdog in the bar ends listening with the failure notice and no stop frame", async () => {
  const env = await mountedReady({ audio: true });
  try {
    const ws = await beginHold(env, 23);
    assert.equal(env.overlay.hidden, false);
    const stallEntry = [...env.timers.entries()].find(
      ([, timer]) => timer.ms === DICTATION_CAPTURE_STALL_MS,
    );
    assert.notEqual(stallEntry, undefined, "the bar did not arm the capture stall timer");
    env.fireTimer(DICTATION_CAPTURE_STALL_MS);
    assert.equal(env.overlay.hidden, true);
    assert.equal(ws.closeCount, 1);
    assert.equal(ws.sent.length, 0);
    assert.equal(env.mic.classList.contains("holding"), false);
    assert.equal(env.mic.classList.contains("processing"), false);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.notice.hidden, false);
    assert.equal(env.notice.textContent, DICTATION_FAILED_NOTICE);
    assert.equal(cueContextOf(env).oscillators.length, 2);
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.equal(microphoneContextOf(env).closes, 1);
  } finally {
    env.cleanup();
  }
});

test("lostpointercapture while connecting closes the pending hold once and ignores later pointer events", async () => {
  const env = await mountedReady({ audio: true });
  try {
    env.press(["cue", "capture"], { pointerId: 61 });
    const ws = env.sockets[0]!;
    assert.equal(ws.closeCount, 0);
    env.mic.dispatch("lostpointercapture", pointerEvent({ pointerId: 61 }));

    assert.deepEqual(env.mic.released, []);
    assert.equal(ws.closeCount, 1);
    assert.equal(microphoneContextOf(env).closes, 1);
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.classList.contains("holding"), false);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.notice.hidden, true);
    assert.equal(cueContextOf(env).oscillators.length, 0);
    assert.deepEqual(env.vibrations, []);
    assert.equal(env.getUserMediaCalls, 0);

    env.window.dispatch("pointerup", pointerEvent({ pointerId: 61 }));
    env.mic.dispatch("pointercancel", pointerEvent({ pointerId: 61 }));
    env.mic.dispatch("lostpointercapture", pointerEvent({ pointerId: 61 }));
    assert.equal(ws.closeCount, 1);
    assert.equal(microphoneContextOf(env).closes, 1);
    assert.equal(env.statusCalls.length, 1);
    assert.equal(env.notice.hidden, true);
    assert.equal(cueContextOf(env).oscillators.length, 0);
  } finally {
    env.cleanup();
  }
});

test("lostpointercapture with zero captured audio empties through release once", async () => {
  const env = await mountedReady({ audio: true });
  try {
    const ws = await beginHold(env, 62);
    assert.equal(ws.sent.length, 0);
    env.mic.dispatch("lostpointercapture", pointerEvent({ pointerId: 62 }));

    assert.deepEqual(env.mic.released, []);
    assert.equal(ws.sent.length, 0);
    assert.equal(ws.closeCount, 1);
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.classList.contains("holding"), false);
    assert.equal(env.mic.classList.contains("processing"), false);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.notice.hidden, false);
    assert.equal(env.notice.textContent, DICTATION_EMPTY_NOTICE);
    assert.equal(cueContextOf(env).oscillators.length, 2);
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.equal(microphoneContextOf(env).closes, 1);
    await tick();
    assert.equal(env.statusCalls.length, 2);

    env.window.dispatch("pointerup", pointerEvent({ pointerId: 62 }));
    env.mic.dispatch("pointercancel", pointerEvent({ pointerId: 62 }));
    env.mic.dispatch("lostpointercapture", pointerEvent({ pointerId: 62 }));
    assert.equal(ws.sent.length, 0);
    assert.equal(ws.closeCount, 1);
    assert.equal(cueContextOf(env).oscillators.length, 2);
    assert.deepEqual(env.vibrations, [30, 30]);
    assert.equal(env.statusCalls.length, 2);
    assert.equal(env.notice.textContent, DICTATION_EMPTY_NOTICE);
    assert.deepEqual(env.mic.released, []);
  } finally {
    env.cleanup();
  }
});

test("lostpointercapture commits captured audio instead of canceling", async () => {
  const env = await mountedReady({ audio: true });
  try {
    const ws = await beginHold(env, 31);
    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    assert.equal(ws.sent.length, 1);

    env.mic.dispatch("lostpointercapture", pointerEvent({ pointerId: 99 }));
    assert.equal(ws.sent.length, 1, "a lostpointercapture for another pointer released the hold");
    assert.equal(ws.closeCount, 0);
    assert.equal(env.mic.classList.contains("processing"), false);

    env.mic.dispatch("lostpointercapture", pointerEvent({ pointerId: 31 }));
    assert.deepEqual(
      env.mic.released,
      [],
      "lostpointercapture tried to release a capture that was already lost",
    );
    assert.equal(ws.sent.length, 2);
    assert.equal(ws.sent[1], DICTATION_STOP_FRAME);
    assert.equal(ws.closeCount, 0);
    assert.equal(env.mic.classList.contains("processing"), true);
    assert.equal(env.mic.disabled, true);
    assert.equal(env.overlay.hidden, true);
    assert.equal(cueContextOf(env).oscillators.length, 2);
    assert.deepEqual(env.vibrations, [30, 30]);

    env.mic.dispatch("pointerup", pointerEvent({ pointerId: 31 }));
    assert.deepEqual(env.mic.released, [], "a late pointerup released the already-lost capture");
    assert.equal(ws.sent.length, 2);
    assert.equal(ws.closeCount, 0);

    ws.message('{"final":"committed"}');
    assert.deepEqual(env.inserts, ["committed"]);
    assert.equal(ws.closeCount, 1);
    assert.equal(env.mic.classList.contains("processing"), false);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(env.notice.hidden, true);
  } finally {
    env.cleanup();
  }
});

test("setLive(false) mid-hold releases pointer capture and a later press is accepted", async () => {
  const env = await mountedReady({ audio: true });
  try {
    const ws = await beginHold(env, 41);
    env.worklets[0]!.port.onmessage?.({ data: new Float32Array([0.5]) });
    assert.equal(ws.sent.length, 1);
    env.bar.setLive(false);
    assert.equal(env.dock.hidden, true);
    assert.deepEqual(env.mic.released, [41]);
    assert.equal(ws.closeCount, 1);
    assert.equal(ws.sent.length, 1, "setLive(false) sent audio or a stop frame");
    assert.equal(env.overlay.hidden, true);
    assert.equal(env.mic.getAttribute("aria-pressed"), "false");
    assert.equal(cueContextOf(env).oscillators.length, 2);

    env.bar.setLive(true);
    await tick();
    const next = env.press(["capture"], { pointerId: 42 });
    assert.equal(next.prevented, true);
    assert.equal(env.sockets.length, 2);
    assert.ok(env.mic.captured.has(42));
    const second = env.sockets[1]!;
    second.open();
    await tick();
    assert.equal(env.overlay.hidden, false);
  } finally {
    env.cleanup();
  }
});

test("dispose releases pointer capture and removes capture listeners before the dock is gone", async () => {
  const env = await mountedReady({ audio: true, track: {} });
  try {
    await beginHold(env, 51);
    const microphone = microphoneContextOf(env);
    assert.equal(env.tracks[0]!.listenerCount(), 2);
    assert.equal(microphone.target.count("statechange"), 1);
    const cue = cueContextOf(env);
    const oscillatorsBefore = cue.oscillators.length;
    const vibrationsBefore = [...env.vibrations];

    env.bar.dispose();
    assert.deepEqual(env.mic.released, [51]);
    assert.equal(env.tracks[0]!.listenerCount(), 0);
    assert.equal(microphone.target.count("statechange"), 0);
    assert.equal(env.tracks[0]!.stopCalls, 1);
    assert.equal(microphone.closes, 1);
    assert.equal(cue.closes, 1);
    assert.equal(cue.oscillators.length, oscillatorsBefore, "dispose played a stop cue");
    assert.deepEqual(env.vibrations, vibrationsBefore, "dispose vibrated");
    assert.equal(env.dock.removed, true);

    env.tracks[0]!.dispatch("ended", {});
    env.tracks[0]!.dispatch("mute", {});
    microphone.setState("suspended");
    microphone.target.dispatch("statechange", {});
    assert.equal(cue.oscillators.length, oscillatorsBefore);
    assert.deepEqual(env.vibrations, vibrationsBefore);
  } finally {
    env.cleanup();
  }
});
