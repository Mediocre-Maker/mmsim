# mmsim

Mediocre-Maker의 정밀 물리·음향·시스템 시뮬레이션 및 **Digital Twin** 모노레포입니다.

## 역할과 Digital Twin 연동 구조

`mmsim`은 실물 기구를 제작하는 [`mmgadget`](https://github.com/Mediocre-Maker/mmgadget)과 짝을 이루어, 기구가 실제로 구동되는 물리·음향·시스템 환경까지 극한으로 재현하고 검증합니다.

- **`mmgadget` (`Mediocre-Maker/mmgadget`)**: 실제 물리 기구·장치(파라메트릭 CAD, 3D 프린팅, 전자/가젯) 제작을 담당합니다. 파라메트릭 CAD로 `.3mf`/`.stl` 모델을 생성해 3D 프린팅 및 실물 제작을 수행합니다.
- **`mmsim` (`Mediocre-Maker/mmsim`)**: `mmgadget`의 기구 설계가 실제 환경에서 어떻게 변형·진동·충돌·공진·동작하는지 정밀 물리·음향·시스템 모델로 재현해 제작 전후 검증을 수행하는 **Digital Twin 시뮬레이션**을 담당합니다.
- **양 저장소 연동 규약**: 부품 치수, 물성·구동 파라미터, 어셈블리 매니페스트, CAD 메시(`.stl`/`.3mf` 등)를 공유 규약으로 연동해 설계가 바뀌면 실물 출력과 시뮬레이션 모델이 일관되게 동기화되도록 구성합니다.
- **웹·콘텐츠 연계**: 브라우저에서 직접 실행할 수 있는 WASM/WebGL2 인터랙티브 데모는 [`mediocremaker.org`](https://mediocremaker.org)에 게시하고, 시뮬레이션 검증 결과와 실물 비교 과정은 Mediocre Maker 영상 콘텐츠로 공유합니다.

```text
+-----------------------------------+         공유 규약          +-----------------------------------+
|             mmgadget              |  (부품 치수 · 파라미터)   |               mmsim               |
|  파라메트릭 CAD (.3mf/.stl 생성)  | <=======================> |   Digital Twin 물리·음향·시스템   |
|  실물 3D 프린팅 · 전자/가젯 제작  |  (어셈블리 매니페스트 ·   |   정밀 시뮬레이션 및 한계 검증    |
|                                   |   CAD 메시 동기화)        |   (Rust · WASM · Bevy/WGSL)       |
+-----------------------------------+                           +-----------------+-----------------+
                                                                                  |
                                                           +----------------------+----------------------+
                                                           v                                             v
                                              +-------------------------+                   +-------------------------+
                                              |    mediocremaker.org    |                   |   Mediocre Maker 영상   |
                                              |  인터랙티브 WASM 데모   |                   |   제작·시뮬레이션 비교  |
                                              +-------------------------+                   +-------------------------+
```

## 현재 포함된 시뮬레이션 프로젝트

```text
mmsim/
└── rubber-band/                    # 파라메트릭 노란 고무줄 물리·음향 시뮬레이터 (Rust 2024 워크스페이스)
    ├── Cargo.toml
    ├── Cargo.lock
    ├── crates/
    │   ├── rubber-core/            # 무의존성(zero-dependency) Pure-Rust 48–96 kHz Cosserat 탄성 리본 물리·음향 엔진
    │   ├── rubber-audio-wasm/      # 브라우저 AudioWorklet에서 rubber-core를 48–96 kHz 실시간 구동하는 WASM 브리지
    │   └── rubber-bevy/            # 커스텀 WESL/WGSL 라텍스 셰이더(rubber_latex.wesl)를 적용한 Bevy 0.20 3D 렌더러
    ├── scripts/
    │   └── build_web.sh            # wasm-bindgen + wasm-opt 정적 웹 번들 빌드 스크립트
    └── web/                        # 정적 웹 데모 (빌드 시 web/pkg/ 출력, COOP/COEP 불필요)
```

### `rubber-band/` 로컬 실행 및 빌드

```sh
# 물리·음향 엔진 테스트
cd rubber-band && cargo test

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

자세한 안내와 영문 요약은 [`CONTRIBUTING.md`](CONTRIBUTING.md)를 참고해 주세요.

## 라이선스 (License)

이 저장소는 [MIT License](LICENSE)에 따라 배포됩니다.
