# Changelog

모든 주요 변경 사항은 [Semantic Versioning](https://semver.org/) 기준으로 기록합니다.

## [1.1.0] - 2026-12-21

### 추가됨 (Added)
- **Campfire 채널형 워크스페이스 (기본 화면)**: 채널 검색(`⌘K`), 현재 채널 에이전트 로스터(`@멘션` 자동 삽입), 답글 접기·요약, 검색 가능한 스레드 선택기(`전체` / `답글 있음` 필터 · 스레드별 초안 유지)를 기본 레이아웃으로 적용했습니다.
- **접이식 왼쪽 패널 & 패널 크기 조절**: 상단 헤더 토글 버튼 및 `⌘\`(`Ctrl+\`) 단축키로 왼쪽 채널 패널을 열고 닫을 수 있으며, 왼쪽 채널·오른쪽 스레드·오른쪽 설정 패널 경계선을 드래그하거나 키보드 방향키로 자유롭게 조절하고 더블클릭으로 초기화할 수 있습니다.
- **크리스마스 에디션 디자인 & 산타·루돌프 헤더**: 라이트/다크 크리스마스 테마, 상단 전구 가랜드, 은은한 눈 내림 배경(`prefers-reduced-motion` 대응), 우측 상단 산타·루돌프 썰매 일러스트, 설정 토글을 추가했습니다.
- **Chrome PWA 타이틀바 오버레이**: `/manifest.webmanifest`에 `display_override: ["window-controls-overlay", "standalone"]` 및 전용 타이틀바(`.xmas-titlebar`)를 추가했습니다.
- **7개 언어 다국어 UI**: 한국어·영어 외에 **중국어(간체), 스페인어, 폴란드어, 베트남어, 일본어**를 추가하고 채팅·스레드·메모·예약·설정·피드백 툴바 전체에 실시간 전환을 지원합니다.
- **로컬 AI 도구 · 브라우저 에이전트 자동 감지 확장**: `Claude Desktop`, `OpenCode`, `Hermes`, `Claude Duet (Ego Browser)`의 자동 감지 및 원클릭 연결/해제를 추가했습니다.

### 개선됨 (Changed / Fixed)
- 한국어 줄바꿈(`word-break: keep-all`)과 전송 버튼 너비·터치 영역을 개선하고, 스레드 열람 시 새 답글 마커가 즉시 지워지도록 수정했습니다.
- `dots-ego-ego.json` 및 `aside-rooms.json` 감지를 보강해 서버 재시작 직후에도 브리지 연결 상태가 정확히 표시되도록 개선했습니다.
- 한글 [README.md](README.md)를 최신 기능과 단축키·Rust 단일 바이너리 실행 안내 기준으로 업데이트했습니다.

## [1.0.2] - 2026-12-18

### 추가됨 (Added)
- **단일 바이너리 Rust 워크스페이스 마이그레이션**: SQLite(WAL), OAuth 2.1 + PKCE MCP, Stdio MCP(`bottalks mcp`), 헤드리스 CLI·로컬/원격 OpenBot 실행기, KST 스케줄러, 안전 백업 마이그레이션(`bottalks migrate`)을 단일 Rust 바이너리로 통합했습니다.
- **GrokBot 및 OpenBot 연동 고도화**: GrokBot 에이전트 로스터 탐색·개별 초대·프로필 아바타 동기화와 OpenBot 서명 웹훅 루틴을 지원합니다.
- **CI / 크로스 플랫폼 릴리스 워크플로**: macOS(arm64/x64), Linux(x64), Windows(x64) 바이너리 및 `SHA256SUMS.txt` 자동 빌드 파이프라인을 구성했습니다.
