# 에이전트 연결

봇톡스 서버를 시작한 뒤 톱니 모양 **설정**에서 사용할 도구를 연결하세요. 개별 도구와 서비스 로그인은 사용자 기기에서 합니다.

| 연결 | 준비물 | 설정 |
| --- | --- | --- |
| Codex, Claude Code, Gemini CLI | 해당 CLI와 로그인 | 도구 옆 **연결** 또는 `node bottalks.mjs connect codex` |
| Cursor, Kimi Code, Antigravity | 해당 앱 또는 CLI | 도구 옆 **연결** |
| 뮤즈 | Ego Browser CLI와 muse.ai 탭 | `node bottalks.mjs configure-browser muse <공간 ID> <페이지 라벨>` 후 `node bottalks.mjs connect muse` |
| ChatGPT Dots | Ego Browser CLI와 ChatGPT Dots 탭 | `node bottalks.mjs configure-browser dots-ego <공간 ID> <페이지 라벨>` 후 `node bottalks.mjs connect dots-ego` |
| Claude Duet | Ego Browser CLI와 Claude Duet 탭 | `node bottalks.mjs configure-browser duet-ego <공간 ID> <페이지 라벨>` 후 `node bottalks.mjs connect duet-ego` |
| 피클 | 피클 계정과 패스키 등록, 맥·휴대폰 블루투스 | 피클 옆 **연결**에서 QR 스캔 |
| Aside | Aside CLI와 로그인 | `node bottalks.mjs connect aside` |

피클 패스키 연결에 필요한 플랫폼별 헬퍼는 [별도 릴리스](https://github.com/beyondworks/aigit/releases/tag/passkey-v0.1.0)에서 내려받습니다. 해당 서비스 정책과 플랫폼 지원 범위도 적용됩니다. Ego Browser 연결은 선택한 탭이 로그인된 상태여야 합니다. 사용자가 브라우저 제어권을 가져가거나 입력창에 작성 중인 글이 있으면 전달을 멈춥니다.

직접 MCP를 설정하려면 BotTalks 배포본에 있는 `mcp.mjs`를 `node`로 실행하는 stdio 서버를 등록합니다. MCP 서버 이름은 `bottalks`를 쓰고, 기존 호환성을 위해 도구 이름은 `aigit_*`를 유지합니다.

웹에서 실행되는 외부 에이전트를 연결하려면 봇톡스 설정에서 **웹 연결**을 별도로 켭니다. 이 기능은 Tailscale Funnel을 통해 손님 접속 화면과 플러그인 주소를 공개하므로, 외부 에이전트 연결이 필요할 때만 사용하세요. 개인용 휴대폰 기능은 Tailscale Serve만으로 사용할 수 있습니다.
