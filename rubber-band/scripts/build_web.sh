#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

WASM_BINDGEN="${WASM_BINDGEN:-$(command -v wasm-bindgen)}"
WASM_OPT="${WASM_OPT:-$(command -v wasm-opt || echo "$HOME/.cache/trunk/wasm-opt-version_123/bin/wasm-opt")}"

optimize_wasm() {
  local wasm_path="$1"
  local label="$2"
  local opt_flag="$3"
  local extra_flags="${4:-}"
  local raw_size
  raw_size=$(stat -c%s "$wasm_path")
  echo "    [$label] raw wasm size: $((raw_size / 1024)) KB"

  if [ -x "$WASM_OPT" ]; then
    # shellcheck disable=SC2086
    "$WASM_OPT" "$opt_flag" $extra_flags \
      --strip-debug \
      --strip-producers \
      --enable-bulk-memory \
      --enable-nontrapping-float-to-int \
      --enable-sign-ext \
      --enable-mutable-globals \
      -o "${wasm_path}.opt" \
      "$wasm_path"
    mv "${wasm_path}.opt" "$wasm_path"
    local opt_size gz_size br_info=""
    opt_size=$(stat -c%s "$wasm_path")
    gz_size=$(gzip -9 -c "$wasm_path" | wc -c)
    if command -v brotli >/dev/null 2>&1; then
      local br_size
      br_size=$(brotli -q 9 -c "$wasm_path" | wc -c)
      br_info=", brotli: $((br_size / 1024)) KB"
    fi
    echo "    [$label] opt wasm size: $((opt_size / 1024)) KB (gzip: $((gz_size / 1024)) KB${br_info})"
  fi
}

echo "==> 1/2 Building rubber-audio-wasm (AudioWorklet, wasm-release, -O3 speed)"
cargo build -p rubber-audio-wasm --lib --target wasm32-unknown-unknown --profile wasm-release
mkdir -p web/pkg/audio
"$WASM_BINDGEN" \
  --target web \
  --no-typescript \
  --out-dir web/pkg/audio \
  target/wasm32-unknown-unknown/wasm-release/rubber_audio_wasm.wasm
optimize_wasm web/pkg/audio/rubber_audio_wasm_bg.wasm "rubber-audio-wasm" "-O3"

echo "==> 2/2 Building rubber-bevy (Bevy 0.20 WebGL2 renderer, wasm-release, -Oz size)"
cargo build -p rubber-bevy --lib --target wasm32-unknown-unknown --profile wasm-release
mkdir -p web/pkg/bevy
"$WASM_BINDGEN" \
  --target web \
  --no-typescript \
  --out-dir web/pkg/bevy \
  target/wasm32-unknown-unknown/wasm-release/rubber_bevy.wasm
optimize_wasm web/pkg/bevy/rubber_bevy_bg.wasm "rubber-bevy" "-Oz" "--converge --low-memory-unused --zero-filled-memory --vacuum"

echo "==> Full static web bundle ready in $ROOT_DIR/web/ (no COOP/COEP required)"
