import "./polyfills.js";
import { initSync, RubberAudioEngine } from "../pkg/audio/rubber_audio_wasm.js";

function nowMs() {
  if (typeof globalThis.performance !== "undefined" && typeof globalThis.performance.now === "function") {
    return globalThis.performance.now();
  }
  return Date.now();
}

class RubberBandProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const opts = (options && options.processorOptions) || {};
    const wasmBytes = opts.wasmBytes;
    const initialState = opts.initialState;
    const sr = Math.round(opts.sampleRate || sampleRate || 48000);

    this.ready = false;
    this.monoBuf = new Float32Array(128);
    this.blockCounter = 0;
    this.snapshotEvery = Math.max(1, Math.round(sr / (128 * 60))); // ~60 Hz (6 blocks @ 48 kHz)
    this.cpuEmaMs = 0.0;
    this.windowCpuSumMs = 0.0;
    this.windowBlockCount = 0;
    this.windowPeakRms = 0.0;

    try {
      initSync({ module: wasmBytes });
      this.engine = new RubberAudioEngine(sr);
      if (initialState && initialState.length > 0) {
        this.engine.import_state(initialState);
      }
      this.snapScratch = new Float32Array(RubberAudioEngine.max_snapshot_len());
      this.ready = true;

      this.port.postMessage({
        type: "ready",
        sampleRate: sr,
        physicsHz: this.engine.physics_rate_hz(),
        cflMax: this.engine.cfl_max(),
      });
    } catch (err) {
      this.port.postMessage({
        type: "error",
        message: String(err && err.stack ? err.stack : err),
      });
    }

    this.port.onmessage = (event) => {
      if (!this.ready || !this.engine) return;
      const msg = event.data;
      if (!msg) return;
      if (msg.type === "cmd" && msg.data) {
        this.engine.apply_command(msg.data);
      } else if (msg.type === "mute") {
        this.engine.set_muted(Boolean(msg.muted));
      } else if (msg.type === "gain") {
        this.engine.set_gain(Number(msg.gain));
      } else if (msg.type === "import_state" && msg.state) {
        this.engine.import_state(msg.state);
      }
    };
  }

  process(_inputs, outputs) {
    const outChannels = outputs[0];
    if (!outChannels || outChannels.length === 0) return true;
    const blockLen = outChannels[0].length;

    if (!this.ready || !this.engine) {
      for (let ch = 0; ch < outChannels.length; ch++) {
        outChannels[ch].fill(0);
      }
      return true;
    }

    if (this.monoBuf.length !== blockLen) {
      this.monoBuf = new Float32Array(blockLen);
    }

    const t0 = nowMs();
    const rms = this.engine.process_block(this.monoBuf);
    const elapsedMs = Math.max(0, nowMs() - t0);

    // Dual-mono output across stereo channels
    for (let ch = 0; ch < outChannels.length; ch++) {
      outChannels[ch].set(this.monoBuf);
    }

    this.windowCpuSumMs += elapsedMs;
    this.windowBlockCount += 1;
    if (rms > this.windowPeakRms) this.windowPeakRms = rms;
    this.blockCounter += 1;

    // Stream ~2.7 KB RenderSnapshot + CPU/audio telemetry back to main thread at ~60 Hz
    if (this.blockCounter % this.snapshotEvery === 0) {
      const avgBlockMs = this.windowCpuSumMs / Math.max(1, this.windowBlockCount);
      this.cpuEmaMs = this.cpuEmaMs === 0 ? avgBlockMs : this.cpuEmaMs * 0.86 + avgBlockMs * 0.14;

      const written = this.engine.write_snapshot_into(this.snapScratch);
      const packed = this.snapScratch.slice(0, written); // ~2.8 KB transferable buffer

      this.port.postMessage(
        {
          type: "snapshot",
          packed,
          cpuMs: this.cpuEmaMs,
          rms,
          peakRms: this.windowPeakRms,
          physicsHz: this.engine.physics_rate_hz(),
          cflMax: this.engine.cfl_max(),
          blockCount: this.blockCounter,
        },
        [packed.buffer]
      );

      this.windowCpuSumMs = 0.0;
      this.windowBlockCount = 0;
      this.windowPeakRms = 0.0;
    }

    return true;
  }
}

registerProcessor("rubber-band-processor", RubberBandProcessor);
