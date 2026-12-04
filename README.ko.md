# mmsim

[English](README.md)

Mediocre-Maker의 정밀 물리·음향·시스템 시뮬레이션 및 **Digital Twin** 모노레포입니다.

## 역할과 에코시스템 연동 구조

`mmsim`은 [`Mediocre-Maker/mmcad`](https://github.com/Mediocre-Maker/mmcad) 및 [`Mediocre-Maker/mmgadget`](https://github.com/Mediocre-Maker/mmgadget)과 연동해, 기구가 실제 환경에서 변형·진동·충돌·공진·동작하는 과정을 제작 전후로 정밀하게 재현·검증합니다.

- **[`Mediocre-Maker/mmcad`](https://github.com/Mediocre-Maker/mmcad)**: AI 에이전트와 파라메트릭 CAD 워크플로를 위한 초경량 Pure-Rust 헤드리스 3D 모델링 엔진·CLI·WASM·MCP 서버 (`.glb`, `.3mf`, `.stl`, `.step` 내보내기 및 3D 프린팅 출력성 검증).
- **[`Mediocre-Maker/mmgadget`](https://github.com/Mediocre-Maker/mmgadget)**: 실물 기구·장치(파라메트릭 CAD, 공차·조립 검증, 3D 프린팅, 전자/가젯) 제작.
- **`mmsim` (`Mediocre-Maker/mmsim`)**: Rust·WASM·Bevy/WGSL 기반 **Digital Twin** 물리·음향·시스템 시뮬레이션 및 한계 검증.
- **공유 규약**: 부품 치수, 물성·구동 파라미터, 어셈블리 매니페스트, CAD/3D 메시(`.glb`/`.stl`/`.3mf`)를 공유해 CAD 설계·실물 출력·시뮬레이션 모델이 일관되게 동기화되도록 구성합니다.
- **웹·콘텐츠 연계**: 브라우저 WASM/WebGL2 인터랙티브 데모는 [`mediocremaker.org`](https://mediocremaker.org)에 게시하고, 시뮬레이션 검증과 실물 비교 과정은 Mediocre Maker 영상 콘텐츠로 공유합니다.

## 포함된 시뮬레이션 프로젝트

```text
mmsim/
└── rubber-band/                    # 파라메트릭 노란 고무줄 물리·음향 시뮬레이터 (Rust 2024 워크스페이스)
    ├── Cargo.toml
    ├── Cargo.lock
    ├── crates/
    │   ├── rubber-core/            # 무의존성·무할당 Pure-Rust 48–96 kHz Cosserat 탄성 리본 물리·음향 엔진
    │   ├── rubber-audio-wasm/      # 브라우저 AudioWorklet에서 rubber-core를 48–96 kHz 실시간 구동하는 WASM 브리지
    │   └── rubber-bevy/            # 커스텀 WESL/WGSL 라텍스 셰이더(src/shaders/rubber_latex.wesl)를 적용한 Bevy 0.20 3D 렌더러
    ├── scripts/
    │   └── build_web.sh            # wasm-bindgen + wasm-opt 정적 웹 번들 빌드 스크립트
    └── web/                        # 정적 웹 데모 (빌드 시 web/pkg/ 출력, COOP/COEP 불필요)
```

### `rubber-band/` 로컬 테스트 및 빌드

```sh
# 물리·음향 엔진 테스트
cd rubber-band && cargo test

# 선택: target/wav_out/에 48 kHz WAV 검증 클립 생성
cargo run -p rubber-core --example dump_wav --release

# 웹 데모용 WASM 번들 빌드 (web/pkg/ 생성)
./scripts/build_web.sh

# 정적 파일 서버로 로컬 확인
python3 -m http.server 8080 --bind 127.0.0.1 --directory web
```

## 저장소 운영 원칙

- `target/`, `**/pkg/`, `*.wasm`, `*.wav`, `node_modules/`, `.venv/` 등 대용량 빌드 산출물과 생성 오디오/영상 파일은 커밋하지 않습니다.
- 소스 코드, `Cargo.toml`/`Cargo.lock`, 셰이더, 웹 엔트리 파일, 빌드 스크립트, 공유 파라미터·매니페스트·문서만 Git으로 추적합니다.

## 기여 정책 (Contributing)

버그 제보, 개선 아이디어, 피드백은 **GitHub Issues**로 환영합니다. 다만 이 저장소는 내부 워크플로 중심으로 운영되고 있어 **외부 Pull Request는 받지 않습니다.**

자세한 안내는 [`CONTRIBUTING.md`](CONTRIBUTING.md)를 참고해 주세요.

## 라이선스 (License)

이 저장소는 [MIT License](LICENSE)에 따라 배포됩니다.
