// The dictation audio pipeline: 16 kHz s16le PCM conversion and chunking, microphone error classification, and the
// plain-JS AudioWorklet processor. No browser is in the gate, so the stream and the classifier are measured directly,
// and the worklet is exercised in a node vm with a stub processor base.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

import {
  DICTATION_MAX_CHUNK_BYTES,
  DICTATION_PROCESSOR,
  DICTATION_WORKLET_PATH,
} from "../src/dictation.ts";
import {
  MicrophoneError,
  micErrorKind,
  pcmStream,
  prepareMicrophone,
} from "../src/dictation-audio.ts";

function bytesOf(chunks: Uint8Array[]): Uint8Array {
  const length = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const joined = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    joined.set(chunk, offset);
    offset += chunk.length;
  }
  return joined;
}

function samplesOf(bytes: Uint8Array): number[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const samples: number[] = [];
  for (let offset = 0; offset < bytes.length; offset += 2) {
    samples.push(view.getInt16(offset, true));
  }
  return samples;
}

function constant(length: number, value: number): Float32Array {
  return new Float32Array(length).fill(value);
}

test("16 kHz is identity: s16le little-endian, clipped, and each push emits its complete samples", () => {
  const stream = pcmStream(16000);
  const pushed = stream.push(new Float32Array([-1, -0.5, 0, 0.5, 1, -2, 2]));
  assert.equal(pushed.length, 1);
  assert.deepEqual(
    samplesOf(pushed[0]),
    [-32768, -16384, 0, 16384, 32767, -32768, 32767],
  );
  assert.deepEqual(stream.flush(), []);
  assert.deepEqual(pcmStream(16000).push(new Float32Array(0)), []);
  assert.deepEqual(pcmStream(16000).flush(), []);
});

test("a push emits complete samples immediately, well before 64 KiB accumulates", () => {
  const identity = pcmStream(16000);
  const first = identity.push(constant(512, 0.25));
  assert.equal(first.length, 1);
  assert.equal(first[0].length, 1024);
  assert.equal(first[0].length % 2, 0);
  assert.deepEqual(samplesOf(first[0]).slice(0, 2), [8192, 8192]);

  const resampled = pcmStream(48000);
  const early = resampled.push(constant(512, 0.25));
  assert.equal(early.length, 1);
  assert.equal(early[0].length, 342);
  assert.equal(early[0].length % 2, 0);
});

test("large pushes split at the 64 KiB cap on even boundaries and flush is empty for identity", () => {
  const stream = pcmStream(16000);
  const exact = pcmStream(16000).push(constant(32768, 0.25));
  assert.equal(exact.length, 1);
  assert.equal(exact[0].length, DICTATION_MAX_CHUNK_BYTES);

  const big = stream.push(constant(40000, 0.25));
  assert.equal(big.length, 2);
  assert.equal(big[0].length, DICTATION_MAX_CHUNK_BYTES);
  assert.equal(big[1].length, 40000 * 2 - DICTATION_MAX_CHUNK_BYTES);
  for (const chunk of big) {
    assert.ok(chunk.length <= DICTATION_MAX_CHUNK_BYTES);
    assert.equal(chunk.length % 2, 0);
  }
  for (const sample of samplesOf(big[0])) {
    assert.equal(sample, 8192);
  }
  for (const sample of samplesOf(big[1])) {
    assert.equal(sample, 8192);
  }
  assert.deepEqual(stream.flush(), []);
});

test("many pushes keep every sample, never split a sample and never lose one", () => {
  const stream = pcmStream(16000);
  const pieces: Uint8Array[] = [];
  const totalSamples = 40000;
  for (let start = 0; start < totalSamples; start += 334) {
    const count = Math.min(334, totalSamples - start);
    pieces.push(...stream.push(constant(count, 0.1)));
  }
  pieces.push(...stream.flush());
  for (const chunk of pieces) {
    assert.ok(chunk.length <= DICTATION_MAX_CHUNK_BYTES);
    assert.equal(chunk.length % 2, 0);
  }
  assert.equal(bytesOf(pieces).length, totalSamples * 2);
});

test("48 kHz downsamples 480 samples to 160 samples and preserves a constant signal", () => {
  const stream = pcmStream(48000);
  const pushed = stream.push(constant(480, 0.25));
  const flushed = stream.flush();
  const bytes = bytesOf([...pushed, ...flushed]);
  assert.equal(bytes.length, 160 * 2);
  for (const sample of samplesOf(bytes)) {
    assert.equal(sample, 8192);
  }
});

test("streaming resampling across blocks matches one block, without a lost or duplicated sample", () => {
  const one = pcmStream(48000);
  const single = bytesOf([
    ...one.push(constant(480, -0.3)),
    ...one.flush(),
  ]);
  const split = pcmStream(48000);
  const across = bytesOf([
    ...split.push(constant(100, -0.3)),
    ...split.push(constant(380, -0.3)),
    ...split.flush(),
  ]);
  assert.deepEqual([...across], [...single]);
});

test("44.1 kHz output length is within one sample of the ratio and flush emits the endpoint", () => {
  const stream = pcmStream(44100);
  const pieces = [...stream.push(constant(4410, 0.5)), ...stream.flush()];
  const samples = samplesOf(bytesOf(pieces));
  assert.ok(Math.abs(samples.length - 4410 * (16000 / 44100)) <= 1);
  assert.equal(samples.length, 1600);

  const endpoint = pcmStream(32000);
  const endpointChunks = [
    ...endpoint.push(constant(3, 0.5)),
    ...endpoint.flush(),
  ];
  const endpointSamples = samplesOf(bytesOf(endpointChunks));
  assert.equal(endpointSamples.length, 2);
  assert.deepEqual(endpointSamples, [16384, 16384]);
});

test("microphone errors are classified as denied or failed", () => {
  for (const name of ["NotAllowedError", "SecurityError", "PermissionDeniedError"]) {
    assert.equal(micErrorKind({ name }), "denied", name);
    assert.equal(micErrorKind(new MicrophoneError("denied")), "denied");
  }
  for (const error of [
    { name: "NotFoundError" },
    { name: "AbortError" },
    new Error("nope"),
    null,
    undefined,
    {},
  ]) {
    assert.equal(micErrorKind(error), "failed", String(error));
  }
  assert.equal(micErrorKind(new MicrophoneError("failed")), "failed");
});

test("the worklet is plain self-contained JS registering the exact processor name", () => {
  const source = readFileSync(new URL("../public/dictation-worklet.js", import.meta.url), "utf8");
  assert.ok(!/(^|[^A-Za-z])import([^A-Za-z]|$)/.test(source), "the worklet has an import");
  assert.ok(!/require\s*\(/.test(source), "the worklet requires a module");
  assert.ok(source.includes('registerProcessor("holosmith-dictation-capture"'));
  assert.ok(source.includes(DICTATION_PROCESSOR));
  assert.equal(DICTATION_WORKLET_PATH, "/dictation-worklet.js");
});

test("the worklet averages channels into 512-frame mono blocks posted transferably", () => {
  const source = readFileSync(new URL("../public/dictation-worklet.js", import.meta.url), "utf8");
  let registered: { name: string; ctor: new () => { process(inputs: Float32Array[][]): boolean; port: { posted: { data: Float32Array; transfer: ArrayBuffer[] }[] } } } | null = null;
  class StubProcessor {
    port: { posted: { data: Float32Array; transfer: ArrayBuffer[] }[]; postMessage(data: Float32Array, transfer: ArrayBuffer[]): void };
    constructor() {
      const posted: { data: Float32Array; transfer: ArrayBuffer[] }[] = [];
      this.port = {
        posted,
        postMessage: (data: Float32Array, transfer: ArrayBuffer[]) => {
          posted.push({ data, transfer });
        },
      };
    }
  }
  const context = {
    AudioWorkletProcessor: StubProcessor,
    registerProcessor: (name: string, ctor: new () => object) => {
      registered = { name, ctor: ctor as never };
    },
    sampleRate: 48000,
    Float32Array,
  };
  vm.runInNewContext(source, context, { filename: "dictation-worklet.js" });
  assert.notEqual(registered, null);
  if (registered === null) return;
  assert.equal(registered.name, "holosmith-dictation-capture");
  const processor = new registered.ctor();
  const left = new Float32Array(128).fill(1);
  const right = new Float32Array(128).fill(0);
  for (let round = 0; round < 4; round += 1) {
    assert.equal(processor.process([[left, right]]), true);
  }
  assert.equal(processor.port.posted.length, 1);
  const posted = processor.port.posted[0]!;
  assert.equal(posted.data.length, 512);
  for (const value of posted.data) {
    assert.equal(value, 0.5);
  }
  assert.equal(posted.transfer.length, 1);
  assert.equal(posted.transfer[0], posted.data.buffer);
});

// Install browser globals for a test and put the original descriptors back afterwards, so the node gate measures the
// browser adapter through stubs and leaves no global it invented.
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

function eventTargetStub() {
  const listeners = new Map<string, (() => void)[]>();
  return {
    addEventListener(type: string, listener: () => void) {
      const list = listeners.get(type) ?? [];
      list.push(listener);
      listeners.set(type, list);
    },
    removeEventListener(type: string, listener: () => void) {
      const list = listeners.get(type) ?? [];
      listeners.set(
        type,
        list.filter((entry) => entry !== listener),
      );
    },
    dispatch(type: string) {
      for (const listener of [...(listeners.get(type) ?? [])]) {
        listener();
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

function trackStub(options: { readyState?: string; muted?: boolean } = {}) {
  const target = eventTargetStub();
  const track = {
    readyState: options.readyState ?? "live",
    muted: options.muted ?? false,
    stopCalls: 0,
    stop() {
      track.stopCalls += 1;
    },
    addEventListener: target.addEventListener,
    removeEventListener: target.removeEventListener,
    dispatch: target.dispatch,
    count: target.count,
  };
  return track;
}

function audioRig(
  options: {
    initialState?: string;
    resumeState?: string | null;
    tracks?: ReturnType<typeof trackStub>[];
  } = {},
) {
  const contextTarget = eventTargetStub();
  const tracks = options.tracks ?? [trackStub()];
  const initialState = options.initialState ?? "suspended";
  const resumeState = options.resumeState === undefined ? "running" : options.resumeState;
  let contextRef: { state: string } | null = null;
  let closeCalls = 0;
  class StubContext {
    sampleRate = 16000;
    state = initialState;
    destination = {};
    audioWorklet = { addModule: async () => {} };
    constructor() {
      contextRef = this;
    }
    addEventListener(type: string, listener: () => void) {
      contextTarget.addEventListener(type, listener);
    }
    removeEventListener(type: string, listener: () => void) {
      contextTarget.removeEventListener(type, listener);
    }
    resume() {
      if (resumeState !== null) {
        this.state = resumeState;
      }
      return Promise.resolve();
    }
    close() {
      closeCalls += 1;
      this.state = "closed";
      return Promise.resolve();
    }
    createMediaStreamSource() {
      return { connect() {}, disconnect() {} };
    }
    createGain() {
      return { gain: { value: 1 }, connect() {}, disconnect() {} };
    }
  }
  class StubWorkletNode {
    port = { onmessage: null as ((event: { data: unknown }) => void) | null };
    connect() {}
    disconnect() {}
  }
  const restore = installGlobals({
    AudioContext: StubContext,
    AudioWorkletNode: StubWorkletNode,
    navigator: {
      mediaDevices: {
        getUserMedia: async () => ({ getTracks: () => tracks }),
      },
    },
  });
  const prepared = prepareMicrophone();
  return {
    prepared,
    context: contextRef,
    contextTarget,
    tracks,
    get closeCalls() {
      return closeCalls;
    },
    setContextState(next: string) {
      if (contextRef !== null) {
        contextRef.state = next;
      }
    },
    restore,
  };
}

test("prepareMicrophone constructs and resumes synchronously, and start asks for permission and streams early", async () => {
  const events: string[] = [];
  let workletUrl = "";
  let lastWorklet: { port: { onmessage: ((event: { data: unknown }) => void) | null } } | null = null;
  class StubContext {
    sampleRate = 48000;
    state = "suspended";
    destination = {};
    audioWorklet = {
      addModule: async (path: string) => {
        events.push("addModule");
        workletUrl = path;
      },
    };
    constructor(options?: { sampleRate?: number }) {
      events.push(`construct:${options?.sampleRate ?? "default"}`);
    }
    addEventListener() {}
    removeEventListener() {}
    resume() {
      events.push("resume");
      this.state = "running";
      return Promise.resolve();
    }
    close() {
      events.push("close");
      return Promise.resolve();
    }
    createMediaStreamSource() {
      events.push("source");
      return {
        connect() {},
        disconnect() {
          events.push("source-disconnect");
        },
      };
    }
    createGain() {
      events.push("gain");
      return {
        gain: { value: 1 },
        connect() {},
        disconnect() {
          events.push("gain-disconnect");
        },
      };
    }
  }
  class StubWorkletNode {
    port: { onmessage: ((event: { data: unknown }) => void) | null } = { onmessage: null };
    constructor(_context: unknown, name: string) {
      events.push(`worklet:${name}`);
      lastWorklet = this;
    }
    connect() {}
    disconnect() {
      events.push("worklet-disconnect");
    }
  }
  const track = {
    readyState: "live",
    muted: false,
    stop: () => {
      events.push("track-stop");
    },
    addEventListener() {},
    removeEventListener() {},
  };
  const stream = {
    getTracks: () => [track],
  };
  const restore = installGlobals({
    AudioContext: StubContext,
    AudioWorkletNode: StubWorkletNode,
    navigator: {
      mediaDevices: {
        getUserMedia: async () => {
          events.push("getUserMedia");
          return stream;
        },
      },
    },
  });
  try {
    const prepared = prepareMicrophone();
    assert.deepEqual(events, ["construct:16000", "resume"]);

    const chunks: Uint8Array[] = [];
    const capture = await prepared.start(
      (bytes) => chunks.push(bytes),
      () => {},
    );
    assert.equal(workletUrl, DICTATION_WORKLET_PATH);
    assert.equal(events[2], "getUserMedia");
    assert.ok(events.indexOf("getUserMedia") < events.indexOf("addModule"));
    assert.ok(events.includes(`worklet:${DICTATION_PROCESSOR}`));
    assert.notEqual(lastWorklet, null);

    lastWorklet!.port.onmessage?.({ data: constant(512, 0.25) });
    assert.equal(chunks.length, 1);
    assert.equal(chunks[0]!.length, 342);
    assert.equal(chunks[0]!.length % 2, 0);

    const tail = capture.stop();
    assert.equal(tail.length, 0);
    assert.equal(events.filter((event) => event === "close").length, 1);
    assert.ok(events.includes("track-stop"));
    assert.equal(capture.stop().length, 0);
    assert.equal(events.filter((event) => event === "close").length, 1);
    lastWorklet!.port.onmessage?.({ data: constant(512, 0.25) });
    assert.equal(chunks.length, 1, "a worklet message after stop emitted audio");
  } finally {
    restore();
  }
});

test("cancelling a prepared microphone closes the context without requesting permission", async () => {
  let closes = 0;
  let resumes = 0;
  let asked = false;
  class StubContext {
    sampleRate = 16000;
    state = "running";
    destination = {};
    audioWorklet = { addModule: async () => {} };
    resume() {
      resumes += 1;
      return Promise.resolve();
    }
    close() {
      closes += 1;
      return Promise.resolve();
    }
  }
  const restore = installGlobals({
    AudioContext: StubContext,
    navigator: {
      mediaDevices: {
        getUserMedia: async () => {
          asked = true;
          return { getTracks: () => [] };
        },
      },
    },
  });
  try {
    const prepared = prepareMicrophone();
    prepared.cancel();
    prepared.cancel();
    assert.equal(closes, 1);
    assert.equal(resumes, 0);
    await assert.rejects(
      prepared.start(
        () => {},
        () => {},
      ),
      (error: unknown) => error instanceof MicrophoneError && error.kind === "failed",
    );
    assert.equal(asked, false);
  } finally {
    restore();
  }
});

test("prepareMicrophone falls back to the default context rate and a denied request rejects as denied", async () => {
  const events: string[] = [];
  let closes = 0;
  class StubContext {
    sampleRate = 44100;
    state = "running";
    destination = {};
    audioWorklet = {
      addModule: async () => {
        events.push("addModule");
      },
    };
    constructor(options?: { sampleRate?: number }) {
      if (options !== undefined) {
        events.push("reject-rate");
        throw new Error("sample rate unsupported");
      }
      events.push("fallback");
    }
    close() {
      closes += 1;
      return Promise.resolve();
    }
  }
  class StubWorkletNode {}
  const restore = installGlobals({
    AudioContext: StubContext,
    AudioWorkletNode: StubWorkletNode,
    navigator: {
      mediaDevices: {
        getUserMedia: async () => {
          events.push("getUserMedia");
          throw Object.assign(new Error("denied"), { name: "NotAllowedError" });
        },
      },
    },
  });
  try {
    const prepared = prepareMicrophone();
    assert.deepEqual(events, ["reject-rate", "fallback"]);
    await assert.rejects(
      prepared.start(
        () => {},
        () => {},
      ),
      (error: unknown) => error instanceof MicrophoneError && error.kind === "denied",
    );
    assert.deepEqual(events, ["reject-rate", "fallback", "getUserMedia"]);
    assert.equal(closes, 1);
  } finally {
    restore();
  }
});

test("capture reports loss once when a track ends or mutes or the context leaves running", async () => {
  for (const cause of ["ended", "mute", "suspended", "closed"] as const) {
    const rig = audioRig();
    try {
      let lost = 0;
      const capture = await rig.prepared.start(
        () => {},
        () => {
          lost += 1;
        },
      );
      const track = rig.tracks[0]!;
      assert.equal(rig.contextTarget.count("statechange"), 1, cause);
      assert.equal(track.count("ended"), 1, cause);
      assert.equal(track.count("mute"), 1, cause);
      if (cause === "ended") {
        track.dispatch("ended");
      } else if (cause === "mute") {
        track.dispatch("mute");
      } else {
        rig.setContextState(cause);
        rig.contextTarget.dispatch("statechange");
      }
      assert.equal(lost, 1, cause);
      track.dispatch("ended");
      track.dispatch("mute");
      rig.setContextState("suspended");
      rig.contextTarget.dispatch("statechange");
      assert.equal(lost, 1, `${cause} fired onLost more than once`);
      capture.stop();
    } finally {
      rig.restore();
    }
  }
});

test("a statechange while the context stays running is not loss, and stop removes every listener", async () => {
  const rig = audioRig();
  try {
    let lost = 0;
    const capture = await rig.prepared.start(
      () => {},
      () => {
        lost += 1;
      },
    );
    const track = rig.tracks[0]!;
    rig.setContextState("running");
    rig.contextTarget.dispatch("statechange");
    assert.equal(lost, 0);

    capture.stop();
    assert.equal(rig.contextTarget.count("statechange"), 0);
    assert.equal(track.count(), 0);
    assert.equal(track.stopCalls, 1);
    assert.equal(rig.closeCalls, 1);

    rig.setContextState("suspended");
    rig.contextTarget.dispatch("statechange");
    track.dispatch("ended");
    track.dispatch("mute");
    assert.equal(lost, 0, "an event after stop reported loss");
  } finally {
    rig.restore();
  }
});

test("start rejects as failed when the context is not running or a track is muted or ended", async () => {
  const cases = [
    { name: "context stays suspended", options: { resumeState: null } },
    { name: "ended track", options: { tracks: [trackStub({ readyState: "ended" })] } },
    { name: "muted track", options: { tracks: [trackStub({ muted: true })] } },
  ];
  for (const { name, options } of cases) {
    const rig = audioRig(options);
    try {
      let lost = 0;
      await assert.rejects(
        rig.prepared.start(
          () => {},
          () => {
            lost += 1;
          },
        ),
        (error: unknown) => error instanceof MicrophoneError && error.kind === "failed",
        name,
      );
      assert.equal(lost, 0, name);
      assert.equal(rig.tracks[0]!.stopCalls, 1, `${name} did not stop the track`);
      assert.equal(rig.closeCalls, 1, `${name} did not close the context`);
      assert.equal(rig.contextTarget.count(), 0, `${name} leaked a context listener`);
      assert.equal(rig.tracks[0]!.count(), 0, `${name} leaked a track listener`);
    } finally {
      rig.restore();
    }
  }
});
