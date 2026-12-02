import initBevy, {
  export_state_and_switch_to_worklet,
  get_hud_telemetry,
  push_worklet_snapshot,
  set_command_sink,
  set_params_sync_sink,
  start_rubber_bevy,
  ui_apply_preset,
  ui_set_params,
  ui_trigger_action,
} from "./pkg/bevy/rubber_bevy.js";

// Wire protocol tags matching crates/rubber-core/src/command.rs
const CMD_SET_PARAMS = 1.0;
const CMD_APPLY_PRESET = 2.0;
const CMD_RESET_TWO_PINS = 3.0;
const CMD_RESET_FLOOR_DROP = 4.0;
const CMD_RESET_TWISTED_LOOP = 5.0;
const CMD_PLUCK_DEFAULT_SPAN = 6.0;

const PRESETS = [
  { id: 0, name: "얇은 문구용", L_mm: 125, w_mm: 1.6, t_mm: 1.1, E_mpa: 1.6, eta: 32, brk: 5.2 },
  { id: 1, name: "두꺼운 포장용", L_mm: 180, w_mm: 6.0, t_mm: 1.4, E_mpa: 1.8, eta: 48, brk: 5.5 },
  { id: 2, name: "낡고 뻣뻣함", L_mm: 125, w_mm: 1.6, t_mm: 1.1, E_mpa: 4.2, eta: 110, brk: 2.4 },
];

const state = {
  bevyReady: false,
  audioWasmBytes: null,
  audioWasmPromise: null,
  audioCtx: null,
  workletNode: null,
  workletReady: false,
  handoverStarted: false,
  muted: false,
  snapshotCount: 0,
  cpuMs: 0.0,
  lastRms: 0.0,
  peakRmsEver: 0.0,
  workletPhysicsHz: 48000,
  workletCflMax: 0.44,
  pendingWorkletCmds: [],
};

// Expose live diagnostic object for E2E verification & developer inspection
window.__rubberDebug = {
  getState: () => ({
    bevyReady: state.bevyReady,
    mode: state.workletReady ? "AudioWorklet" : "LocalFallback",
    audioState: state.audioCtx ? state.audioCtx.state : "locked",
    sampleRate: state.audioCtx ? state.audioCtx.sampleRate : 0,
    snapshotCount: state.snapshotCount,
    cpuMs: state.cpuMs,
    lastRms: state.lastRms,
    peakRmsEver: state.peakRmsEver,
    physicsHz: state.workletPhysicsHz,
    cflMax: state.workletCflMax,
    telemetry: state.bevyReady ? Array.from(get_hud_telemetry()) : [],
  }),
  unlockAndPluck: async () => {
    await ensureAudioWorkletUnlocked();
    dispatchAction(0);
  },
};

// --- DOM elements ---
const audioBar = document.getElementById("audio-bar");
const audioPill = document.getElementById("audio-pill");
const audioLabel = document.getElementById("audio-label");
const meterFill = document.getElementById("meter-fill");
const btnMute = document.getElementById("btn-mute");
const controlsCard = document.getElementById("controls-card");
const btnTogglePanel = document.getElementById("btn-toggle-panel");

const hudTension = document.getElementById("hud-tension");
const hudTensionSub = document.getElementById("hud-tension-sub");
const hudFreq = document.getElementById("hud-freq");
const hudStretch = document.getElementById("hud-stretch");
const hudCpu = document.getElementById("hud-cpu");
const hudPhys = document.getElementById("hud-phys");
const hudStatus = document.getElementById("hud-status");
const hudContacts = document.getElementById("hud-contacts");

const sliders = {
  L: document.getElementById("slider-L"),
  w: document.getElementById("slider-w"),
  t: document.getElementById("slider-t"),
  E: document.getElementById("slider-E"),
  eta: document.getElementById("slider-eta"),
  brk: document.getElementById("slider-brk"),
};

const vals = {
  L: document.getElementById("val-L"),
  w: document.getElementById("val-w"),
  t: document.getElementById("val-t"),
  E: document.getElementById("val-E"),
  eta: document.getElementById("val-eta"),
  brk: document.getElementById("val-brk"),
};

const presetButtons = Array.from(document.querySelectorAll(".preset-btn"));

// Pre-fetch ultra-lightweight rubber-audio-wasm bytes immediately so first-click handover is instant
state.audioWasmPromise = fetch("./pkg/audio/rubber_audio_wasm_bg.wasm")
  .then((res) => {
    if (!res.ok) throw new Error(`Failed to fetch audio wasm: ${res.status}`);
    return res.arrayBuffer();
  })
  .then((buf) => {
    state.audioWasmBytes = buf;
    return buf;
  })
  .catch((err) => {
    console.error("[rubber-audio] wasm prefetch failed:", err);
    return null;
  });

function readSliderParamsSI() {
  return {
    L: parseFloat(sliders.L.value) * 1e-3,
    w: parseFloat(sliders.w.value) * 1e-3,
    t: parseFloat(sliders.t.value) * 1e-3,
    E: parseFloat(sliders.E.value) * 1e6,
    eta: parseFloat(sliders.eta.value),
    brk: parseFloat(sliders.brk.value),
  };
}

function updateSliderReadouts() {
  vals.L.textContent = `${parseFloat(sliders.L.value).toFixed(0)} mm`;
  vals.w.textContent = `${parseFloat(sliders.w.value).toFixed(1)} mm`;
  vals.t.textContent = `${parseFloat(sliders.t.value).toFixed(2)} mm`;
  vals.E.textContent = `${parseFloat(sliders.E.value).toFixed(2)} MPa`;
  vals.eta.textContent = `${parseFloat(sliders.eta.value).toFixed(0)} Pa·s`;
  vals.brk.textContent = `${parseFloat(sliders.brk.value).toFixed(1)}×`;
}

function setSlidersFromSI(p6) {
  sliders.L.value = String((p6[0] * 1e3).toFixed(0));
  sliders.w.value = String((p6[1] * 1e3).toFixed(1));
  sliders.t.value = String((p6[2] * 1e3).toFixed(2));
  sliders.E.value = String((p6[3] * 1e-6).toFixed(2));
  sliders.eta.value = String(p6[4].toFixed(0));
  sliders.brk.value = String(p6[5].toFixed(1));
  updateSliderReadouts();

  // Highlight matching preset if close
  let matched = -1;
  for (const pr of PRESETS) {
    if (
      Math.abs(p6[0] * 1e3 - pr.L_mm) < 1.0 &&
      Math.abs(p6[1] * 1e3 - pr.w_mm) < 0.15 &&
      Math.abs(p6[3] * 1e-6 - pr.E_mpa) < 0.15
    ) {
      matched = pr.id;
      break;
    }
  }
  presetButtons.forEach((btn) => {
    btn.classList.toggle("active", Number(btn.dataset.preset) === matched);
  });
}

function postWorkletCommand(cmdFloat64) {
  if (state.workletNode) {
    state.workletNode.port.postMessage({ type: "cmd", data: cmdFloat64 });
  } else if (state.handoverStarted) {
    state.pendingWorkletCmds.push(cmdFloat64);
  }
}

function dispatchParamsFromSliders() {
  updateSliderReadouts();
  presetButtons.forEach((b) => b.classList.remove("active"));
  const p = readSliderParamsSI();
  if (state.bevyReady) {
    ui_set_params(p.L, p.w, p.t, p.E, p.eta, p.brk);
  }
  if (state.workletReady || state.handoverStarted) {
    postWorkletCommand(new Float64Array([CMD_SET_PARAMS, p.L, p.w, p.t, p.E, p.eta, p.brk]));
  }
}

function dispatchPreset(presetId) {
  const pr = PRESETS[presetId] || PRESETS[0];
  sliders.L.value = String(pr.L_mm);
  sliders.w.value = String(pr.w_mm);
  sliders.t.value = String(pr.t_mm);
  sliders.E.value = String(pr.E_mpa);
  sliders.eta.value = String(pr.eta);
  sliders.brk.value = String(pr.brk);
  updateSliderReadouts();
  presetButtons.forEach((b) => b.classList.toggle("active", Number(b.dataset.preset) === presetId));

  if (state.bevyReady) {
    ui_apply_preset(presetId);
  }
  if (state.workletReady || state.handoverStarted) {
    postWorkletCommand(new Float64Array([CMD_APPLY_PRESET, presetId]));
  }
}

function dispatchAction(actionId) {
  if (state.bevyReady) {
    ui_trigger_action(actionId);
  }
  if (state.workletReady || state.handoverStarted) {
    let wire;
    if (actionId === 0) wire = new Float64Array([CMD_PLUCK_DEFAULT_SPAN, 0.017]);
    else if (actionId === 1) wire = new Float64Array([CMD_RESET_TWO_PINS]);
    else if (actionId === 2) wire = new Float64Array([CMD_RESET_FLOOR_DROP]);
    else if (actionId === 3) wire = new Float64Array([CMD_RESET_TWISTED_LOOP, 4.0]);
    if (wire) postWorkletCommand(wire);
  }
}

/**
 * Unlocks Web Audio on the user's first gesture, loads the standalone AudioWorklet WASM,
 * and performs a lossless state handover from Bevy's main-thread fallback into AudioWorklet.
 */
async function ensureAudioWorkletUnlocked() {
  if (state.workletReady) {
    if (state.audioCtx && state.audioCtx.state === "suspended") {
      await state.audioCtx.resume();
    }
    return;
  }
  if (state.handoverStarted) return;
  state.handoverStarted = true;

  audioLabel.textContent = "48 kHz AudioWorklet 연결 중...";

  try {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    const ctx = new AudioCtx({ sampleRate: 48000, latencyHint: "interactive" });
    state.audioCtx = ctx;
    if (ctx.state === "suspended") {
      await ctx.resume();
    }

    const wasmBytes = state.audioWasmBytes || (await state.audioWasmPromise);
    if (!wasmBytes) {
      throw new Error("rubber_audio_wasm_bg.wasm unavailable");
    }

    await ctx.audioWorklet.addModule("./worklet/rubber-worklet.js");

    // Synchronously capture exact current state from Bevy's LocalFallback and switch to ExternalWorklet
    const initialState = state.bevyReady ? export_state_and_switch_to_worklet() : new Float64Array(0);

    const node = new AudioWorkletNode(ctx, "rubber-band-processor", {
      numberOfInputs: 0,
      numberOfOutputs: 1,
      outputChannelCount: [2],
      processorOptions: {
        wasmBytes: wasmBytes.slice(0),
        initialState,
        sampleRate: ctx.sampleRate,
      },
    });

    node.port.onmessage = (event) => {
      const msg = event.data;
      if (!msg) return;
      if (msg.type === "ready") {
        state.workletReady = true;
        state.workletPhysicsHz = msg.physicsHz || ctx.sampleRate;
        state.workletCflMax = msg.cflMax || 0.44;
        audioPill.classList.add("active");
        audioPill.classList.remove("error");
        audioLabel.textContent = `AudioWorklet ${(ctx.sampleRate / 1000).toFixed(0)} kHz 활성`;
      } else if (msg.type === "snapshot") {
        state.snapshotCount += 1;
        state.cpuMs = msg.cpuMs;
        state.lastRms = msg.rms;
        if (msg.peakRms > state.peakRmsEver) state.peakRmsEver = msg.peakRms;
        state.workletPhysicsHz = msg.physicsHz;
        state.workletCflMax = msg.cflMax;
        if (state.bevyReady && msg.packed) {
          push_worklet_snapshot(msg.packed);
        }
      } else if (msg.type === "error") {
        console.error("[rubber-worklet error]", msg.message);
        audioPill.classList.add("error");
        audioLabel.textContent = "오디오 워크렛 오류";
      }
    };

    node.connect(ctx.destination);
    state.workletNode = node;

    // Flush any commands queued during async addModule startup
    while (state.pendingWorkletCmds.length > 0) {
      const queued = state.pendingWorkletCmds.shift();
      node.port.postMessage({ type: "cmd", data: queued });
    }
  } catch (err) {
    console.error("[rubber-audio] AudioWorklet unlock failed:", err);
    state.handoverStarted = false;
    audioPill.classList.add("error");
    audioLabel.textContent = "오디오 활성화 실패 (재클릭 시도)";
  }
}

// Prevent UI panel interactions from falling through to the Bevy canvas
for (const panel of [document.getElementById("top-left"), document.getElementById("right-dock")]) {
  for (const evt of ["pointerdown", "mousedown", "wheel", "contextmenu"]) {
    panel.addEventListener(evt, (e) => e.stopPropagation());
  }
}

// Unlock AudioWorklet on the very first user gesture anywhere in the window
const firstGestureHandler = () => {
  ensureAudioWorkletUnlocked();
};
window.addEventListener("pointerdown", firstGestureHandler, { capture: true, passive: true });
window.addEventListener("keydown", firstGestureHandler, { capture: true, passive: true });

audioBar.addEventListener("click", () => {
  ensureAudioWorkletUnlocked();
});

btnMute.addEventListener("click", (e) => {
  e.stopPropagation();
  ensureAudioWorkletUnlocked();
  state.muted = !state.muted;
  btnMute.textContent = state.muted ? "음소거됨" : "소리 켜짐";
  if (state.workletNode) {
    state.workletNode.port.postMessage({ type: "mute", muted: state.muted });
  }
});

btnTogglePanel.addEventListener("click", () => {
  controlsCard.classList.toggle("collapsed");
  btnTogglePanel.textContent = controlsCard.classList.contains("collapsed") ? "열기" : "접기";
});

// Wire 6 parametric sliders
for (const input of Object.values(sliders)) {
  input.addEventListener("input", dispatchParamsFromSliders);
}

// Wire 3 presets
presetButtons.forEach((btn) => {
  btn.addEventListener("click", () => {
    ensureAudioWorkletUnlocked();
    dispatchPreset(Number(btn.dataset.preset));
  });
});

// Wire 4 action buttons
document.getElementById("btn-pluck").addEventListener("click", () => {
  ensureAudioWorkletUnlocked();
  dispatchAction(0);
});
document.getElementById("btn-reset").addEventListener("click", () => {
  ensureAudioWorkletUnlocked();
  dispatchAction(1);
});
document.getElementById("btn-floor").addEventListener("click", () => {
  ensureAudioWorkletUnlocked();
  dispatchAction(2);
});
document.getElementById("btn-twist").addEventListener("click", () => {
  ensureAudioWorkletUnlocked();
  dispatchAction(3);
});

// HUD refresh loop (~15 Hz DOM updates so zero layout thrashing)
function updateHudLoop() {
  if (state.bevyReady) {
    const t = get_hud_telemetry();
    if (t && t.length >= 8) {
      const meanT = t[0];
      const maxT = t[1];
      const maxStretch = t[2];
      const estFreq = t[3];
      const isBroken = t[4] > 0.5;
      const contacts = Math.round(t[5]);
      const physHz = state.workletReady ? state.workletPhysicsHz : t[6];
      const cfl = state.workletReady ? state.workletCflMax : t[7];

      hudTension.textContent = `${meanT.toFixed(2)} N`;
      hudTensionSub.textContent = `최대 ${maxT.toFixed(2)} N`;
      hudFreq.textContent = estFreq > 15 ? `${Math.round(estFreq)} Hz` : "— Hz";
      hudStretch.textContent = `신장 λ = ${maxStretch.toFixed(2)}×`;

      const budgetMs = 128.0 / ((state.audioCtx ? state.audioCtx.sampleRate : 48000) / 1000.0);
      if (state.workletReady) {
        const pct = Math.min(999, (state.cpuMs / budgetMs) * 100);
        hudCpu.textContent = `${state.cpuMs.toFixed(2)} ms (${pct.toFixed(0)}%)`;
        hudCpu.className = pct > 75 ? "hud-val warn" : "hud-val ok";
      } else {
        hudCpu.textContent = "대기 (프리뷰)";
        hudCpu.className = "hud-val";
      }
      hudPhys.textContent = `${(physHz / 1000).toFixed(0)} kHz · CFL ${cfl.toFixed(2)}`;

      if (isBroken) {
        hudStatus.textContent = "파단됨 (Snapped!)";
        hudStatus.className = "hud-val warn";
      } else if (maxStretch > 2.3) {
        hudStatus.textContent = "응력 백화";
        hudStatus.className = "hud-val accent";
      } else {
        hudStatus.textContent = "탄성 정상";
        hudStatus.className = "hud-val ok";
      }
      hudContacts.textContent = `자기충돌 ${contacts}쌍`;
    }
  }

  // Smooth audio RMS meter bar (log-ish dB curve for visual clarity)
  const level = Math.min(1.0, Math.sqrt(state.lastRms * 5.5));
  meterFill.style.width = `${(level * 100).toFixed(1)}%`;

  setTimeout(updateHudLoop, 66);
}

// Boot Bevy 0.20 WebGL2 renderer
async function boot() {
  updateSliderReadouts();
  await initBevy();
  state.bevyReady = true;

  // Forward Bevy pointer/pin/keyboard commands to AudioWorklet after handover
  set_command_sink((cmdFloat64) => {
    postWorkletCommand(cmdFloat64);
  });

  // Sync HTML sliders if user presses keyboard shortcuts 1/2/3 inside Bevy
  set_params_sync_sink((p6) => {
    setSlidersFromSI(p6);
  });

  updateHudLoop();

  try {
    start_rubber_bevy("#rubber-canvas");
  } catch (err) {
    if (!String(err).includes("Using exceptions for control flow")) {
      console.error("[rubber-bevy] fatal error:", err);
    }
  }
}

boot();
