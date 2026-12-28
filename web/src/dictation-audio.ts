// Dictation audio: the streaming 16 kHz mono s16le PCM pipeline and the microphone capture adapter. The PCM stream is
// pure and node-tested; `prepareMicrophone` is the browser side and is called synchronously from the press gesture so
// the AudioContext is created and resumed there, while permission and stream setup wait for the socket upgrade.

import {
  DICTATION_MAX_CHUNK_BYTES,
  DICTATION_PROCESSOR,
  DICTATION_TARGET_RATE,
  DICTATION_WORKLET_PATH,
} from "./dictation.ts";

export type PcmStream = {
  /** Convert mono float samples and answer with every complete sample encoded this call, in chunks of at most 64 KiB. */
  push(mono: Float32Array): Uint8Array[];
  /** Emit the resampler's endpoint sample and the final partial chunk, then reset. */
  flush(): Uint8Array[];
};

/**
 * A streaming mono resampler to 16 kHz signed 16-bit little-endian. Each `push` immediately emits every complete
 * sample it can encode, split at 64 KiB and never between a sample's two bytes; the 16 kHz identity path emits every
 * input sample on the call that receives it. Linear interpolation carries the fractional read position across
 * blocks, so a signal split at any boundary produces the same samples as one block.
 */
export function pcmStream(sourceRate: number): PcmStream {
  const rate =
    Number.isFinite(sourceRate) && sourceRate > 0 ? sourceRate : DICTATION_TARGET_RATE;
  const ratio = rate / DICTATION_TARGET_RATE;
  const identity = ratio === 1;
  let source: number[] = [];
  let pos = 0;
  let pending: number[] = [];

  function emitSample(sample: number): void {
    const clamped = sample < -1 ? -1 : sample > 1 ? 1 : sample;
    const scaled =
      clamped < 0 ? Math.round(clamped * 0x8000) : Math.round(clamped * 0x7fff);
    const value = scaled < -32768 ? -32768 : scaled > 32767 ? 32767 : scaled;
    const unsigned = value & 0xffff;
    pending.push(unsigned & 0xff, (unsigned >> 8) & 0xff);
  }

  function drainChunks(): Uint8Array[] {
    const chunks: Uint8Array[] = [];
    while (pending.length >= DICTATION_MAX_CHUNK_BYTES) {
      chunks.push(Uint8Array.from(pending.splice(0, DICTATION_MAX_CHUNK_BYTES)));
    }
    if (pending.length > 0) {
      chunks.push(Uint8Array.from(pending));
      pending = [];
    }
    return chunks;
  }

  return {
    push(mono) {
      if (identity) {
        for (let index = 0; index < mono.length; index += 1) {
          emitSample(mono[index]!);
        }
        return drainChunks();
      }
      for (let index = 0; index < mono.length; index += 1) {
        source.push(mono[index]!);
      }
      let floor = Math.floor(pos);
      while (floor + 1 < source.length) {
        const fraction = pos - floor;
        const a = source[floor]!;
        const b = source[floor + 1]!;
        emitSample(a + (b - a) * fraction);
        pos += ratio;
        floor = Math.floor(pos);
      }
      const drop = Math.min(floor, source.length);
      if (drop > 0) {
        source.splice(0, drop);
        pos -= drop;
      }
      return drainChunks();
    },
    flush() {
      if (!identity) {
        while (source.length > 0 && pos <= source.length - 1) {
          const floor = Math.floor(pos);
          if (floor >= source.length) {
            break;
          }
          const fraction = pos - floor;
          const a = source[floor]!;
          const b = floor + 1 < source.length ? source[floor + 1]! : a;
          emitSample(a + (b - a) * fraction);
          pos += ratio;
        }
        source = [];
        pos = 0;
      }
      return drainChunks();
    },
  };
}

export type MicErrorKind = "denied" | "failed";

export class MicrophoneError extends Error {
  readonly kind: MicErrorKind;

  constructor(kind: MicErrorKind, message = `microphone capture ${kind}`) {
    super(message);
    this.name = "MicrophoneError";
    this.kind = kind;
  }
}

/** Map a rejected microphone request to the two notices the bar can show. */
export function micErrorKind(error: unknown): MicErrorKind {
  if (error instanceof MicrophoneError) {
    return error.kind;
  }
  if (typeof error === "object" && error !== null && "name" in error) {
    const name = (error as { name?: unknown }).name;
    if (
      name === "NotAllowedError" ||
      name === "SecurityError" ||
      name === "PermissionDeniedError"
    ) {
      return "denied";
    }
  }
  return "failed";
}

export type Capture = {
  /** Stop the worklet, tracks and context synchronously, answer with the final PCM, and be idempotent. */
  stop(): Uint8Array[];
};

export type AudioPreparation = {
  /**
   * Request permission and start capture using the context prepared in the gesture; called after socket open.
   * `onChunk` receives PCM only until the returned handle's `stop()` is called and returns. `onLost` fires at most
   * once per capture if a track ends or mutes or the context leaves "running"; it never fires after `stop()` or after
   * a prior fire.
   */
  start(onChunk: (bytes: Uint8Array) => void, onLost: () => void): Promise<Capture>;
  /** Close the prepared context if the press ends before capture starts; idempotent. */
  cancel(): void;
};

/**
 * Prepare microphone capture synchronously inside the press gesture: construct the AudioContext and call resume()
 * before any await, so a browser that requires a gesture for audio leaves it running. Permission and stream setup
 * wait until `start`, which the controller calls only after the dictation socket opens. The worklet runs at 16 kHz
 * when the browser can open one there, else at the context's own rate with the same resampling pipeline.
 */
export function prepareMicrophone(): AudioPreparation {
  if (typeof AudioContext === "undefined") {
    throw new MicrophoneError("failed");
  }

  let context: AudioContext;
  try {
    context = new AudioContext({ sampleRate: DICTATION_TARGET_RATE });
  } catch {
    try {
      context = new AudioContext();
    } catch {
      throw new MicrophoneError("failed");
    }
  }

  let closed = false;
  function closeContext(): void {
    if (closed) {
      return;
    }
    closed = true;
    try {
      void context.close().catch(() => {});
    } catch {
      // Closing a context that is already closed is the rest state.
    }
  }

  let resumed: Promise<void>;
  try {
    if (context.state === "suspended") {
      resumed = context.resume();
      void resumed.catch(() => {});
    } else {
      resumed = Promise.resolve();
    }
  } catch {
    closeContext();
    throw new MicrophoneError("failed");
  }

  return {
    cancel: closeContext,
    async start(onChunk, onLost) {
      const media =
        typeof navigator === "undefined" ? undefined : navigator.mediaDevices;
      if (
        closed ||
        media === undefined ||
        typeof media.getUserMedia !== "function" ||
        typeof AudioWorkletNode === "undefined"
      ) {
        closeContext();
        throw new MicrophoneError("failed");
      }

      let stream: MediaStream;
      try {
        stream = await media.getUserMedia({ audio: true });
      } catch (error) {
        closeContext();
        throw new MicrophoneError(micErrorKind(error));
      }
      const tracks = stream.getTracks();
      if (closed) {
        for (const track of tracks) {
          track.stop();
        }
        throw new MicrophoneError("failed");
      }

      try {
        await resumed;
      } catch {
        for (const track of tracks) {
          track.stop();
        }
        closeContext();
        throw new MicrophoneError("failed");
      }
      if (closed) {
        for (const track of tracks) {
          track.stop();
        }
        throw new MicrophoneError("failed");
      }

      let sourceNode: MediaStreamAudioSourceNode | null = null;
      let workletNode: AudioWorkletNode | null = null;
      let sink: GainNode | null = null;
      let stopped = false;
      let reportedLost = false;

      function noteLost(): void {
        if (stopped || reportedLost) {
          return;
        }
        reportedLost = true;
        onLost();
      }

      function onContextStateChange(): void {
        if (context.state !== "running") {
          noteLost();
        }
      }

      function release(): void {
        context.removeEventListener("statechange", onContextStateChange);
        for (const track of tracks) {
          track.removeEventListener("ended", noteLost);
          track.removeEventListener("mute", noteLost);
        }
        if (workletNode !== null) {
          workletNode.port.onmessage = null;
          try {
            workletNode.disconnect();
          } catch {
            // A disconnect after a failed connect is already the rest state.
          }
        }
        if (sourceNode !== null) {
          try {
            sourceNode.disconnect();
          } catch {
            // The node was never connected.
          }
        }
        if (sink !== null) {
          try {
            sink.disconnect();
          } catch {
            // The node was never connected.
          }
        }
        for (const track of tracks) {
          track.stop();
        }
      }

      for (const track of tracks) {
        track.addEventListener("ended", noteLost);
        track.addEventListener("mute", noteLost);
      }
      context.addEventListener("statechange", onContextStateChange);
      if (
        context.state !== "running" ||
        tracks.some((track) => track.readyState === "ended" || track.muted)
      ) {
        release();
        closeContext();
        throw new MicrophoneError("failed");
      }

      try {
        await context.audioWorklet.addModule(DICTATION_WORKLET_PATH);
        if (closed) {
          throw new MicrophoneError("failed");
        }
        const streamer = pcmStream(context.sampleRate);
        sourceNode = context.createMediaStreamSource(stream);
        workletNode = new AudioWorkletNode(context, DICTATION_PROCESSOR, {
          numberOfInputs: 1,
          numberOfOutputs: 1,
          channelCount: 1,
          channelCountMode: "explicit",
          channelInterpretation: "speakers",
        });
        workletNode.port.onmessage = (event: MessageEvent) => {
          if (stopped) {
            return;
          }
          const mono: unknown = event.data;
          if (!(mono instanceof Float32Array)) {
            return;
          }
          for (const bytes of streamer.push(mono)) {
            onChunk(bytes);
          }
        };
        sink = context.createGain();
        sink.gain.value = 0;
        sourceNode.connect(workletNode);
        workletNode.connect(sink);
        sink.connect(context.destination);

        return {
          stop: () => {
            if (stopped) {
              return [];
            }
            stopped = true;
            release();
            const tail = streamer.flush();
            closeContext();
            return tail;
          },
        };
      } catch (error) {
        stopped = true;
        release();
        closeContext();
        throw error instanceof MicrophoneError ? error : new MicrophoneError("failed");
      }
    },
  };
}

