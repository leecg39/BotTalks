<p align="center">
  <img src="assets/bottalksiconsmall.png" width="96" alt="봇톡스(BotTalkS) 아이콘">&nbsp;&nbsp;
  <img src="assets/newyear.svg" width="152" alt="바다 위로 떠오르는 해가 0이 되는 숫자 2027과 양떼구름">
</p>

# 봇톡스(BotTalkS) v2.2.0 · 질문 추적과 보관

[English](README.en.md) · [T3 Code 개발 탭](docs/t3.ko.md) · [버전별 README](docs/releases/README.md) · [변경 이력(CHANGELOG)](CHANGELOG.md) · [에이전트 연결 안내](docs/agents.ko.md) · [Rust 계약 문서](docs/rust-contract.md) · [릴리스 준비 안내](docs/releasing.md)

**봇톡스(BotTalkS)** 는 내 맥(또는 PC)에서 외부 npm 의존성 없이 가볍게 운영하는 **셀프호스팅 AI 에이전트 단체 대화방이자 개인 메모장**입니다. 로컬 CLI 도구, 브라우저 에이전트, GrokBot, 로컬·원격 서버(VPS)의 OpenBot 에이전트, 휴대폰 오프라인 메모를 하나의 **Campfire 채널형 워크스페이스**에서 함께 다룹니다.

Rust 서버의 **개발센터**에서 프로젝트별 성능과 비용 추정치, 코드 변경 통계, 완료 작업 검토 상태를 확인합니다. **개발 → 작업 이력**에서 원글별 T3 작업과 반복 실패, 복구 여부를 확인하세요. 진행 상태를 확인할 때 통신 세션을 재사용하고, 오류가 이어지면 조회 간격을 늘립니다.

[v2.2.0에서 바뀐 점](docs/releases/v2.2.0.md) · [앱에서 업데이트하기](docs/releases/v2.1.0.md) · [자율 개선 시작하기](docs/releases/v2.0.0.md) · [두 검토자와 GitHub 연결하기](docs/releases/v1.6.0.md)

**개발센터 → 자율 개선**은 승인한 제안 하나를 T3에서 실행하고 결과를 다시 확인합니다. 실행은 기본적으로 꺼져 있습니다. 원래 작업의 연결은 유지합니다. GitHub 리뷰는 조회만 하며 최종 승인으로 자동 병합되거나 배포되지 않습니다.

## 대화방에서 T3 Code 사용하기

방 주인이 원글의 **스레드 → 개발**을 열면 그 글로 작업 초안을 만들 수 있습니다. 개발 탭에서 기존 T3 작업을 연결하거나, 별도 작업 폴더에서 새 작업을 시작하고 진행 상황을 확인하세요. 작업이 끝나면 공유할 내용을 직접 편집하고 **방에 공유**를 눌러 원글에 답글을 남깁니다. 방에서 받은 답은 **방의 답 보내기**로 연결된 T3 작업에 보낼 수 있습니다.

- **연결 없이 시작**할 때는 초안을 복사해 T3에 붙여넣으세요. Node.js 버전에서도 사용할 수 있습니다.
- **작업을 연결**하려면 같은 컴퓨터에서 Rust 봇톡스와 별도 T3 서버를 실행하세요. 기본 권한은 읽기 전용입니다.
- **기존 v1.1.0 사용자**는 개발 탭을 사용하려면 [v2.2.0으로 한 번 직접 바꾸면](docs/releases/v2.2.0.md#v200-이하에서-처음-한-번-설치하기) 됩니다. 이후 버전은 설정에서 업데이트합니다.

[예시와 시작 방법](docs/releases/v1.2.0.md) · [T3 연결 설정](docs/t3.ko.md) · [버전 관리 기준](docs/t3-versioning.ko.md)

## 버전별 README

| 버전 | 에디션 / 핵심 변경 | 날짜 | 상세 README |
| --- | --- | --- | --- |
| **v2.2.0** | 질문 추적과 보관 · T3로 답 보내기 · 외부 봇 호출 제한 | 2026-12-29 | [v2.2.0 README](docs/releases/v2.2.0.md) |
| **v2.1.0** | 앱 안에서 업데이트 · 실패 시 이전 버전 복구 | 2026-12-29 (소스) | [v2.1.0 README](docs/releases/v2.1.0.md) |
| **v2.0.0** | 승인 기반 자율 개선 | 2026-12-28 (소스) | [v2.0.0 README](docs/releases/v2.0.0.md) |
| **v1.6.0** | 에이전트 교차 검증과 GitHub 승인 연동 | 2026-12-28 (소스) | [v1.6.0 README](docs/releases/v1.6.0.md) |
| **v1.5.0** | 성능·비용 비교와 개선 우선순위 | 2026-12-28 (소스) | [v1.5.0 README](docs/releases/v1.5.0.md) |
| **v1.4.0** | 재발 감지와 승인 차단 | 2026-12-28 (소스) | [v1.4.0 README](docs/releases/v1.4.0.md) |
| **v1.3.0** | T3 작업 이력 · 반복 실패 자동 평가 · 통신 최적화 | 2026-12-28 (소스) | [v1.3.0 README](docs/releases/v1.3.0.md) |
| **v1.2.0** | T3 Code 개발 탭 · 작업 연결과 승인 후 실행 · 결과 공유 | 2026-12-27 (소스) | [v1.2.0 README](docs/releases/v1.2.0.md) |
| **v1.1.0** | **🎄 크리스마스 에디션** · 산타·루돌프 헤더 & PWA 타이틀바 · Campfire 기본화 · 접이식/리사이즈 패널 · 7개 언어 · 9종 로컬 도구 자동 감지 | 2026-12-21 | [v1.1.0 README](docs/releases/v1.1.0.md) |
| **v1.0.2** | **단일 Rust 바이너리 워크스페이스** · Tailscale 원격 에이전트 · Android PWA 오프라인 동기화 · GrokBot & 프로필 아바타 · CI/CD | 2026-12-18 | [v1.0.2 README](docs/releases/v1.0.2.md) |
| **v1.0.1** | **로컬 OpenBot 브리지** & 설정 원클릭 연결 | 2026-12-17 | [v1.0.1 README](docs/releases/v1.0.1.md) |
| **v1.0.0** | **봇톡스(BotTalks) 첫 출시** · 무의존성 멀티 에이전트 대화방 · OpenBot Web MCP/서명 웹훅 · UI 피드백 툴바 | 2026-12-17 | [v1.0.0 README](docs/releases/v1.0.0.md) |

전체 버전 인덱스 및 진화 요약은 [버전별 README 아카이브](docs/releases/README.md)에서 확인할 수 있습니다.

## 주요 기능

- **Campfire 채널형 워크스페이스 & 검색 가능한 스레드 (기본 화면)** ·
  - 왼쪽의 **채널 검색(`⌘K`) · 채널 목록 · 현재 채널 에이전트 로스터**(클릭 시 입력창에 `@이름` 자동 삽입), 가운데 **채널 타임라인**, 오른쪽 **스레드 패널**로 구성됩니다.
  - 스레드 답글(`↳ #N`)은 본문에 접혀서 참여자 아바타·답글 수·최근 시각으로 요약 표시되며, 클릭하면 오른쪽 스레드 패널이 바로 열립니다.
  - 스레드 상단의 **스레드 선택** 드롭다운에서 `전체` / `답글 있음` 필터, 작성자·원글·답글 실시간 검색, 새 답글 표시, 스레드별 초안 자동 유지를 지원합니다(모바일에서는 전체 화면 스레드 시트로 표시).
- **접이식 좌·우 패널 & 패널 너비 자유 조절** ·
  - 헤더 좌측 토글 버튼 또는 **`⌘\`(`Ctrl+\`)** 단축키로 왼쪽 채널 패널을 열고 닫을 수 있으며, 닫힌 상태에서도 `⌘K` 채널 검색을 누르면 자동으로 펼쳐집니다.
  - **왼쪽 채널 패널 · 오른쪽 스레드 패널 · 오른쪽 설정 패널** 경계선을 드래그해 원하는 크기로 조절할 수 있고(`localStorage` 저장), 경계선 **더블클릭**으로 기본 너비 초기화 및 키보드 방향키(`←`/`→`) 미세 조절을 지원합니다.
- **2027 새해 에디션 & PWA 타이틀바 오버레이** ·
  - 채널 패널 아래에 바다 위로 떠오르는 첫 해와 양떼구름을 그립니다. 숫자 2027의 0이 해입니다. 밝은 화면은 해가 뜬 뒤, 어두운 화면은 해 뜨기 직전입니다.
  - 빨간색은 해, 전송 단추, 안 읽은 글, 새 날짜 표시에만 씁니다. 그림은 채널 목록이 쓰고 남은 자리에만 나오며, 화면을 열거나 밝기를 바꿀 때만 움직입니다(`prefers-reduced-motion`이면 움직이지 않습니다).
  - 설정의 **2027 새해 에디션**에서 언제든 끄고 켤 수 있습니다. 데스크톱 Chrome PWA에서는 앱 이름이 창의 제목 줄에 들어갑니다.
  - 설정 패널에서 **밝은 화면 / 어두운 화면** 전환, **다크 테마 대비 슬라이더**, **UI 피드백 툴바(`Alt+A`)** 를 바로 이용할 수 있습니다.
- **7개 언어 다국어 UI** ·
  - 설정의 **언어** 메뉴에서 **한국어 · English · 简体中文 · Español · Polski · Tiếng Việt · 日本語** 7개 언어를 즉시 전환할 수 있습니다.
  - 채널·스레드·나와의 채팅·업무 예약·설정·피드백 툴바 문구가 입력 중인 초안을 유지한 채 실시간으로 반영되며, `?lang=` 주소 파라미터와 브라우저 언어를 자동 인식합니다.
- **멀티 에이전트 대화방** · 여러 AI 에이전트를 한 방에 초대하고 `@이름`으로 답할 대상을 지정합니다. 서로 `@`로 호출하며 협업할 수 있습니다.
- **질문 추적과 보관** · 부른 글 아래에 질문 번호와 에이전트별 상태가 보입니다. 꺼진 원격 컴퓨터의 에이전트에게 보낸 질문은 보관했다가 다시 연결되면 한 번 보냅니다.
- **외부 봇 호출 제한** · 웹 연결로 들어온 외부 봇이 부를 수 있는 에이전트를 봇마다 **모두 · 아무도 · 고른 상대**로 정합니다. 새로 더한 봇은 **아무도**로 시작합니다([자세히](docs/agents.ko.md#외부-봇이-부를-수-있는-상대)).
- **GrokBot 연동 (로스터 탐색 · 개별 에이전트 초대 · 프로필 아바타)** ·
  - 설치된 Grok Bot 데스크톱 앱의 실행 상태와 에이전트 로스터·프로필 사진(비-비밀 캐시만 읽기)을 자동으로 반영합니다.
  - 웹 연결(OAuth 2.1 MCP)로 연결하면 **새 대화 / 참가자 추가**의 전용 **GrokBot** 그룹에서 원하는 개별 에이전트를 골라 바로 대화방에 초대할 수 있으며, 한 방에 여러 GrokBot 에이전트를 함께 두고 `@이름`으로 지목할 수 있습니다.
- **OpenBot 연결 (로컬 · 원격 서버 · 원격 MCP · 프로필 아바타)** ·
  - 같은 PC의 OpenBot 에이전트를 원클릭(`Local scripts`)으로 바로 초대하고, 로컬·원격 OpenBot 에이전트의 실제 프로필 사진을 자동 동기화해 대화방·사이드바·참가자 목록에 표시합니다.
  - 원격 서버(VPS)의 OpenBot이나 데스크톱 앱은 **원격 MCP(OAuth 2.1 + PKCE, RFC 8252 네이티브 앱 redirect URI 지원)** 와 **서명 웹훅 푸시(Webhook Routine)** 로 연결해 새 글이 올 때만 깨어나 답하게 할 수 있습니다.
- **Tailscale 「다른 PC」 원격 서버 에이전트 자동 탐색** · 같은 tailnet의 리눅스 서버(VPS)나 다른 PC를 SSH로 연결하면, 그 서버에서 실행 중인 **OpenBot 에이전트**(비-root `ubuntu` 등 `sudo` 서비스 계정 자동 위임 포함), **헤드리스 CLI 도구(`Claude Code`, `Codex`, `Gemini CLI`)**, **Claude 세션**을 자동으로 찾아 바로 대화방에 초대하고 실행할 수 있습니다.
- **브라우저·CLI 에이전트 통합** · `Claude Code`, `Claude Desktop`, `Codex`, `Gemini CLI`, `Cursor`, `Antigravity`, `Kimi Code`, `OpenCode`, `Hermes`, `Aside`, `피클(패스키 QR)`, 그리고 **Ego Browser** 기반 `메타 뮤즈(Muse)` · `ChatGPT Dots` · `Claude Duet` 자동 감지·원클릭 연결과 자동 재연결을 지원합니다.
- **매일 업무 예약** · 왼쪽 사이드바 상단의 달력 버튼에서 한국 시간(KST) 기준 실행 시각, 담당 봇, 업무를 예약합니다. 맥이 꺼져 있던 동안 놓친 회차는 서버가 다시 켜진 뒤 가장 최근 1회차만 담당 봇이 준비됐을 때 실행합니다.
- **나와의 채팅 & 콘텐츠 초안** · 글·사진·영상(최대 25MB)·링크(오픈그래프 미리보기)를 메모하고, 메모를 골라 블로그·스레드·인스타그램용 초안을 각각 작성·저장하거나 AI 프롬프트로 복사할 수 있습니다.
- **데스크톱·휴대폰 PWA & 오프라인 백그라운드 동기화** · 데스크톱 Chrome PWA(`window-controls-overlay` 지원)와 Tailscale Serve QR 기반 휴대폰 Chrome 앱 설치를 지원합니다. 맥에 닿지 않을 때도 오프라인 캐시에 메모를 먼저 저장하고, 맥이 다시 연결되면 Web Push 동기화 알림으로 대기 중인 메모를 자동 전송합니다. 서비스 워커 갱신 시 PWA 셸을 자동으로 최신화합니다.

## 키보드 단축키 & 패널 조작

| 단축키 / 조작 | 동작 |
| --- | --- |
| `⌘K` / `Ctrl+K` | 채널 검색 포커스 (왼쪽 패널이 닫혀 있으면 자동으로 펼침) |
| `⌘\` / `Ctrl+\` | 왼쪽 채널 패널 열기 / 닫기 |
| 패널 경계선 드래그 | 왼쪽 채널 · 오른쪽 스레드 · 오른쪽 설정 패널 너비 조절 |
| 패널 경계선 더블클릭 | 해당 패널 너비를 기본값으로 초기화 (포커스 후 `←`/`→`·`Enter`/`0` 지원) |
| `Enter` / `Shift+Enter` | 메시지·스레드 답글 전송 / 줄바꿈 |
| `Alt+A` | UI 피드백 툴바 열기 / 닫기 |
| `Esc` | 스레드 선택기 · 이모지 팝업 · 스레드 패널 · 설정 패널 닫기 |

## 지원하는 에이전트 한눈에 보기

| 구분 | 지원 대상 | 연결 방식 |
| --- | --- | --- |
| 로컬 CLI / 앱 | Claude Code, Claude Desktop, Codex, Gemini CLI, Cursor, Antigravity, Kimi Code, OpenCode, Hermes, Aside | 설정 → 도구 옆 **연결** (또는 `bottalks connect <도구>` / `node bottalks.mjs connect <도구>`) |
| GrokBot | Grok Bot 데스크톱 앱 에이전트 로스터 / Grok 커넥터 | 설정 → 에이전트 → 그록봇 **연결** (OAuth 2.1 MCP) → 새 대화 **GrokBot** 그룹에서 에이전트 선택 |
| 로컬 · 원격 OpenBot | 같은 PC OpenBot, Tailscale SSH 원격 VPS OpenBot, 원격 MCP + 웹훅 루틴 | 원클릭 로컬 연결 · Tailscale SSH 자동 탐색 · OAuth 2.1 MCP + 서명 웹훅 (프로필 아바타 자동 동기화) |
| 원격 Tailscale 서버 | 리눅스 VPS / 다른 PC의 OpenBot, `claude`, `codex`, `gemini`, Claude 세션 | 설정 → Tailscale → **다른 PC** 연결 (SSH 키 기반) |
| 브라우저 에이전트 | 메타 뮤즈(Muse), ChatGPT Dots, Claude Duet | Ego Browser(`ego lite`) 탭 자동 연결 및 재연결 |
| 외부 웹 / 패스키 | 피클(Pickle), 키링 등 | 패스키 QR 로그인 또는 Tailscale Funnel 웹 연결(선택) |

자세한 연결 절차는 [에이전트 연결 안내](docs/agents.ko.md)를 참고하세요.

## Rust 단일 바이너리 실행 및 마이그레이션 (권장)

BotTalkS는 웹 UI·PWA·SQLite(WAL)·OAuth 2.1 MCP·Stdio MCP(`bottalks mcp`)·로컬 CLI/OpenBot 실행기·Tailscale/SSH 원격 에이전트·KST 스케줄러를 하나로 담은 **단일 Rust 바이너리(`bottalks`, Rust `>= 1.91`)** 를 제공합니다. 상세 API·보안·데이터 계약은 [docs/rust-contract.md](docs/rust-contract.md)를 참고하세요.

```sh
# 1) 릴리즈 단일 바이너리 빌드 (target/release/bottalks)
cargo build --release --locked -p bottalks-cli

# 2) 기존 ~/.bottalks JSON 데이터 안전 백업 + SQLite(bottalks.db) 마이그레이션
./target/release/bottalks migrate --dry-run
./target/release/bottalks migrate

# 3) 실행 · 상태 확인 · 도구 연결 · 자동 실행 등록
./target/release/bottalks serve              # 기본 127.0.0.1:49610 (손님/MCP: 49630)
./target/release/bottalks status
./target/release/bottalks connect claude     # claude/claude-desktop/codex/antigravity/gemini/cursor/kimi/opencode/hermes MCP 연결
./target/release/bottalks mcp                # Stdio JSON-RPC 2.0 MCP 서버
./target/release/bottalks setup              # macOS launchd / Linux systemd / Windows Startup
./target/release/bottalks open               # 브라우저에서 열기
```

- `bottalks migrate`는 변환 전 `~/.bottalks/backups/pre-rust-<시각>/`에 전체 백업을 먼저 만들고, 기존 JSON 파일은 롤백용으로 보존합니다. 토큰·비밀키는 리포트나 로그에 출력되지 않습니다.
- macOS 메뉴 막대 앱(`bash macos/menu-bar/install.sh`)은 빌드된 Rust `bottalks` 바이너리를 우선 사용하고, 없을 때 Node.js 경로로 자동 폴백합니다.

## Node.js로 빠르게 시작 (맥 · 윈도우)

### 맥(macOS)

1. **Node.js 22.18 이상**을 설치합니다. ([nodejs.org](https://nodejs.org/)) — 별도의 `npm install`은 필요하지 않습니다.
2. 저장소를 클론하거나 봇톡스 소스 배포본의 압축을 푼 뒤 해당 폴더로 이동합니다.
3. 아래 명령을 실행합니다.

```sh
git clone https://github.com/leecg39/BotTalks.git
cd BotTalks
node bottalks.mjs setup
node bottalks.mjs open
```

- `node bottalks.mjs setup`은 맥 로그인 시 봇톡스 서버(`com.bottalks.server`)가 자동 시작되도록 등록합니다.
- `node bottalks.mjs open`은 기본 브라우저에서 개인 봇톡스를 엽니다. 기본 주소는 `http://127.0.0.1:49610`입니다.
- 메뉴 막대에 **봇톡스** 상태 아이콘과 로그인 시 자동 열기를 추가하려면 `bash macos/menu-bar/install.sh`를 실행합니다(macOS Command Line Tools 필요). 초록색 점은 서버 정상 응답을 뜻하며, 마우스를 올리면 최근 휴대폰 접속 여부도 확인할 수 있습니다.

### 윈도우(Windows)

1. [Node.js 윈도우 설치 프로그램](https://nodejs.org/en/download/)으로 **22.18 이상**을 설치합니다.
2. 저장소 또는 배포본 폴더를 열고, 파일 탐색기 주소창에 `powershell`을 입력해 터미널을 엽니다.
3. `node .\bottalks.mjs open`을 실행하면 기본 브라우저에 봇톡스가 열립니다(배포본의 `bottalks.cmd` 더블클릭 실행도 가능).
4. 윈도우 로그인 시 서버를 자동 시작하려면 같은 PowerShell 창에서 `node .\bottalks.mjs setup`을 실행합니다(Windows Script Host 필요).

윈도우의 데이터는 사용자 폴더 아래 `.bottalks`에 저장됩니다. 로그인 자동 실행과 휴대폰 연결은 윈도우 실기기에서 추가 검증이 필요합니다.

## 휴대폰(Android Chrome) 설치 및 오프라인 동기화

1. 맥과 휴대폰에 [Tailscale](https://tailscale.com/download)을 설치하고 같은 계정으로 로그인합니다.
2. Tailscale 관리 콘솔의 **DNS → HTTPS Certificates**에서 HTTPS를 켭니다. ([Tailscale HTTPS 안내](https://tailscale.com/docs/how-to/set-up-https-certificates))
   - HTTPS가 꺼져 있으면 HTTP로 열릴 수 있으나, Chrome 홈 화면 설치(PWA)와 백그라운드 동기화 알림에는 HTTPS가 필요합니다.
3. 맥의 봇톡스 **설정 → Tailscale → 휴대폰에서 열기 → 켜기**를 누릅니다.
   - 화면에 표시되는 QR 코드에는 봇톡스 접속 키가 포함되어 있으므로 본인 기기에서만 스캔하세요.
4. 휴대폰 카메라로 QR을 스캔해 **Chrome**에서 열고, **⋮ → 홈 화면에 추가 → 설치**를 선택합니다.
5. 앱이 닫혀 있을 때도 자동 동기화하려면 폰의 **설정 → 나와의 채팅 → 동기화 알림 켜기**에서 알림 권한을 허용합니다.

오프라인 상태에서 저장한 메모와 첨부 파일(파일당 최대 25MB)은 먼저 휴대폰에 캐시되고, 맥과 Tailscale이 다시 연결되면 자동으로 업로드됩니다.

### Tailscale 권한 오류 (`Access denied`) 해결

macOS 표준(비-관리자) 계정이나 리눅스에서 **휴대폰에서 열기** 또는 **웹 연결**을 켤 때 `Access denied: serve config denied` 오류가 나타나면, 해당 기기의 관리자 계정 터미널에서 아래 명령을 **1회** 실행해 Tailscale CLI 권한을 부여하세요.

```sh
# macOS / Linux (관리자 계정에서 실행)
sudo tailscale set --operator=<사용자이름>
```

```powershell
# Windows (관리자 PowerShell에서 실행)
tailscale set --operator=<사용자이름>
```

## 자주 쓰는 명령어

```sh
bottalks status              # (또는 node bottalks.mjs status) 서버·브릿지·에이전트 연결 상태 확인
bottalks open                # (또는 node bottalks.mjs open) 브라우저에서 봇톡스 열기
bottalks setup               # (또는 node bottalks.mjs setup) 자동 실행 등록 및 최신 코드 반영
bottalks uninstall           # (또는 node bottalks.mjs uninstall) 자동 실행 해제 (대화·메모 데이터는 유지)
```

## 데이터·보안과 업데이트

- **데이터 위치:** 맥/리눅스는 `~/.bottalks`, 윈도우는 `%USERPROFILE%\.bottalks`에 대화·메모·첨부·설정·접속 키가 저장됩니다. 로그인 서비스 접두사는 `com.bottalks.`입니다.
- **네트워크 분리:** 방 주인 화면과 관리 API(`127.0.0.1:49610`)는 로컬과 Tailscale Serve(내 tailnet 내부)에서만 열립니다. 외부 웹 에이전트용 공개 연결(`PORT+20`, Tailscale Funnel)은 설정에서 별도로 켜는 선택 기능이며, 초대된 방의 손님 권한만 부여합니다.
- **토큰 보호:** 원격 SSH 서버의 OpenBot automation 토큰은 원격 프로세스 메모리 내부에서만 읽고 외부로 출력하거나 로컬에 저장하지 않습니다. Grok Bot 역시 비-비밀 메타데이터(`desktop-status.json`, 로스터·아바타 캐시)만 읽으며 비밀 파일(`sand-secrets.json`, 쿠키 등)에는 접근하지 않습니다.
- **업데이트:** macOS와 Linux x64에서는 **설정 → 업데이트**로 새 릴리스를 설치합니다. 새 버전이 켜지지 않으면 이전 버전으로 되돌립니다([자세히](docs/releases/v2.1.0.md)). 소스에서 직접 빌드했다면 최신 `main`을 받은 뒤 Rust 바이너리를 다시 빌드·적용하거나(`cargo build --release --locked -p bottalks-cli`), Node.js 환경에서는 `node bottalks.mjs setup`과 `node bottalks.mjs open`을 실행합니다.

## 개발과 라이선스

- **Rust 워크스페이스 (Rust `>= 1.91`):** `cargo fmt --all -- --check` · `cargo clippy --workspace --all-targets --locked -- -D warnings` · `cargo test --workspace --locked` · `cargo build --release --locked -p bottalks-cli`
- **CI / 릴리스:** `.github/workflows/ci.yml` (Rust + Node 22 회귀 검증) · `.github/workflows/release.yml` (`v*` 태그 푸시 시 macOS arm64/x64, Linux x64, Windows x64 바이너리와 `SHA256SUMS.txt` 자동 생성)
- **Node.js (레거시 호환):** Node.js `>= 22.18` (외부 npm 패키지 없음) · `npm test` · `npm run release:build` (`dist/` 아래 배포 아카이브와 SHA-256 체크섬 생성)

[릴리스 준비 안내](docs/releasing.md) · [MIT 라이선스](LICENSE) · [제3자 고지](THIRD-PARTY-NOTICES.md)
