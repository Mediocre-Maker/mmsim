# mmsim

Mediocre-Maker의 정밀 물리·음향·시스템 시뮬레이션 및 **Digital Twin** 모노레포 (`Mediocre-Maker/mmsim`).

## 구성
- 최상위 디렉터리 아래에 시뮬레이션 프로젝트 단위로 배치한다. 새 시뮬레이션 프로젝트도 루트 직하위 디렉터리에 추가한다.
- 현재 프로젝트: `rubber-band/` (Rust 2024 워크스페이스)
  - `crates/rubber-core`: 무의존성 Pure-Rust 48–96 kHz Cosserat 탄성 리본 물리 및 물리 창발 음향 엔진 (`tests/physics_and_acoustics.rs`, `examples/dump_wav.rs`)
  - `crates/rubber-audio-wasm`: 브라우저 AudioWorklet 실시간 구동용 초경량 WASM 브리지
  - `crates/rubber-bevy`: 커스텀 WESL/WGSL 라텍스 셰이더(`src/shaders/rubber_latex.wesl`)를 적용한 경량 Bevy 0.20 3D 렌더러(WebGL2/네이티브)
  - `scripts/build_web.sh` & `web/`: `wasm-bindgen` + `wasm-opt` 정적 웹 번들 빌드 및 웹 데모 (`web/pkg/`로 빌드 출력, COOP/COEP 불필요)

## `mmgadget` Digital Twin 연동 원칙
- **실물 제작 (`mmgadget`)**: 파라메트릭 CAD, 3D 프린팅, 전자/가젯 제작을 담당한다. 파라메트릭 CAD로 `.3mf`/`.stl` 모델을 생성해 3D 프린팅·실물 제작을 진행한다.
- **시뮬레이션 검증 (`mmsim`)**: `mmgadget` 기구가 실제로 구동되는 물리·음향·시스템 환경까지 극한으로 재현·검증하는 Digital Twin을 담당한다.
- **공유 규약**: 양 저장소는 부품 치수, 물성·구동 파라미터, 어셈블리 매니페스트, CAD 메시를 공유해 설계와 시뮬레이션을 동기화한다.
- **외부 연계**: 브라우저용 데모는 `mediocremaker.org`로, 제작·검증 비교 자료는 Mediocre Maker 영상 콘텐츠로 연계한다.

## 작업 및 Git 규칙
- 이 저장소는 공개 MIT 라이선스 오픈소스 저장소이며, 외부 기여는 GitHub Issues로만 접수한다(외부 PR 미접수).
- 커밋 작성자 및 원격 설정은 저장소 로컬 `.git/config`를 따르며, 개인 정보(실명·개인 이메일)·로컬 절대경로·호스트명·시크릿을 코드, 문서, 커밋에 넣지 않는다.
- 커밋 메시지에 `Co-Authored-By`나 세션 주소를 넣지 않는다.
- `target/`, `**/pkg/`, `**/*.wasm`, `*.wav`, `node_modules/`, `.venv/`, `.env` 등 대용량 빌드 산출물과 시크릿은 절대 커밋하지 않는다. 커밋 전 `git status`와 스테이징된 파일 크기를 반드시 확인한다.
- `force-push`는 금지한다.

## 주요 확인 명령
```sh
cd rubber-band && cargo test
cd rubber-band && ./scripts/build_web.sh
```
