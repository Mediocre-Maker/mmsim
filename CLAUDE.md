# mmsim

Mediocre-Maker's high-precision physics, acoustics, and system simulation **Digital Twin** monorepo (`Mediocre-Maker/mmsim`).

## Public Documentation Policy
- **English primary, supplementary Korean when helpful**:
  - `README.md` is written in English as the primary public entry point, with a top link to `README.ko.md`.
  - `README.ko.md` provides a concise Korean counterpart linking back to `README.md`.
  - `CONTRIBUTING.md` is English-first bilingual (English section first, Korean translation below).
  - `CLAUDE.md` is written in English and kept strictly public-safe.

## Repository Structure
- Root Cargo workspace (`Cargo.toml`):
  - `crates/mmsim-cli`: lightweight headless pure-Rust agent-first `mmsim` CLI (`list`, `schema`, `run`, `verify`, `build-web`, `version`) depending solely on `rubber-core` (zero Bevy/wgpu/winit GUI dependencies)
- Place each simulation project in its own top-level directory directly under the repository root.
- Current project: `rubber-band/` (Rust 2024 workspace, excluded from root workspace)
  - `crates/rubber-core`: zero-dependency, zero-allocation pure-Rust 48–96 kHz Cosserat elastic ribbon physics and physics-emergent acoustics engine (`tests/physics_and_acoustics.rs`, `examples/dump_wav.rs`)
  - `crates/rubber-audio-wasm`: ultra-lightweight WASM bridge running `rubber-core` in real time inside a browser `AudioWorklet`
  - `crates/rubber-bevy`: minimal Bevy 0.20 3D renderer (WebGL2/native) with custom WESL/WGSL natural latex shader (`src/shaders/rubber_latex.wesl`)
  - `scripts/build_web.sh` & `web/`: `wasm-bindgen` + `wasm-opt` static web bundle build pipeline and demo (`web/pkg/` output, no COOP/COEP headers required)

## Public Ecosystem Linkage (`mmcad` ↔ `mmgadget` ↔ `mmsim`)
- **[`Mediocre-Maker/mmcad`](https://github.com/Mediocre-Maker/mmcad)**: Pure-Rust headless 3D polyhedral modeling engine, CLI, WASM, and MCP server generating parametric CAD geometry and `.glb`/`.3mf`/`.stl`/`.step` assets with pre-slicer printability checks.
- **[`Mediocre-Maker/mmgadget`](https://github.com/Mediocre-Maker/mmgadget)**: Physical hardware mechanisms, interactive gadgets, parametric CAD assemblies, tolerance/fit verification, and 3D-printed fabrication.
- **`Mediocre-Maker/mmsim`**: Digital Twin physics, acoustics, and system simulation reproducing and validating real-world operating behavior and limits before and after fabrication.
- **Shared Contract**: Synchronize part dimensions, material/actuation parameters, assembly manifests, and CAD/3D meshes (`.glb`/`.stl`/`.3mf`) across CAD, fabrication, and simulation.
- **Public Outlets**: Interactive WASM/WebGL2 browser demos on `mediocremaker.org` and build/simulation comparisons in Mediocre Maker video content.

## Public Hygiene & Git Rules
- Public MIT-licensed open-source repository; accept external feedback and bug reports via **GitHub Issues** only (external Pull Requests are not accepted).
- Commit author and remote settings follow the repository's `.git/config`. Never include personal identifying information (real names, personal emails), local absolute paths, machine hostnames, internal/private repository names, or secrets in code, documentation, or commits.
- Never include `Co-Authored-By` trailers or session URLs in commit messages.
- Never commit build artifacts, generated media, or secrets (`target/`, `**/pkg/`, `**/*.wasm`, `*.wav`, `node_modules/`, `.venv/`, `.env`). Always verify `git status` and staged file sizes before committing.
- Never force-push.

## Key Verification Commands
```sh
cargo test --release
cargo build --release && cargo tree -p mmsim-cli
cd rubber-band && cargo test
cd rubber-band && ./scripts/build_web.sh
```
