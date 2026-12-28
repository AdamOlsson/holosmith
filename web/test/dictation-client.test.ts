// The dictation controller: the hold/stream state machine with every browser effect injected. These tests drive the
// public seam (press, release, cancel, refreshStatus, dispose) against flags for socket, audio, timers, insertion and
// the shown view; no DOM or WebSocket exists in the gate.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  DICTATION_BUSY_NOTICE,
  DICTATION_EMPTY_NOTICE,
  DICTATION_FAILED_NOTICE,
  DICTATION_MAX_NOTICE,
  DICTATION_MIC_DENIED_NOTICE,
  DICTATION_NOTICE_MS,
  DICTATION_TERMINAL_GONE_NOTICE,
  DICTATION_UNAVAILABLE_NOTICE,
} from "../src/copy.ts";
import {
  DICTATION_MAX_HOLD_MS,
  DICTATION_STOP_FRAME,
  type DictationStatus,
} from "../src/dictation.ts";
import { MicrophoneError } from "../src/dictation-audio.ts";
import {
  DICTATION_CAPTURE_STALL_MS,
  dictationController,
  type AudioHandle,
  type DictationSeam,
  type DictationView,
  type SocketEvent,
} from "../src/dictation-client.ts";

type StatusSource = DictationStatus | null | Error | Promise<DictationStatus | null>;

function fakeSeam() {
  const views: DictationView[] = [];
  const inserts: string[] = [];
  const feedback: ("start" | "stop")[] = [];
  const statusCalls: Promise<DictationStatus | null>[] = [];
  const statusQueue: StatusSource[] = [];
  const timers = new Map<number, { cb: () => void; ms: number; cleared: boolean }>();
  const clearedTimers: number[] = [];
  const sockets: {
    sent: (string | Uint8Array)[];
    closeCount: number;
    emit(event: SocketEvent): void;
  }[] = [];
  const audioCalls: {
    onChunk: ((bytes: Uint8Array) => void) | null;
    onLost: (() => void) | null;
    handle: AudioHandle & { stopCalls: number; flush: Uint8Array[] };
    startCalls: number;
    cancelCalls: number;
    resolve(flush?: Uint8Array[]): void;
    reject(error: unknown): void;
  }[] = [];
  let nextTimer = 0;
  let socketThrows = false;
  let prepareAudioThrows = false;
  let sendResult = true;
  let insertResult = true;
  let insertThrows = false;

  const seam: DictationSeam = {
    status: () => {
      const source = statusQueue.length > 0 ? statusQueue.shift()! : { available: true, backend: "cpu" as const };
      const promise =
        source instanceof Error
          ? Promise.reject(source)
          : source instanceof Promise
            ? source
            : Promise.resolve(source);
      statusCalls.push(promise as Promise<DictationStatus | null>);
      return promise as Promise<DictationStatus | null>;
    },
    socket: (onEvent) => {
      if (socketThrows) {
        throw new Error("socket construction failed");
      }
      const socket = {
        sent: [] as (string | Uint8Array)[],
        closeCount: 0,
        emit(event: SocketEvent): void {
          onEvent(event);
        },
      };
      sockets.push(socket);
      return {
        send: (data: string | Uint8Array) => {
          socket.sent.push(data);
          return sendResult;
        },
        close: () => {
          socket.closeCount += 1;
        },
      };
    },
    prepareAudio: () => {
      if (prepareAudioThrows) {
        throw new MicrophoneError("failed");
      }
      let resolve!: (handle: AudioHandle) => void;
      let reject!: (error: unknown) => void;
      const handle = {
        stopCalls: 0,
        flush: [] as Uint8Array[],
        stop: () => {
          handle.stopCalls += 1;
          return handle.flush;
        },
      };
      const promise = new Promise<AudioHandle>((res, rej) => {
        resolve = res;
        reject = rej;
      });
      const call = {
        onChunk: null as ((bytes: Uint8Array) => void) | null,
        onLost: null as (() => void) | null,
        handle,
        startCalls: 0,
        cancelCalls: 0,
        start: (onChunk: (bytes: Uint8Array) => void, onLost: () => void) => {
          call.startCalls += 1;
          call.onChunk = onChunk;
          call.onLost = onLost;
          return promise;
        },
        cancel: () => {
          call.cancelCalls += 1;
        },
        resolve: (flush: Uint8Array[] = []) => {
          handle.flush = flush;
          resolve(handle);
        },
        reject,
      };
      audioCalls.push(call);
      return { start: call.start, cancel: call.cancel };
    },
    feedback: {
      start: () => {
        feedback.push("start");
      },
      stop: () => {
        feedback.push("stop");
      },
    },
    insert: (text) => {
      inserts.push(text);
      if (insertThrows) {
        throw new Error("insert failed");
      }
      return insertResult;
    },
    setTimer: (cb, ms) => {
      nextTimer += 1;
      timers.set(nextTimer, { cb, ms, cleared: false });
      return nextTimer;
    },
    clearTimer: (id) => {
      const timer = timers.get(id);
      if (timer) {
        timer.cleared = true;
      }
      timers.delete(id);
      clearedTimers.push(id);
    },
    show: (view) => {
      views.push({ ...view });
    },
  };

  const harness = {
    seam,
    views,
    inserts,
    feedback,
    statusCalls,
    sockets,
    audioCalls,
    timers,
    clearedTimers,
    queueStatus(source: StatusSource) {
      statusQueue.push(source);
    },
    lastView(): DictationView {
      const view = views.at(-1);
      assert.notEqual(view, undefined, "no view was shown");
      return view!;
    },
    lastSocket() {
      const socket = sockets.at(-1);
      assert.notEqual(socket, undefined, "no socket was created");
      return socket!;
    },
    lastAudio() {
      const audio = audioCalls.at(-1);
      assert.notEqual(audio, undefined, "audio was not requested");
      return audio!;
    },
    fireTimer(ms: number) {
      const entry = [...timers.entries()].find(([, timer]) => timer.ms === ms);
      assert.notEqual(entry, undefined, `no timer for ${ms} ms`);
      const [id, timer] = entry!;
      timers.delete(id);
      timer.cb();
    },
    timerCount(ms: number) {
      return [...timers.values()].filter((timer) => timer.ms === ms).length;
    },
    setSocketThrow(throws: boolean) {
      socketThrows = throws;
    },
    setPrepareAudioThrows(throws: boolean) {
      prepareAudioThrows = throws;
    },
    setSendResult(result: boolean) {
      sendResult = result;
    },
    setInsertResult(result: boolean) {
      insertResult = result;
    },
    setInsertThrows(throws: boolean) {
      insertThrows = throws;
    },
  };
  return harness;
}

const tick = () => new Promise<void>((resolve) => setImmediate(resolve));

async function availableController() {
  const harness = fakeSeam();
  const controller = dictationController(harness.seam);
  await controller.refreshStatus();
  assert.equal(harness.lastView().available, true);
  return { harness, controller };
}

async function listeningController() {
  const { harness, controller } = await availableController();
  controller.press();
  harness.lastSocket().emit({ kind: "open" });
  harness.lastAudio().resolve();
  await tick();
  return { harness, controller };
}

test("the initial view is unavailable and a status read enables or disables the bar", async () => {
  const harness = fakeSeam();
  const controller = dictationController(harness.seam);
  assert.deepEqual(harness.lastView(), {
    available: false,
    holding: false,
    processing: false,
    listening: false,
    draft: "",
    notice: null,
  });

  harness.queueStatus({ available: true, backend: "cpu" });
  await controller.refreshStatus();
  assert.equal(harness.lastView().available, true);
  assert.equal(harness.statusCalls.length, 1);

  harness.queueStatus({ available: false, backend: "cpu" });
  await controller.refreshStatus();
  assert.equal(harness.lastView().available, false);

  harness.queueStatus(new Error("offline"));
  await controller.refreshStatus();
  assert.equal(harness.lastView().available, false);
  assert.equal(harness.statusCalls.length, 3);
  assert.equal(harness.timers.size, 0, "status refresh installed a polling timer");
});

test("press while unavailable is ignored: no socket, no audio", async () => {
  const harness = fakeSeam();
  const controller = dictationController(harness.seam);
  controller.press();
  assert.equal(harness.sockets.length, 0);
  assert.equal(harness.audioCalls.length, 0);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, []);
});

test("press prepares audio synchronously and starts capture only after the upgrade", async () => {
  const { harness, controller } = await availableController();
  controller.press();
  assert.equal(harness.sockets.length, 1);
  assert.equal(harness.audioCalls.length, 1);
  assert.equal(harness.audioCalls[0]!.startCalls, 0);
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.lastView().draft, "");

  harness.lastSocket().emit({ kind: "open" });
  assert.equal(harness.audioCalls[0]!.startCalls, 1);
  assert.equal(harness.timerCount(DICTATION_MAX_HOLD_MS), 1);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
  assert.equal(harness.lastView().listening, false, "listening before audio resolved");
  assert.deepEqual(harness.feedback, [], "feedback before audio resolved");
  harness.lastAudio().resolve();
  await tick();
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.lastView().listening, true);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 1);
  assert.deepEqual(harness.feedback, ["start"]);
});

test("partial frames update the sanitized draft and never insert or touch the socket", async () => {
  const { harness, controller } = await listeningController();
  harness.lastSocket().emit({ kind: "message", data: '{"partial":"  hello\\n world  "}' });
  assert.equal(harness.lastView().draft, "hello world");
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.lastSocket().sent.length, 0);
  harness.lastSocket().emit({ kind: "message", data: '{"partial":"\\u200b  "}' });
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.lastSocket().sent.length, 0);
});

test("release stops audio, flushes its chunks, sends the stop frame, and the final inserts once without Enter", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  audio.onChunk(new Uint8Array([1, 2]));
  assert.deepEqual(socket.sent[0], new Uint8Array([1, 2]));
  socket.emit({ kind: "message", data: '{"partial":"draft"}' });
  assert.equal(harness.lastView().draft, "draft");

  const flush = new Uint8Array([3, 4, 5, 6]);
  audio.handle.flush = [flush];
  const statusBefore = harness.statusCalls.length;
  controller.release();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 3);
  assert.deepEqual(socket.sent[1], flush);
  assert.equal(socket.sent[2], DICTATION_STOP_FRAME);
  assert.equal(typeof socket.sent[2], "string");
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, ["start", "stop"]);

  controller.release();
  assert.equal(audio.handle.stopCalls, 1, "a second release stopped audio twice");
  assert.equal(socket.sent.length, 3, "a second release sent again");
  assert.equal(harness.lastView().processing, true);

  controller.press();
  assert.equal(harness.sockets.length, 1, "press during processing opened a second socket");
  assert.equal(harness.lastView().processing, true);

  socket.emit({ kind: "message", data: '{"final":"  Hi; there  "}' });
  assert.deepEqual(harness.inserts, ["Hi; there"]);
  assert.ok(!harness.inserts[0]!.endsWith("\n"));
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().processing, false);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.lastView().notice, null);
  assert.equal(socket.closeCount, 1);
  await tick();
  assert.equal(harness.statusCalls.length, statusBefore + 1);

  socket.emit({ kind: "message", data: '{"final":"second"}' });
  socket.emit({ kind: "message", data: '{"partial":"late"}' });
  assert.deepEqual(harness.inserts, ["Hi; there"]);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.lastView().notice, null);
  assert.equal(harness.statusCalls.length, statusBefore + 1);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
});

test("an empty final inserts nothing and shows the empty notice", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  harness.lastAudio().onChunk(new Uint8Array([1, 2]));
  controller.release();
  socket.emit({ kind: "message", data: '{"final":" \\n\\u200b "}' });
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.lastView().notice, DICTATION_EMPTY_NOTICE);
  assert.equal(socket.closeCount, 1);
  await tick();
  assert.equal(harness.statusCalls.length, 2);
});

test("a final whose terminal insertion fails shows the terminal-gone notice and never retries", async () => {
  const { harness, controller } = await listeningController();
  harness.setInsertResult(false);
  const socket = harness.lastSocket();
  harness.lastAudio().onChunk(new Uint8Array([1]));
  controller.release();
  socket.emit({ kind: "message", data: '{"final":"hello"}' });
  assert.deepEqual(harness.inserts, ["hello"]);
  assert.equal(harness.lastView().notice, DICTATION_TERMINAL_GONE_NOTICE);
  assert.equal(harness.lastView().holding, false);
  assert.equal(socket.closeCount, 1);
  await tick();
  assert.equal(harness.statusCalls.length, 2);
});

test("a throwing terminal insertion still ends the hold with the terminal-gone notice", async () => {
  const { harness, controller } = await listeningController();
  harness.setInsertThrows(true);
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  audio.onChunk(new Uint8Array([1]));
  controller.release();
  socket.emit({ kind: "message", data: '{"final":"hello"}' });
  assert.deepEqual(harness.inserts, ["hello"]);
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.closeCount, 1);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().notice, DICTATION_TERMINAL_GONE_NOTICE);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
  assert.equal(harness.timerCount(DICTATION_MAX_HOLD_MS), 0);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  await tick();
  assert.equal(harness.statusCalls.length, 2);
});

test("release with no captured audio closes without stop, shows the empty notice and refreshes status", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  const statusBefore = harness.statusCalls.length;
  controller.release();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 0);
  assert.equal(socket.closeCount, 1);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().notice, DICTATION_EMPTY_NOTICE);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
  assert.equal(harness.timerCount(DICTATION_NOTICE_MS), 1);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  await tick();
  assert.equal(harness.statusCalls.length, statusBefore + 1);
});

test("the no-chunk watchdog ends listening with the failure notice and a new press is accepted", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  audio.handle.flush = [new Uint8Array([9, 9])];
  socket.emit({ kind: "message", data: '{"partial":"draft"}' });
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 1);
  assert.equal(harness.timerCount(DICTATION_MAX_HOLD_MS), 1);
  const statusBefore = harness.statusCalls.length;

  harness.fireTimer(DICTATION_CAPTURE_STALL_MS);
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 0, "capture loss sent the flushed tail or a stop frame");
  assert.equal(socket.closeCount, 1);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().processing, false);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
  assert.equal(harness.timerCount(DICTATION_MAX_HOLD_MS), 0);
  await tick();
  assert.equal(harness.statusCalls.length, statusBefore + 1);

  controller.press();
  assert.equal(harness.sockets.length, 2);
  assert.equal(harness.audioCalls.length, 2);
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.lastView().notice, null);
});

test("silent PCM keeps the hold alive across watchdog checks and the hold ends once chunks stop", async () => {
  const { harness } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();

  const silent = new Uint8Array([0, 0]);
  audio.onChunk(silent);
  assert.deepEqual(socket.sent[0], silent);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 1);

  harness.fireTimer(DICTATION_CAPTURE_STALL_MS);
  assert.equal(harness.lastView().listening, true, "a chunk since the last check ended the hold");
  assert.equal(socket.closeCount, 0);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 1);

  const armed = [...harness.timers.entries()].find(
    ([, timer]) => timer.ms === DICTATION_CAPTURE_STALL_MS,
  );
  assert.notEqual(armed, undefined);
  const [, armedTimer] = armed!;
  audio.onChunk(new Uint8Array(0));
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 1);
  assert.equal(
    [...harness.timers.entries()].find(
      ([, timer]) => timer.ms === DICTATION_CAPTURE_STALL_MS,
    )![1],
    armedTimer,
    "an empty chunk did not reset the watchdog",
  );

  harness.fireTimer(DICTATION_CAPTURE_STALL_MS);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(socket.sent.length, 1, "the hold sent audio after capture loss and no stop frame");
  assert.equal(socket.closeCount, 1);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
});

test("adapter loss during listening discards the hold, closes without stop and ignores late chunks", async () => {
  const { harness } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  socket.emit({ kind: "message", data: '{"partial":"draft"}' });
  audio.handle.flush = [new Uint8Array([7])];
  const statusBefore = harness.statusCalls.length;

  audio.onLost?.();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 0);
  assert.equal(socket.closeCount, 1);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
  assert.equal(harness.timerCount(DICTATION_MAX_HOLD_MS), 0);
  audio.onChunk(new Uint8Array([1, 2]));
  assert.equal(socket.sent.length, 0, "a late chunk sent after capture loss");
  await tick();
  assert.equal(harness.statusCalls.length, statusBefore + 1);
  assert.equal(harness.inserts.length, 0);

  audio.onLost?.();
  assert.equal(audio.handle.stopCalls, 1, "a second loss stopped audio again");
  assert.equal(socket.closeCount, 1);
  await tick();
  assert.equal(harness.statusCalls.length, statusBefore + 1);
});

test("adapter loss while connecting finishes cleanly and a late start result is ignored", async () => {
  for (const late of ["resolve", "reject"] as const) {
    const { harness, controller } = await availableController();
    controller.press();
    const socket = harness.lastSocket();
    socket.emit({ kind: "open" });
    const audio = harness.lastAudio();
    assert.equal(audio.startCalls, 1);
    assert.equal(harness.lastView().listening, false);
    const statusBefore = harness.statusCalls.length;

    audio.onLost?.();
    assert.equal(audio.cancelCalls, 1);
    assert.equal(socket.closeCount, 1);
    assert.equal(socket.sent.length, 0);
    assert.equal(harness.lastView().holding, false);
    assert.equal(harness.lastView().listening, false);
    assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
    assert.deepEqual(harness.feedback, [], late);
    assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
    assert.equal(harness.timerCount(DICTATION_MAX_HOLD_MS), 0);

    if (late === "resolve") {
      audio.resolve();
    } else {
      audio.reject(new Error("late failure"));
    }
    await tick();
    assert.equal(audio.handle.stopCalls, late === "resolve" ? 1 : 0, late);
    assert.equal(harness.lastView().listening, false, late);
    assert.equal(harness.lastView().holding, false, late);
    assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE, late);
    assert.deepEqual(harness.feedback, [], late);
    assert.ok(socket.closeCount >= 1, late);
    assert.equal(harness.statusCalls.length, statusBefore + 1, `${late} refreshed status again`);
  }
});

test("adapter loss while stopping is ignored and the final still inserts", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  audio.onChunk(new Uint8Array([1, 2]));
  controller.release();
  assert.equal(socket.sent.length, 2);
  assert.equal(harness.lastView().processing, true);
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);

  audio.onLost?.();
  assert.equal(audio.handle.stopCalls, 1, "loss while stopping stopped audio again");
  assert.equal(socket.closeCount, 0, "loss while stopping closed the socket");
  assert.equal(socket.sent.length, 2, "loss while stopping changed what was sent");
  assert.equal(harness.lastView().processing, true);
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.lastView().notice, null);

  socket.emit({ kind: "message", data: '{"final":"kept"}' });
  assert.deepEqual(harness.inserts, ["kept"]);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().processing, false);
  assert.equal(socket.closeCount, 1);
});

test("dispose clears the stall timer and ignores a late adapter loss", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 1);
  const viewsBefore = harness.views.length;
  const statusBefore = harness.statusCalls.length;
  controller.dispose();
  assert.equal(harness.timerCount(DICTATION_CAPTURE_STALL_MS), 0);
  assert.ok(harness.timers.size === 0, "dispose left timers running");
  audio.onLost?.();
  await tick();
  assert.equal(harness.views.length, viewsBefore);
  assert.equal(harness.statusCalls.length, statusBefore);
  assert.equal(socket.closeCount, 1);
  assert.equal(audio.handle.stopCalls, 1);
});

test("audio chunks arriving after release entered stopping are ignored", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  audio.onChunk(new Uint8Array([1, 2]));
  controller.release();
  assert.equal(socket.sent.length, 2);
  assert.equal(socket.sent[1], DICTATION_STOP_FRAME);
  audio.onChunk(new Uint8Array([3, 4]));
  assert.equal(socket.sent.length, 2, "a chunk was sent after the stop frame");
  socket.emit({ kind: "message", data: '{"final":"ok"}' });
  assert.deepEqual(harness.inserts, ["ok"]);
});

test("cancelling while capture is still starting cancels the preparation and stops a late handle", async () => {
  const { harness, controller } = await availableController();
  controller.press();
  const socket = harness.lastSocket();
  socket.emit({ kind: "open" });
  const audio = harness.lastAudio();
  assert.equal(audio.startCalls, 1);
  controller.cancel();
  assert.equal(audio.cancelCalls, 1);
  assert.equal(socket.closeCount, 1);
  audio.resolve();
  await tick();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, []);
});

test("release while connecting closes the socket without stop, notice or audio", async () => {
  const { harness, controller } = await availableController();
  controller.press();
  const socket = harness.lastSocket();
  controller.release();
  assert.equal(socket.sent.length, 0);
  assert.equal(socket.closeCount, 1);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().notice, null);
  assert.deepEqual(harness.feedback, []);
  assert.equal(harness.audioCalls.length, 1);
  assert.equal(harness.audioCalls[0]!.startCalls, 0);
  assert.equal(harness.audioCalls[0]!.cancelCalls, 1);
  socket.emit({ kind: "open" });
  assert.equal(harness.audioCalls[0]!.startCalls, 0);
});

test("a denied microphone closes without stop and shows the permission notice; other failures show failure", async () => {
  {
    const { harness, controller } = await availableController();
    controller.press();
    const socket = harness.lastSocket();
    socket.emit({ kind: "open" });
    harness.lastAudio().reject(new MicrophoneError("denied"));
    await tick();
    assert.equal(harness.lastView().notice, DICTATION_MIC_DENIED_NOTICE);
    assert.equal(harness.lastView().holding, false);
    assert.equal(harness.lastView().listening, false);
    assert.equal(socket.sent.length, 0);
    assert.equal(socket.closeCount, 1);
    assert.equal(harness.statusCalls.length, 2);
    assert.deepEqual(harness.feedback, []);
  }
  {
    const { harness, controller } = await availableController();
    controller.press();
    const socket = harness.lastSocket();
    socket.emit({ kind: "open" });
    harness.lastAudio().reject({ kind: "denied" });
    await tick();
    assert.equal(harness.lastView().notice, DICTATION_MIC_DENIED_NOTICE);
    assert.equal(harness.lastView().listening, false);
    assert.deepEqual(harness.feedback, []);
  }
  {
    const { harness, controller } = await availableController();
    controller.press();
    const socket = harness.lastSocket();
    socket.emit({ kind: "open" });
    harness.lastAudio().reject(new Error("device lost"));
    await tick();
    assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
    assert.equal(harness.lastView().listening, false);
    assert.equal(socket.closeCount, 1);
    assert.equal(harness.statusCalls.length, 2);
    assert.deepEqual(harness.feedback, []);
  }
});

test("socket construction failure finishes with the failure notice and refreshes status", async () => {
  const { harness, controller } = await availableController();
  harness.setSocketThrow(true);
  controller.press();
  await tick();
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.statusCalls.length, 2);
  assert.equal(harness.audioCalls.length, 0);
  assert.deepEqual(harness.feedback, []);
});

test("a synchronous audio preparation failure closes the socket and refreshes status", async () => {
  const { harness, controller } = await availableController();
  harness.setPrepareAudioThrows(true);
  controller.press();
  assert.equal(harness.sockets.length, 1);
  const socket = harness.lastSocket();
  assert.equal(socket.closeCount, 1);
  assert.equal(harness.audioCalls.length, 0);
  await tick();
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(harness.statusCalls.length, 2);
  assert.deepEqual(harness.feedback, []);
});

test("the max hold timer flushes, stops once, shows the max notice and still inserts the final", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  audio.onChunk(new Uint8Array([1, 2]));
  audio.handle.flush = [new Uint8Array([3, 4])];

  harness.fireTimer(DICTATION_MAX_HOLD_MS);
  assert.equal(harness.lastView().notice, DICTATION_MAX_NOTICE);
  assert.equal(harness.lastView().holding, true);
  assert.equal(harness.lastView().processing, true);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 3);
  assert.equal(socket.sent[2], DICTATION_STOP_FRAME);

  controller.release();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 3);
  assert.deepEqual(harness.feedback, ["start", "stop"]);

  socket.emit({ kind: "message", data: '{"final":"kept"}' });
  assert.deepEqual(harness.inserts, ["kept"]);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().processing, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().notice, DICTATION_MAX_NOTICE);
  assert.equal(socket.closeCount, 1);
  await tick();
  assert.equal(harness.statusCalls.length, 2);
});

test("max hold with no captured audio closes with the max notice, no stop, and refreshes status", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  harness.fireTimer(DICTATION_MAX_HOLD_MS);
  assert.equal(harness.lastView().notice, DICTATION_MAX_NOTICE);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  assert.equal(socket.sent.length, 0);
  assert.equal(socket.closeCount, 1);
  await tick();
  assert.equal(harness.statusCalls.length, 2);
});

test("an error frame maps its token, closes, discards and refreshes status", async () => {
  for (const [token, notice] of [
    ["unavailable", DICTATION_UNAVAILABLE_NOTICE],
    ["failed", DICTATION_FAILED_NOTICE],
    ["invalid_frame", DICTATION_FAILED_NOTICE],
    ["something-else", DICTATION_FAILED_NOTICE],
  ] as [string, string][]) {
    const { harness, controller } = await listeningController();
    const socket = harness.lastSocket();
    const audio = harness.lastAudio();
    socket.emit({ kind: "message", data: '{"partial":"kept"}' });
    socket.emit({ kind: "message", data: JSON.stringify({ error: token }) });
    assert.equal(harness.lastView().notice, notice, token);
    assert.equal(harness.lastView().draft, "", token);
    assert.equal(harness.lastView().holding, false, token);
    assert.equal(harness.lastView().processing, false, token);
    assert.equal(harness.lastView().listening, false, token);
    assert.deepEqual(harness.feedback, ["start", "stop"], token);
    assert.equal(harness.inserts.length, 0, token);
    assert.equal(socket.closeCount, 1, token);
    assert.equal(socket.sent.length, 0, token);
    assert.equal(audio.handle.stopCalls, 1, token);
    await tick();
    assert.equal(harness.statusCalls.length, 2, token);
  }
});

test("a close before open classifies itself through one status refresh", async () => {
  for (const [source, notice, available] of [
    [{ available: false, backend: "cpu" }, DICTATION_UNAVAILABLE_NOTICE, false],
    [{ available: true, backend: "cpu" }, DICTATION_BUSY_NOTICE, true],
    [null, DICTATION_FAILED_NOTICE, false],
    [new Error("offline"), DICTATION_FAILED_NOTICE, false],
  ] as [StatusSource, string, boolean][]) {
    const { harness, controller } = await availableController();
    harness.queueStatus(source);
    controller.press();
    const socket = harness.lastSocket();
    socket.emit({ kind: "close" });
    await tick();
    assert.equal(harness.lastView().notice, notice);
    assert.equal(harness.lastView().available, available);
    assert.equal(harness.lastView().holding, false);
    assert.equal(harness.lastView().listening, false);
    assert.deepEqual(harness.feedback, []);
    assert.equal(harness.inserts.length, 0);
    assert.equal(harness.sockets.length, 1);
    assert.equal(harness.statusCalls.length, 2, "one refresh for the refused attempt");
  }
});

test("a close after open without final is a failure notice and discards the draft", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  socket.emit({ kind: "message", data: '{"partial":"half"}' });
  socket.emit({ kind: "error" });
  await tick();
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.statusCalls.length, 2);
  socket.emit({ kind: "close" });
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  await tick();
  assert.equal(harness.statusCalls.length, 2, "error and close were handled twice");
  assert.deepEqual(harness.feedback, ["start", "stop"], "close after error fired a second stop");
});

test("a close after open past max keeps the max notice", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  harness.lastAudio().onChunk(new Uint8Array([1, 2]));
  harness.fireTimer(DICTATION_MAX_HOLD_MS);
  socket.emit({ kind: "close" });
  await tick();
  assert.equal(harness.lastView().notice, DICTATION_MAX_NOTICE);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.statusCalls.length, 2);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
});

test("cancel closes without stop, discards audio and draft, and late events are ignored", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  socket.emit({ kind: "message", data: '{"partial":"draft"}' });
  controller.cancel();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 0);
  assert.equal(socket.closeCount, 1);
  assert.equal(harness.lastView().holding, false);
  assert.equal(harness.lastView().processing, false);
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.lastView().notice, null);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  socket.emit({ kind: "message", data: '{"final":"late"}' });
  socket.emit({ kind: "message", data: '{"partial":"late"}' });
  socket.emit({ kind: "close" });
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.lastView().draft, "");
  assert.equal(harness.statusCalls.length, 1);
  assert.deepEqual(harness.feedback, ["start", "stop"]);

  controller.cancel();
  assert.equal(audio.handle.stopCalls, 1);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
});

test("dispose cancels, clears timers, suppresses further views and ignores late events", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  const audio = harness.lastAudio();
  socket.emit({ kind: "message", data: '{"partial":"draft"}' });
  audio.resolve();
  const viewsBefore = harness.views.length;
  const statusBefore = harness.statusCalls.length;
  assert.deepEqual(harness.feedback, ["start"]);
  controller.dispose();
  assert.equal(audio.handle.stopCalls, 1);
  assert.equal(socket.sent.length, 0);
  assert.equal(socket.closeCount, 1);
  assert.ok(harness.timers.size === 0, "dispose left timers running");
  assert.deepEqual(harness.feedback, ["start"], "dispose fired a stop cue");
  socket.emit({ kind: "message", data: '{"final":"late"}' });
  socket.emit({ kind: "open" });
  await controller.refreshStatus();
  await tick();
  assert.equal(harness.inserts.length, 0);
  assert.equal(harness.views.length, viewsBefore);
  assert.equal(harness.statusCalls.length, statusBefore);
  controller.press();
  controller.release();
  controller.cancel();
  assert.equal(harness.views.length, viewsBefore);
  assert.deepEqual(harness.feedback, ["start"], "late operations fired feedback after dispose");
});

test("a notice clears after its timeout, a new notice replaces the timer, and press clears it", async () => {
  const { harness, controller } = await availableController();
  controller.press();
  const socket = harness.lastSocket();
  socket.emit({ kind: "open" });
  harness.lastAudio().reject(new Error("no mic"));
  await tick();
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  assert.equal(harness.timerCount(DICTATION_NOTICE_MS), 1);

  const firstNoticeTimers = [...harness.timers.entries()].filter(
    ([, timer]) => timer.ms === DICTATION_NOTICE_MS,
  );
  assert.equal(firstNoticeTimers.length, 1);
  harness.fireTimer(DICTATION_NOTICE_MS);
  assert.equal(harness.lastView().notice, null);

  controller.press();
  const secondSocket = harness.lastSocket();
  secondSocket.emit({ kind: "open" });
  harness.lastAudio().reject(new Error("no mic"));
  await tick();
  assert.equal(harness.lastView().notice, DICTATION_FAILED_NOTICE);
  const noticeTimersNow = [...harness.timers.entries()].filter(
    ([, timer]) => timer.ms === DICTATION_NOTICE_MS,
  );
  assert.equal(noticeTimersNow.length, 1);
  // A press clears the notice and its timer.
  const pendingNoticeId = noticeTimersNow[0]![0];
  harness.queueStatus({ available: true, backend: "cpu" });
  controller.press();
  assert.equal(harness.lastView().notice, null);
  assert.ok(harness.clearedTimers.includes(pendingNoticeId));
  assert.equal(harness.timerCount(DICTATION_NOTICE_MS), 0);
});

test("the view's listening flag is true only while capture is active", async () => {
  const { harness, controller } = await availableController();
  assert.equal(harness.lastView().listening, false);
  controller.press();
  assert.equal(harness.lastView().listening, false);
  const socket = harness.lastSocket();
  socket.emit({ kind: "open" });
  assert.equal(harness.lastView().listening, false, "listening before audio resolved");
  harness.lastAudio().resolve();
  await tick();
  assert.equal(harness.lastView().listening, true);
  harness.lastAudio().onChunk(new Uint8Array([1]));
  controller.release();
  assert.equal(harness.lastView().listening, false);
  assert.equal(harness.lastView().processing, true);
  socket.emit({ kind: "message", data: '{"final":"ok"}' });
  assert.equal(harness.lastView().listening, false);
});

test("start feedback fires exactly once when capture begins", async () => {
  const { harness, controller } = await listeningController();
  assert.deepEqual(harness.feedback, ["start"]);
  harness.lastSocket().emit({ kind: "message", data: '{"partial":"first"}' });
  harness.lastSocket().emit({ kind: "message", data: '{"partial":"second"}' });
  assert.deepEqual(harness.feedback, ["start"], "a listening emission fired feedback again");
});

test("an error frame while stopping in processing does not fire a second stop", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  harness.lastAudio().onChunk(new Uint8Array([1, 2]));
  controller.release();
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  assert.equal(harness.lastView().processing, true);
  socket.emit({ kind: "message", data: '{"error":"failed"}' });
  assert.equal(harness.lastView().processing, false);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
});

test("a final frame while listening stops feedback exactly once", async () => {
  const { harness, controller } = await listeningController();
  const socket = harness.lastSocket();
  assert.deepEqual(harness.feedback, ["start"]);
  socket.emit({ kind: "message", data: '{"final":"hello"}' });
  assert.deepEqual(harness.inserts, ["hello"]);
  assert.equal(harness.lastView().listening, false);
  assert.deepEqual(harness.feedback, ["start", "stop"]);
  controller.release();
  socket.emit({ kind: "message", data: '{"partial":"late"}' });
  assert.deepEqual(harness.feedback, ["start", "stop"]);
});

test("socket error and close while listening each fire stop exactly once", async () => {
  const events: SocketEvent[] = [{ kind: "error" }, { kind: "close" }];
  for (const event of events) {
    const { harness } = await listeningController();
    assert.deepEqual(harness.feedback, ["start"], event.kind);
    const socket = harness.lastSocket();
    socket.emit(event);
    assert.equal(harness.lastView().listening, false, event.kind);
    assert.deepEqual(harness.feedback, ["start", "stop"], event.kind);
    socket.emit({ kind: "close" });
    socket.emit({ kind: "error" });
    assert.deepEqual(harness.feedback, ["start", "stop"], `${event.kind} repeated stop`);
  }
});
