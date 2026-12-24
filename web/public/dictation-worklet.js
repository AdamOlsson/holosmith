// The dictation microphone AudioWorklet, served from `/dictation-worklet.js` by the app shell's public directory.
// Plain self-contained JS with no module loader: it averages the input channels, accumulates 512 mono frames and posts
// each block as a transferable Float32Array. It produces no audio output and keeps running while connected.

class DictationCapture extends AudioWorkletProcessor {
  constructor() {
    super();
    this.frame = 512;
    this.buffer = new Float32Array(this.frame);
    this.filled = 0;
  }

  process(inputs) {
    const input = inputs[0];
    if (input && input.length > 0) {
      const channels = input.length;
      const length = input[0].length;
      for (let index = 0; index < length; index += 1) {
        let sum = 0;
        for (let channel = 0; channel < channels; channel += 1) {
          sum += input[channel][index] || 0;
        }
        this.buffer[this.filled] = sum / channels;
        this.filled += 1;
        if (this.filled === this.frame) {
          const block = this.buffer.slice();
          this.port.postMessage(block, [block.buffer]);
          this.filled = 0;
        }
      }
    }
    return true;
  }
}

registerProcessor("holosmith-dictation-capture", DictationCapture);
