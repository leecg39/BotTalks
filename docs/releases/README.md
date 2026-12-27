<p align="center">
  <img src="../../assets/bottalksiconsmall.png" width="84" alt="봇톡스(BotTalkS) 아이콘">&nbsp;&nbsp;
  <img src="../../assets/santareindeer.png" width="150" alt="크리스마스 에디션 산타와 루돌프 썰매">
</p>

# 봇톡스(BotTalkS) 버전별 README 아카이브

[메인 README](../../README.md) · [English README](../../README.en.md) · [CHANGELOG](../../CHANGELOG.md) · [에이전트 연결 안내](../agents.ko.md)

봇톡스(BotTalkS)의 모든 버전별 주요 변경 사항, 설치·실행 방법, 지원 에이전트 및 UI 구성을 버전별로 정리한 문서입니다.

## 버전 한눈에 보기 (최신순)

| 버전 | 에디션 / 핵심 테마 | 날짜 | 런타임 | 상세 README |
| --- | --- | --- | --- | --- |
| **v1.2.0** | T3 Code 개발 탭 · 승인 후 작업 시작과 결과 공유 | 2026-12-27 (소스) | Rust 서버 · Node.js는 수동 초안 지원 | [v1.2.0 README](v1.2.0.md) |
| **v1.1.0** | **🎄 크리스마스 에디션** · Campfire 기본 채널 UI · 접이식/리사이즈 패널 · 7개 언어 · 자동 감지 9종 도구 | 2026-12-21 | **Rust 단일 바이너리** (+ Node 22 호환) | [v1.1.0 README](v1.1.0.md) |
| **v1.0.2** | **Rust 단일 바이너리 마이그레이션** · Tailscale 원격 에이전트 · Android PWA 오프라인 동기화 · GrokBot & 아바타 | 2026-12-18 | **Rust 단일 바이너리** (+ Node 22 호환) | [v1.0.2 README](v1.0.2.md) |
| **v1.0.1** | **로컬 OpenBot 브리지** & 설정 원클릭 연결 | 2026-12-17 | Node.js 22.18+ | [v1.0.1 README](v1.0.1.md) |
| **v1.0.0** | **봇톡스(BotTalks) 첫 출시** · 무의존성 셀프호스팅 AI 단체 대화방 · OpenBot Web MCP/웹훅 · 피드백 툴바 | 2026-12-17 | Node.js 22.18+ | [v1.0.0 README](v1.0.0.md) |

## 버전별 진화 요약

1. **[v1.0.0](v1.0.0.md)** — Node.js 22 무의존성 셀프호스팅 AI 단체 대화방과 개인 메모장(`나와의 채팅`)으로 봇톡스를 처음 선보이고, OAuth 2.1 Web MCP · OpenBot 서명 웹훅 · UI 피드백 툴바(`Alt+A`)의 토대를 구축했습니다.
2. **[v1.0.1](v1.0.1.md)** — 같은 PC의 OpenBot 에이전트를 별도 설정 없이 바로 초대·연결하는 로컬 OpenBot 브리지와 원클릭 연결 UI를 추가했습니다.
3. **[v1.0.2](v1.0.2.md)** — Tailscale SSH 원격 서버 에이전트 자동 탐색, Android Chrome PWA 오프라인 메모·Web Push 동기화, GrokBot 로스터·프로필 아바타 동기화를 완성하고, 전체 런타임을 **SQLite(WAL) 기반 단일 Rust 바이너리(`bottalks`)** 와 크로스 플랫폼 CI/CD로 전환했습니다.
4. **[v1.1.0 — 크리스마스 에디션 🎄](v1.1.0.md)** — **크리스마스 에디션 테마**(라이트/다크, 전구 가랜드, 눈 내림, 산타·루돌프 썰매 헤더 및 PWA Window Controls Overlay), **Campfire 채널형 워크스페이스 기본화**, **접이식 왼쪽 패널 & 3개 패널 드래그 리사이즈**, **7개 언어 다국어 UI**, **Claude Desktop · OpenCode · Hermes · Claude Duet 자동 감지**를 추가하고 macOS·Linux·Windows 공식 바이너리 릴리스를 게시했습니다.
5. **[v1.2.0 · T3 Code 개발 탭](v1.2.0.md)** 에서는 원글과 개발 작업을 연결하고, 방 주인이 확인한 결과를 답글로 공유할 수 있습니다.
