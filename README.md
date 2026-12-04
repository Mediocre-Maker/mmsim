# mmsim

[한국어 (Korean)](README.ko.md)

Mediocre-Maker's high-precision physics, acoustics, and system simulation **Digital Twin** monorepo.

## Role & Ecosystem Integration

`mmsim` pairs with [`Mediocre-Maker/mmcad`](https://github.com/Mediocre-Maker/mmcad) and [`Mediocre-Maker/mmgadget`](https://github.com/Mediocre-Maker/mmgadget) to reproduce and verify how physical mechanisms deform, vibrate, collide, resonate, and operate under real-world physics and acoustics before and after fabrication.

- **[`Mediocre-Maker/mmcad`](https://github.com/Mediocre-Maker/mmcad)**: Lightweight pure-Rust headless 3D polyhedral modeling engine, CLI, WASM, and MCP server for AI agents and parametric CAD workflows—exporting `.glb`, `.3mf`, `.stl`, and `.step` with pre-slicer 3D-printing printability checks.
- **[`Mediocre-Maker/mmgadget`](https://github.com/Mediocre-Maker/mmgadget)**: Physical hardware mechanisms, interactive gadgets, parametric CAD assemblies, tolerance/fit verification, and 3D-printed fabrication (`.3mf`/`.stl`).
- **`mmsim` (`Mediocre-Maker/mmsim`)**: High-precision **Digital Twin** physics, acoustics, and system simulation validating real-world behavior and operating limits across Rust, WASM, and Bevy/WGSL.
- **Shared Contract**: Part dimensions, material and actuation parameters, assembly manifests, and CAD/3D meshes (`.glb`/`.stl`/`.3mf`) are shared across repositories so design changes stay synchronized between CAD modeling, physical fabrication, and simulation.
- **Web & Content**: Interactive WASM/WebGL2 browser demos are published on [`mediocremaker.org`](https://mediocremaker.org), and simulation-vs-hardware build comparisons are shared through Mediocre Maker video content.

```text
+----------------------------------------+      Shared Contract       +----------------------------------------+
|           mmcad & mmgadget             |  (Dimensions · Params ·    |                 mmsim                  |
|  Parametric CAD (.glb/.3mf/.stl/.step) | <========================> |  Digital Twin Physics · Acoustics ·    |
|  3D Printing · Electronics & Gadgets   |   Assembly Manifests ·     |  System Simulation & Limit Validation  |
|                                        |   CAD Mesh Sync)           |  (Rust · WASM · Bevy/WGSL)             |
+----------------------------------------+                            +-------------------+--------------------+
                                                                                          |
                                                                   +----------------------+----------------------+
                                                                   v                                             v
                                                      +-------------------------+                   +-------------------------+
                                                      |    mediocremaker.org    |                   |   Mediocre Maker Video  |
                                                      |  Interactive WASM Demos |                   |  Build & Sim Comparisons|
                                                      +-------------------------+                   +-------------------------+
```

## Included Simulation Projects

```text
mmsim/
└── rubber-band/                    # Parametric yellow rubber band physics & acoustics simulator (Rust 2024 workspace)
    ├── Cargo.toml
    ├── Cargo.lock
    ├── crates/
    │   ├── rubber-core/            # Zero-dependency, zero-allocation pure-Rust 48–96 kHz Cosserat elastic ribbon physics & physics-emergent acoustics engine
    │   ├── rubber-audio-wasm/      # Ultra-lightweight WASM bridge running rubber-core in real time (48–96 kHz) inside a browser AudioWorklet
    │   └── rubber-bevy/            # Minimal Bevy 0.20 3D renderer (WebGL2/native) with custom WESL/WGSL natural latex shader (src/shaders/rubber_latex.wesl)
    ├── scripts/
    │   └── build_web.sh            # wasm-bindgen + wasm-opt static web bundle build script (outputs to web/pkg/audio and web/pkg/bevy)
    └── web/                        # Static web demo (build outputs to web/pkg/; no COOP/COEP headers required)
```

### Building, Testing, and Running `rubber-band/`

```sh
# Run physics and acoustics tests
cd rubber-band && cargo test

# Optional: generate 48 kHz WAV verification clips into target/wav_out/
cargo run -p rubber-core --example dump_wav --release

# Build the static web WASM bundle (generates web/pkg/)
./scripts/build_web.sh

# Preview the web demo locally with a static HTTP server
python3 -m http.server 8080 --bind 127.0.0.1 --directory web
```

## Repository Policy

- Do not commit build artifacts, generated media, or environment directories (`target/`, `**/pkg/`, `*.wasm`, `*.wav`, `node_modules/`, `.venv/`, etc.).
- Track only source code, `Cargo.toml`/`Cargo.lock`, shaders, web entry files, build scripts, shared parameters/manifests, and documentation.

## Contributing

Bug reports, improvement ideas, and feedback are warmly welcome via **GitHub Issues**. Because this repository is maintained through a solo/internal workflow, **external Pull Requests are not accepted.**

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for full guidelines (English and Korean).

## License

This repository is distributed under the [MIT License](LICENSE).
