// Side-effect-only polyfill module imported BEFORE wasm-bindgen glue inside AudioWorkletGlobalScope.
// ES module evaluation order guarantees this executes prior to any subsequent imports.
if (typeof globalThis.TextDecoder === "undefined") {
  globalThis.TextDecoder = class TextDecoder {
    decode(bytes) {
      if (!bytes || bytes.length === 0) return "";
      const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
      let out = "";
      for (let i = 0; i < u8.length; i++) {
        out += String.fromCharCode(u8[i]);
      }
      return out;
    }
  };
}
if (typeof globalThis.TextEncoder === "undefined") {
  globalThis.TextEncoder = class TextEncoder {
    encode(str) {
      const s = String(str ?? "");
      const out = new Uint8Array(s.length);
      for (let i = 0; i < s.length; i++) {
        out[i] = s.charCodeAt(i) & 0xff;
      }
      return out;
    }
  };
}
