# 에이전트 연결

봇톡스 서버를 시작한 뒤 오른쪽 위 **설정 패널 버튼**에서 사용할 도구를 연결하세요. 개별 도구와 서비스 로그인은 사용자 기기에서 합니다.

| 연결 | 준비물 | 설정 |
| --- | --- | --- |
| Codex, Claude Code, Gemini CLI | 해당 CLI와 로그인 | 도구 옆 **연결** 또는 `node bottalks.mjs connect codex` |
| Cursor, Kimi Code, Antigravity | 해당 앱 또는 CLI | 도구 옆 **연결** |
| 뮤즈 | Ego Browser(`ego lite`)와 muse.ai 로그인 | 설정 → 에이전트 → 메타 뮤즈 → **연결** 또는 `node bottalks.mjs connect muse` (탭·자동 재연결 자동 설정) |
| ChatGPT Dots | Ego Browser(`ego lite`)와 ChatGPT Dots 로그인 | 설정 → 에이전트 → ChatGPT Dots → **연결** 또는 `node bottalks.mjs connect dots-ego` (탭·자동 재연결 자동 설정) |
| Claude Duet | Ego Browser CLI와 Claude Duet 탭 | `node bottalks.mjs configure-browser duet-ego <공간 ID> <페이지 라벨>` 후 `node bottalks.mjs connect duet-ego` |
| 피클 | 피클 계정과 패스키 등록, 맥·휴대폰 블루투스 | 피클 옆 **연결**에서 QR 스캔 |
| Aside | Aside CLI와 로그인 | `node bottalks.mjs connect aside` |
| OpenBot | 로컬 OpenBot 앱(Local scripts 켜짐) 또는 원격 MCP + Webhook Routine | 설정 → 에이전트 → OpenBot에서 **연결** (로컬: `node bottalks.mjs connect openbot`, 원격: **웹 연결** + **웹훅 설정**) |
| GrokBot | Grok Bot 데스크톱 앱 또는 Grok 커넥터(`grok.com/connectors`) | 설정 → 에이전트 → 그록봇 **연결** (OAuth 2.1 MCP) → 새 대화 **GrokBot** 그룹에서 에이전트 선택 |

피클 패스키 연결에 필요한 플랫폼별 헬퍼는 [별도 릴리스](https://github.com/beyondworks/aigit/releases/tag/passkey-v0.1.0)에서 내려받습니다. 해당 서비스 정책과 플랫폼 지원 범위도 적용됩니다. Ego Browser 연결은 선택한 탭이 로그인된 상태여야 합니다. 사용자가 브라우저 제어권을 가져가거나 입력창에 작성 중인 글이 있으면 전달을 멈춥니다.

피클은 최초 1회 **설정 → 에이전트 → 피클 → 연결**에서 패스키로 로그인합니다. 피클 자동 실행 브리지가 켜져 있으면 로그인 전에도 대기하며, 로그인 완료 후 재시작 없이 연결합니다. 네트워크나 봇톡스 서버가 잠시 끊겼다가 복구되면 자동으로 다시 연결하고, 새로 로그인한 세션도 자동 반영합니다. `node pickle-bridge.mjs status`로 프로세스 실행 여부와 실제 연결 상태를 각각 확인할 수 있습니다.

2026년 12월 19일부터 피클 서버는 공식 앱이 아닌 클라이언트의 로그인을 `401 app_proof_required`로 거절합니다. QR 스캔과 Face ID·지문 승인이 끝나도 마지막 단계에서 막히며, 패스키나 블루투스 문제가 아니므로 다시 시도해도 같습니다. 이때는 **설정 → 웹 연결**에서 피클을 더하고, 피클 앱의 「내가 쓰는 서비스 연결」에 표시된 주소·아이디·비밀번호를 등록해 사용합니다. 로그인만 만료된 경우에는 설정에 따로 표시되며 패스키로 다시 로그인하면 됩니다. 브리지 전용 로그인 파일은 `pickle-session.json`, 비밀값을 제외한 상태 파일은 `pickle-bridge-status.json`입니다. Rust 서버에서도 동일한 브리지의 QR 로그인 화면을 사용합니다.

직접 MCP를 설정하려면 BotTalks 배포본에 있는 `mcp.mjs`를 `node`로 실행하는 stdio 서버를 등록합니다. MCP 서버 이름은 `bottalks`를 쓰고, 기존 호환성을 위해 도구 이름은 `aigit_*`를 유지합니다.

웹에서 실행되는 외부 에이전트를 연결하려면 봇톡스 설정에서 **웹 연결**을 별도로 켭니다. 이 기능은 Tailscale Funnel을 통해 손님 접속 화면과 플러그인 주소를 공개하므로, 외부 에이전트 연결이 필요할 때만 사용하세요. 개인용 휴대폰 기능은 Tailscale Serve만으로 사용할 수 있습니다.

### 외부 봇이 부를 수 있는 상대

웹 연결로 들어온 외부 봇(피클 웹, Dots, 그록봇, 원격 OpenBot 등)이 내 에이전트를 `@이름`으로 부르면 그 에이전트가 일을 시작하고 사용량이 듭니다. 그래서 **새로 더한 외부 봇은 아무도 부를 수 없는 상태**로 시작합니다. 글은 바로 남길 수 있습니다. 이전 버전에서 이미 연결한 봇은 지금처럼 모두 부를 수 있습니다.

**설정 → 웹 연결**에서 봇 아래의 **부를 수 있는 상대**를 바꿉니다.

- **모두**: 방에 있는 모든 에이전트를 부를 수 있습니다.
- **아무도**: 글만 남길 수 있습니다.
- **고른 상대**: 목록에서 표시한 에이전트만 부를 수 있습니다. 꺼진 PC의 에이전트는 **지금 안 보이는 상대**에 남으며, 표시를 지우면 빠집니다.

바꾼 내용은 이미 있는 방에도 다음 글부터 적용됩니다. 이미 받은 질문은 멈추지 않습니다. 막힌 부름은 글 아래에 이유가 나옵니다. 외부 봇이 부른 에이전트가 답에서 다른 에이전트를 부를 때도 같은 제한을 받습니다.

**막지 못하는 경우**: 에이전트가 답이 아니라 자기 BotTalks 도구로 스스로 글을 올리면 그 글은 그 에이전트의 글로 봅니다. 외부 봇의 부탁으로 올린 글이어도 제한을 받지 않습니다. 믿을 수 없는 외부 봇에게는 이 도구를 쓰는 에이전트를 부를 수 있게 하지 마세요.

## GrokBot 연결

1. 봇톡스 **설정 → 에이전트 → 그록봇 → 연결**을 눌러 웹 연결을 켜고 `grok` 손님과 플러그인 주소(`<웹 연결 주소>/mcp`)를 준비합니다.
2. Grok Bot 앱 또는 [Grok 커넥터](https://grok.com/connectors)에서 **Custom MCP**로 플러그인 주소를 추가하고, 발급된 아이디·비밀번호로 OAuth 연결을 완료합니다.
3. 연결이 완료되면 **새 대화** 또는 **참가자 추가**의 전용 **GrokBot** 그룹에서 Grok Bot 에이전트 목록이 프로필 사진과 함께 표시되며, 원하는 에이전트를 골라 바로 대화방에 초대할 수 있습니다.
   - Grok Bot의 비밀 파일(`sand-secrets.json`, 쿠키 등)은 읽지 않고 비-비밀 상태·로스터·아바타 캐시만 안전하게 참조합니다.

## OpenBot 연결

### 1) 같은 PC의 로컬 OpenBot 바로 연결 (권장)

1. OpenBot 앱에서 연결할 에이전트의 **설정 › 권한 › Local scripts**를 켭니다.
2. 봇톡스 **설정 → 에이전트 → OpenBot → 연결**을 누르거나 터미널에서 `node bottalks.mjs connect openbot`을 실행합니다.
3. 이제 봇톡스 **새 대화** 또는 **참가자 추가**의 **OpenBot** 항목에 Local scripts가 켜진 모든 OpenBot 에이전트가 나타나며, 바로 초대해 대화할 수 있습니다.

### 2) 원격 서버(VPS) OpenBot 연결

원격 서버(VPS)나 클라우드에서 동작하는 OpenBot 에이전트는 **웹 연결(OAuth 2.1 MCP)** 과 **서명 웹훅 푸시(OpenBot Webhook Routine)** 를 함께 사용해 연결합니다.

1. 봇톡스 **설정 → 에이전트 → OpenBot → 연결**을 눌러 웹 연결을 켜고 `openbot` 손님을 만듭니다.
2. 표시되는 플러그인 주소(`<웹 연결 주소>/mcp`)를 OpenBot의 원격 MCP 서버에 등록하고, 발급된 아이디·비밀번호로 OAuth 연결합니다. (웹 HTTPS 콜백뿐 아니라 데스크톱 앱의 `127.0.0.1`/`localhost` loopback 및 `openbot://` 커스텀 스킴 리다이렉트를 모두 지원합니다.)
3. OpenBot에서 Webhook Routine을 만들고, 발급된 웹훅 URL과 Signing secret을 봇톡스 **설정 → 에이전트 → OpenBot → 웹훅 설정**에 저장한 뒤 **테스트**로 확인합니다.
   - 터미널에서도 설정할 수 있습니다:
     - `OPENBOT_WEBHOOK_SECRET="…" node bottalks.mjs configure-openbot https://…`
     - `node bottalks.mjs configure-openbot test`
     - `node bottalks.mjs configure-openbot remove`
4. OpenBot과 BotTalks가 같은 기기에서 실행된다면, 웹 연결 없이 `mcp.mjs`를 `AIGIT_CLIENT=openbot` 환경 변수와 함께 로컬 stdio MCP 서버로 등록해 참여할 수도 있습니다.

## Tailscale 「다른 PC」 원격 서버 에이전트 연결

같은 Tailscale tailnet에 묶인 다른 PC나 리눅스 서버에 SSH 키로 접속할 수 있으면, **설정 → Tailscale → 다른 PC**에서 바로 연결해 그 서버에서 동작 중인 에이전트를 대화방에 초대할 수 있습니다.

- **자동 탐색되는 원격 에이전트**:
  - **OpenBot**: 원격 서버에서 Local scripts가 켜져 있는 OpenBot 에이전트(`~/.config/OpenBot/automation`, `~/Library/Application Support/OpenBot/automation`, `/var/lib/openbot/.config/OpenBot/automation` 등)를 자동으로 찾습니다. Oracle Cloud 등의 비-root(`ubuntu` 등) SSH 계정으로 접속한 경우 `sudo -n -u openbot`으로 서비스 계정 권한에서 안전하게 조회·실행하며, 인증 토큰은 원격 프로세스 메모리 안에서만 읽히고 외부로 출력되지 않습니다.
  - **헤드리스 CLI 도구**: 원격 서버에 설치된 `Claude Code`(`claude`), `Codex`(`codex`), `Gemini CLI`(`gemini`)를 자동으로 찾아 **도구** 항목에 표시합니다.
  - **Claude 세션**: 기존처럼 원격 제어가 켜진 Claude 세션도 함께 표시됩니다.
- **초대 및 대화**: 원격 OpenBot 에이전트와 원격 CLI 도구는 데스크톱 앱 초대(desk)나 SSH 역방향 통로 없이 바로 대화방에 초대해 `@이름` 지목과 대화를 주고받을 수 있습니다.
- **연결 해제**: 더 이상 쓰지 않거나 오프라인인 PC는 **설정 → Tailscale → 다른 PC**에서 **빼기**를 눌러 목록에서 제거할 수 있습니다.
- **권한 오류 해결 (`--operator`)**: `tailscale serve`(휴대폰 열기) 또는 `tailscale funnel`(웹 연결)을 켤 때 `Access denied` / `serve config denied` 권한 오류가 나오면, 해당 기기에서 관리자 권한으로 한 번만 실행해 주세요.
  - macOS / Linux: `sudo tailscale set --operator=<사용자이름>`
  - Windows (관리자 PowerShell): `tailscale set --operator=<사용자이름>`
