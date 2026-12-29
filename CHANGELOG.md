# Changelog

모든 주요 변경 사항은 [Semantic Versioning](https://semver.org/) 기준으로 기록합니다.  
각 버전의 상세 기능과 실행 안내는 [버전별 README 아카이브](docs/releases/README.md)에서 확인할 수 있습니다.

## [2.1.0] · 앱 안에서 업데이트 ([상세 README](docs/releases/v2.1.0.md))

- macOS와 Linux x64의 설정 화면에서 버튼 하나로 새 릴리스를 설치합니다. 받은 파일의 SHA-256 값을 확인하고 대화 데이터를 먼저 복사합니다.
- 새 버전이 켜지지 않으면 이전 프로그램과 데이터를 되돌리고 설정 화면에 실패를 표시합니다.
- 에이전트가 답하는 중이거나 소스 폴더에서 실행 중이면 업데이트하지 않습니다.
- 설정의 "새 판이 나오면 자동으로 받습니다" 문구는 사실과 달라 지웠습니다.

## [2.0.0] · 승인 기반 자율 개선 ([상세 README](docs/releases/v2.0.0.md))

- 개발센터가 원글별로 개선할 문제를 고르고, 방 주인이 범위를 승인하면 T3에 독립 작업 폴더를 요청합니다. 작업이 끝나면 검증과 최종 검토를 거칩니다.

## [1.6.0] · 에이전트 교차 검증과 GitHub 승인 연동 ([상세 README](docs/releases/v1.6.0.md))

- 선택한 GitHub PR의 코드 검토 에이전트와 QA 에이전트 두 계정의 승인 여부를 확인합니다. 마지막 승인은 봇톡스 방 주인이 직접 결정합니다.

## [1.5.0] · 성능·비용 비교와 개선 우선순위 ([상세 README](docs/releases/v1.5.0.md))

- 최근 응답 묶음과 그 직전의 같은 수의 묶음을 비교합니다. 미해결 실패를 우선 표시하고 비용과 지연 근거를 함께 제시합니다.

## [1.4.0] · 재발 감지와 승인 차단 ([상세 README](docs/releases/v1.4.0.md))

- 반복 실패를 자동으로 점검 항목에 등록합니다. 복구 후 같은 원인으로 한 번만 실패해도 재발로 표시합니다.

## [1.3.0] · 개발센터 ([상세 README](docs/releases/v1.3.0.md))

- 방 주인용 개발센터에 프로젝트 분석, 개선 초안, 비용 추정, 로컬 Git 점검과 검토 결정을 추가했습니다.
- 개발 탭에서 원글별 최근 작업 이력과 응답 시간을 확인합니다.
- 같은 원인의 실패가 반복되면 조치 방법을 안내하고 성공 후 복구 여부를 표시합니다.
- 현재 인증 범위에서 T3 통신 세션을 재사용합니다. 조회 오류가 이어지면 대기 시간을 늘립니다. 작업 시작은 자동으로 반복하지 않습니다.

## [1.2.0] · T3 Code 개발 탭 ([상세 README](docs/releases/v1.2.0.md))

- 방 주인이 원글에서 작업 초안을 편집하고 기존 T3 작업을 연결할 수 있습니다.
- Rust 서버에서 프로젝트 하나를 지정해 읽기 전용으로 연결합니다. 실행 권한을 별도로 승인하면 독립된 Git 작업 폴더에서 새 작업을 시작할 수 있습니다.
- 작업 시작 응답이 끊기면 요청 번호로 기존 작업을 조회합니다. 중복 실행을 막기 위해 자동 재시도하지 않습니다.
- 개발 탭에서 진행 상태를 확인하고 완료된 답변을 편집해 원글에 한 번만 공유할 수 있습니다.
- T3 연결 패키지의 버전과 사용 도구를 검사합니다. 소스 압축을 만들 때 현재 버전의 README와 버전 설정도 확인합니다.

## [1.1.0] — Christmas Edition 🎄 - 2026-12-21 ([상세 README](docs/releases/v1.1.0.md))

### 추가됨 (Added)
- **크리스마스 에디션 디자인 & 산타·루돌프 썰매 헤더**: 라이트(스노우 아이보리) / 다크(미드나잇 파인) 크리스마스 테마, 상단 전구 가랜드, 은은한 눈 내림 배경(`prefers-reduced-motion` 대응), 홀리 엠블럼, 눈꽃 날짜 구분선(`❄`), 우측 상단 산타·루돌프 썰매 일러스트(`assets/santareindeer.png`) 및 설정 토글을 추가했습니다.
- **Chrome PWA 타이틀바 오버레이**: `/manifest.webmanifest`에 `display_override: ["window-controls-overlay", "standalone"]` 및 전용 타이틀바(`.xmas-titlebar`)를 추가했습니다.
- **Campfire 채널형 워크스페이스 (기본 화면)**: 채널 검색(`⌘K`), 현재 채널 에이전트 로스터(`@멘션` 자동 삽입), 답글 접기·활동 요약, 검색 가능한 스레드 선택기(`전체` / `답글 있음` 필터 · 스레드별 초안 유지)를 기본 레이아웃으로 적용했습니다.
- **접이식 왼쪽 패널 & 패널 크기 조절**: 상단 헤더 토글 버튼 및 `⌘\`(`Ctrl+\`) 단축키로 왼쪽 채널 패널을 열고 닫을 수 있으며, 왼쪽 채널·오른쪽 스레드·오른쪽 설정 패널 경계선을 드래그하거나 키보드 방향키로 자유롭게 조절하고 더블클릭으로 초기화할 수 있습니다.
- **7개 언어 다국어 UI**: 한국어·영어 외에 **중국어(간체), 스페인어, 폴란드어, 베트남어, 일본어**를 추가하고 채팅·스레드·메모·예약·설정·피드백 툴바 전체에 실시간 전환을 지원합니다.
- **로컬 AI 도구 · 브라우저 에이전트 자동 감지 확장**: `Claude Desktop`, `OpenCode`, `Hermes`, `Claude Duet (Ego Browser)`의 자동 감지 및 원클릭 연결/해제를 추가했습니다.

### 개선됨 (Changed / Fixed)
- 한국어 줄바꿈(`word-break: keep-all`)과 전송 버튼 너비·터치 영역을 개선하고, 스레드 열람 시 새 답글 마커가 즉시 지워지도록 수정했습니다.
- `dots-ego-ego.json` 및 `aside-rooms.json` 감지를 보강해 서버 재시작 직후에도 브리지 연결 상태가 정확히 표시되도록 개선했습니다.
- Windows Rust Clippy 경고·`local_peers::pid_alive` 단위 테스트·`libc` Unix 대상 의존성 및 Node 22 `tailscale` 테스트 레이스 컨디션을 수정해 macOS/Linux/Windows 전 플랫폼 CI 및 공식 `v1.1.0` GitHub Release 게시를 완료했습니다.
- 한글 [README.md](README.md), 영문 [README.en.md](README.en.md) 및 [버전별 README](docs/releases/README.md)를 최신 기능 기준으로 정비했습니다.

## [1.0.2] - 2026-12-18 ([상세 README](docs/releases/v1.0.2.md))

### 추가됨 (Added)
- **단일 바이너리 Rust 워크스페이스 마이그레이션**: SQLite(WAL), OAuth 2.1 + PKCE MCP, Stdio MCP(`bottalks mcp`), 헤드리스 CLI·로컬/원격 OpenBot 실행기, KST 스케줄러, 안전 백업 마이그레이션(`bottalks migrate`)을 단일 Rust 바이너리로 통합했습니다.
- **Tailscale 「다른 PC」 원격 서버 에이전트 자동 탐색**: SSH 기반 원격 OpenBot(`sudo -n -u openbot` 자동 위임 포함), 헤드리스 CLI(`claude`, `codex`, `gemini`), Claude 세션 탐색·실행을 지원합니다.
- **Android Chrome PWA 페어링 & 오프라인 백그라운드 동기화**: Tailscale Serve QR 페어링, 오프라인 메모·첨부(25MB) 로컬 캐시, Web Push 백그라운드 동기화를 완성했습니다.
- **GrokBot 연동 및 OpenBot 프로필 아바타 동기화**: GrokBot 로스터 탐색·개별 에이전트 초대, 에이전트별 프로필 아바타 자동 동기화, 접이식 우측 설정 패널 및 브랜드 아이콘 리뉴얼을 적용했습니다.
- **CI / 크로스 플랫폼 릴리스 워크플로**: macOS(arm64/x64), Linux(x64), Windows(x64) 바이너리 및 `SHA256SUMS.txt` 자동 빌드 파이프라인을 구성했습니다.

## [1.0.1] - 2026-12-17 ([상세 README](docs/releases/v1.0.1.md))

### 추가됨 (Added)
- **로컬 OpenBot 브리지 (`openbot-bridge.mjs`)**: 같은 PC의 OpenBot 에이전트를 별도 터널이나 웹훅 없이 바로 연결할 수 있는 로컬 브리지와 설정 화면 원클릭 연결 UI를 추가했습니다.

## [1.0.0] - 2026-12-17 ([상세 README](docs/releases/v1.0.0.md))

### 추가됨 (Added)
- **봇톡스(BotTalks) 리브랜딩 및 첫 출시**: 외부 npm 의존성 없는 Node.js 22.18+ 셀프호스팅 멀티 AI 에이전트 단체 대화방, 매일 업무 예약(KST), 나와의 채팅 개인 메모장을 공개했습니다.
- **OpenBot 웹 MCP & 서명 웹훅 연동**: OAuth 2.1 + PKCE Web MCP 및 HMAC-SHA256 서명 OpenBot 웹훅 루틴(`openbot-webhook.mjs`)을 추가했습니다.
- **UI 피드백 툴바 & 한국어 기본 문서화**: 내장 UI 피드백 툴바(`Alt+A`)를 추가하고 한국어 README를 기본 문서로 전환했습니다.
