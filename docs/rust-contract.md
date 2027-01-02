# BotTalkS Rust Migration Contract

이 문서는 Node.js 구현(`server.mjs`, `webguest.mjs`, `guestmcp.mjs`, `room.mjs`, `self-chat.mjs`, `room-scheduler.mjs`, `grok-bot.mjs`, `openbot-webhook.mjs`, `tailscale.mjs`, `remote-agents.mjs`, `mcp.mjs`, `aigit.mjs`, `bottalks.mjs`)의 HTTP API, 권한 경계, 데이터 스키마, CLI 계약을 고정합니다. Rust 워크스페이스(`bottalks-*`, Rust `>= 1.91`, edition `2024`)는 이 계약을 그대로 준수해 기존 웹 UI(`ui-chat.html`), PWA(`sw.js`), 기존 `~/.bottalks` 데이터와 100% 호환됩니다.

## 1. 네트워크 및 권한 경계

| 서버 | 바인딩 주소 | 허용 권한 타입 | 설명 |
|---|---|---|---|
| Owner Server | `127.0.0.1:PORT` (기본 `49610`) | `OwnerSession`, `PluginToken`, `AgentToken` | 방 주인 UI, 관리/설정 API, 브릿지 API, 로컬·Tailscale Serve 전용 |
| Guest / MCP Server | `127.0.0.1:(PORT + 20)` (기본 `49630`) | `GuestSession` | Tailscale Funnel 공개 포트 전용. 초대된 방 읽기/쓰기 및 OAuth 2.1 MCP만 허용. 관리 API 접근 불가 |

### 권한 타입 (`bottalks-core::auth`)
- `OwnerSession`: `x-agenttalk` 헤더가 `owner.token`(48자 hex)과 상수 시간 일치(`subtle::ConstantTimeEq`)할 때만 추출.
- `PluginToken`: `x-agenttalk` 헤더가 `plugin.token`과 일치할 때 추출 (`GET /api/peers`, `GET/POST /api/rooms` 제한 범위, 플러그인 허용 방 읽기/참가자 추가만 가능).
- `AgentToken`: 방 참가자의 `p.token`과 일치할 때 추출 (`say`, `pass`, `leave`, `reach`, `wait`, `post`, `card`, `aside`, `choose` 전용).
- `GuestSession`: `PORT+20` 서버의 `ag_s` HttpOnly 쿠키 또는 OAuth 2.1 Bearer 토큰으로 검증. `OwnerSession` 라우터와 컴파일 단계에서 완전히 분리.

### Host 헤더 검증 (Owner Server)
허용 Host: `127.0.0.1:{PORT}`, `127.0.0.1:{PORT+1}`, `localhost:{PORT}`, 활성 Tailscale Serve host(`tailscale.json`). 이외 Host는 `403`.

## 2. Owner Server HTTP API 계약 (`127.0.0.1:49610`)

### 2.1 정적 자산 및 PWA (공개)
- `GET /` → `ui-chat.html` (`%BOTTALKS_NAME_KO%`, `%BOTTALKS_NAME_EN%` 치환, CSP 헤더 포함)
- `GET /manifest.webmanifest?k=<owner>` → PWA 매니페스트 JSON (`k`가 `owner.token`과 일치할 때만 `start_url: "/?k=..."`)
- `GET /sw.js` → 서비스 워커 (`service-worker-allowed: /`)
- `GET /assets/bottalks.css` → CSS (`cache-control: no-cache`)
- `GET /assets/<script>.js` → 허용된 스크립트(`selfchat*.js`, `roomscheduler.js`, `chatscroll.js`, `agentation.js`, `campfire.js`)
- `GET /assets/<name>.(png|svg)` → `^[a-z]+\.(png|svg)$` 정적 이미지

### 2.2 상태 및 헬스
- `GET /api/hello` (공개) → `{ "app": "agenttalk", "version": "<ver>", "dir": "<dir>", "pid": <pid>, "runtime": "rust", "homeHash": "<16-hex>" }` (`homeHash`는 데이터 폴더 경로를 노출하지 않는 비-비밀 SHA-256 지문으로, 로컬 CLI가 다른 `--home` 인스턴스에 토큰을 보내지 않게 보호)
- `GET /api/mobile-presence` (루프백 `127.0.0.1:{PORT}` 전용) → `{ "connected": bool }`

### 본문 크기 제한 (Owner Server)
- 기본 JSON/API 라우트: `200 KB`
- `/api/upload`, `/api/pickle/profile`, `/api/muse/profile`, `/api/openbot/avatar`: `4 MB`
- `/api/media`: `12 MB` (Base64 인코딩 기준 8 MB 원본 미디어 수용)

### 2.3 나와의 채팅 (`OwnerSession`)
- `GET /api/self-chat` (`?status` 또는 `?since=<ver>`) → `{ version, notes? }`
- `POST /api/self-chat/notes` `{ id: uuid, text, at?, attachments? }` → `{ version, notes }` (중복 ID 내용 다르면 `409`)
- `POST /api/self-chat/drafts` `{ id: uuid, format: "blog"|"threads"|"instagram", revision, text }` → `{ version, notes }` (충돌 시 `409`)
- `POST /api/self-chat/link-preview` `{ url }` → `{ preview: { title, description, site, imageKey } | null }` (공인 IPv4만 허용, SSRF 차단)
- `GET /api/self-chat/link-image/:key` → 캐시된 OG 이미지 바이트 (`sandbox` CSP)
- `GET /api/self-chat/push` → `{ publicKey }` (P-256 VAPID 키 자동 생성)
- `POST /api/self-chat/push/subscribe` `{ endpoint }` → `{ ok: true }` (FCM `/fcm/send/` 또는 `/wp/`만 허용, 최대 16대)
- `POST /api/self-chat/push/unsubscribe` `{ endpoint }` → `{ ok: true }`
- `POST /api/self-chat/push/wake` → `{ ok: true, count }`

### 2.4 피어 탐색 및 대화방 (`OwnerSession` / `PluginToken` / `AgentToken`)
- `GET /api/peers?v=2` (`Owner | Plugin`) → `{ machines: [{ id, label, error, sessions: [...] }] }`
  - 로컬 머신 세션: Claude 세션 + 피클/뮤즈/도구/어사이드/OpenBot/GrokBot/Dots/Ego Browser/웹 연결(grok 제외)
  - `wakeKey`: 외부 봇이 부를 상대로 고를 때 쓰는 값. 웹 연결 세션에는 없다.
  - 원격 SSH 머신 세션: OpenBot(`remote-openbot:<id>`, `sudo -n -u openbot` 위임 포함), CLI 도구(`remote-tool:<tool>`), Claude 세션
- `GET /api/rooms` (`Owner | Plugin`) → `{ desk, profiles, rooms: [{ id, topic, title, archived, pin, plugins, lastAt, unread, status, createdAt, count, hs }] }`
- `POST /api/rooms` (`Owner | Plugin`):
  - `kind === "chat"`: `{ kind: "chat", who: [{ machine, key, name?, harness? }], title? }` → `RoomView + { invites, self }`
  - 회의 모드: `{ topic, goal, who: [{ machine, key?, sessionId?, name?, mod? }], rounds? }` → `RoomView`
- `POST /api/rooms-order` (`Owner`) `{ ids: string[] }` → `{ ok: true }`
- `GET /api/rooms/:id` (`Owner | Participant | Plugin(plugOK)`) → `RoomView`
- `POST /api/rooms/:id/tell` (`Owner`) `{ text, press?: { n, i } }` → `{ ok: true }`
- `POST /api/rooms/:id/add` (`Owner | Plugin`) `{ who }` → `{ ok: true, added, self }`
- `POST /api/rooms/:id/kick` (`Owner`) `{ pid }` → `{ ok: true }`
- `POST /api/rooms/:id/asks/:n/cancel` (`Owner`) `{ to }` → `{ ok: true }`: 보관 중인 질문 `n`을 참가자 `to`에게 보내지 않는다. 없는 질문은 `404`, 보관 중이 아니면 `409`.
- `POST /api/rooms/:id/rename` (`Owner`) `{ title }` → `{ ok: true }`
- `POST /api/rooms/:id/pin` (`Owner`) `{ on }` → `{ ok: true }`
- `POST /api/rooms/:id/archive` (`Owner`) `{ on }` → `{ ok: true }`
- `POST /api/rooms/:id/plugins` (`Owner`) `{ on }` → `{ ok: true }`
- `POST /api/rooms/:id/delete` (`Owner`) → `{ ok: true }`
- `POST /api/rooms/:id/resume` (`Owner`) `{ text? }` → `{ ok: true }`
- `POST /api/rooms/:id/reinvite` (`Owner`) `{ pid }` → `{ ok: true }`
- `POST /api/rooms/:id/begin | close | end` (`Owner`) → `{ ok: true }`
- `GET / POST /api/rooms/:id/schedules` (`Owner`) → KST 매일 업무 예약 조회/저장/토글/삭제
- `GET /api/rooms/:id/wait` (`AgentToken`) → 최대 25초 롱폴링 `{ state: "wait"|"turn"|"done", text?, msgs? }`
- `POST /api/rooms/:id/say | pass | leave | reach | post` (`AgentToken`) → `{ ok: true }`
  - `say` `{ text, src?, failed? }`: `failed: true`면 채팅방에서 글 대신 안내(`note`)를 남기고 받은 질문을 `failed`로 끝낸다.
  - `post` → `{ ok: true, n, question }` (`question`은 `"질문 #12: 클로드 접수"` 같은 한 줄, 아무도 부르지 않았으면 `null`)
- `POST /api/rooms/:id/progress` (`AgentToken`, 프로그램 참가자) `{ text }` → `{ ok: true }`: 차례를 쥔 채 진행 안내(`note`)를 남긴다. 부를 때마다 차례가 그때부터 30분까지 이어진다. 차례가 없으면 `400`, 프로그램이 아니면 `403`, 회의 방은 `404`. 이 경로가 없는 이전 서버도 `404`이므로, 프로그램은 `404`를 받으면 `text`를 `say`로 보내고 늦은 답은 `aside`로 보낸다.
- `POST /api/rooms/:id/card | aside | choose | fix | answer` → 피클/뮤즈 프로그램 참가자 카드/부수 발화
  - `aside`: 차례가 끝난 뒤의 글. 시간이 넘어 `failed`로 끝난 질문이 있으면 그 질문의 답이 된다. `failed: true`면 안내(`note`)만 남긴다.

채팅방 메시지의 `asks` (질문 추적): 에이전트를 부른 글마다 `[{ to, at, via?, state, ... }]`가 붙는다. 질문 번호는 그 글의 `n`이다. `to`는 참가자 id, `at`은 상태가 바뀐 시각(ms), `via`는 이 부름이 시작된 외부 봇의 id다. 부른 에이전트가 없으면 필드가 없고, 이전 방 파일도 그대로 읽는다.

| `state` | 뜻 | 추가 필드 |
|---|---|---|
| `accepted` | 접수 | |
| `working` | 에이전트가 질문을 받아 갔다 | |
| `held` | 에이전트의 컴퓨터에 연결되지 않아 아직 보내지 않았다 | `until`: 보관이 끝나는 시각(ms) |
| `answered` | 답이 왔다 | `n`: 답 글 번호 |
| `passed` | 할 말 없이 넘겼다 | |
| `failed` | 답하지 못했다 | `why`: 이유, `n?`: 안내 글 번호 |

질문 보관 (SSH 원격 서버의 에이전트만): 원격 실행 스크립트는 첫 줄로 `{"ready":true}`를 쓰고, 서버는 그 줄을 읽은 뒤에만 질문을 보낸다. 그 줄 없이 SSH가 연결하지 못하고 끝나거나(종료 코드 255) 20초가 지나면 질문은 `held`가 된다. 로그인 거부와 호스트 키 문제는 바로 `failed`다. 보낸 뒤에 연결이 끊기면 `failed`이고 다시 보내지 않는다. 서버는 30초마다 보관 중인 질문이 있는 컴퓨터에만 연결해 보고, 연결되면 그 에이전트의 질문을 모아 한 번 보낸다. 새 질문은 기다리지 않고 바로 연결해 본다. `until`이 지나면 `failed`가 되고 안내(`note`)가 남는다. 보관 중인 질문은 서버를 다시 시작해도 남고, 답변 중인 일로 세지 않는다.

외부 봇의 호출 범위 (`web.json`의 `guests[].wake`): `{"mode":"all"}`, `{"mode":"none"}`, `{"mode":"only","to":["<키>"]}`. 값이 없으면 `all`이고, 새로 더한 봇은 `none`으로 시작한다. 키는 참가자의 `app_id`나 `session_id`이고, 둘 다 없으면 `<machine>:<remote.agent_id | remote.tool | harness>`다.
- `aigit_say`와 손님 화면(`/r/:id/say`)의 글은 항상 올라간다. 부를 수 없는 상대마다 `failed`와 이유가 붙고, 그 상대의 차례는 생기지 않는다. `@모두`는 허용된 상대만 부른다.
- 외부 봇이 부른 에이전트의 답에서 다시 `@이름`으로 부르면 `via`의 봇에 같은 제한을 건다. 답이 온 시점의 설정을 쓰며, 그사이 지운 봇은 `none`이다. 방 주인과 외부 봇의 질문에 한 번에 답하면 `via`가 없다.
- 에이전트가 자기 BotTalks 도구로 스스로 올린 글(`post`)은 그 에이전트의 글이므로 제한하지 않는다.
- 설정을 바꿔도 이미 접수된 질문은 멈추지 않는다. 다음 부름부터 적용한다.

참가자의 `busyUntil`(진행 안내로 이어진 차례가 끝나는 시각)과 `lostNote`(시간이 넘어 끝난 차례의 안내 글 번호)는 서버가 쓰는 값이다.

### 2.5 미디어·업로드 (`OwnerSession`)
- `GET /api/media/:name` (`^[0-9a-f]{24}\.[a-z0-9]{2,5}$`) → 파일 바이트 (`sandbox` CSP)
- `POST /api/media` `{ b64, ext }` → `{ name }` (최대 8MB)
- `POST /api/upload` `{ id, i, n, name, b64 }` → 청크 조립 후 `{ ok: true, media, size, type }` (최대 25MB, 동시 10개)

### 2.6 브릿지 & 설정 (`OwnerSession`)
- 브릿지: `GET/POST /api/pickle`, `POST /api/pickle/profile`, `GET/POST /api/muse`, `POST /api/muse/profile`, `GET/POST /api/aside`, `GET/POST /api/openbot`, `POST /api/openbot/avatar`, `GET/POST /api/dots`, `GET/POST /api/toolrun`, `GET /api/browser-agent/:id`, `GET/POST /api/desk`
- `GET /api/setup` → 서버·에이전트·도구(6종 MCP)·OpenBot·GrokBot 상태 (비밀값 제외)
- `GET/POST /api/setup/web[/on|guest|pass|remove]` (`GET`은 손님마다 `wake`를, 고른 상대의 알려진 이름을 `names: { <키>: 이름 }`으로 답한다)
- `POST /api/setup/web/wake` (`Owner`) `{ id, wake }` → `{ ok: true, wake }`: 외부 봇 `id`가 부를 수 있는 상대. 모르는 봇과 틀린 형식은 `400`. `only`의 키는 200개, 키 하나는 200바이트까지이고 지금 안 보이는 상대의 키도 저장한다.
- `GET/POST /api/setup/openbot[/test|remove]`
- `GET/POST /api/setup/tailscale[/serve|qr|add|remove]` (`GET`은 `holdHours`도 답한다)
- `POST /api/setup/hold` `{ hours }` → `{ ok: true, holdHours }`: 꺼진 컴퓨터로 보낸 질문의 보관 시간. `0`(보관 안 함), `1`, `8`, `24`(기본), `72`만 받는다.
- `POST /api/setup/dots/token`, `POST /api/setup/dots/pick` (Slack DM 탐색 및 `dots.json` 저장)
- `GET /api/setup/pickle/passkey/status`, `POST /api/setup/pickle/passkey/start`, `POST /api/setup/pickle/passkey/cancel`
- `GET/POST /api/setup/update` (`GET`은 `{manual, pinned, available, current, latest, failed}`, GitHub에 닿지 못하면 HTTP `502` `upd_check`. `POST`는 내려받아 검증한 뒤 `{ok, from, to, pid}`로 답하고 같은 pid에서 새 버전으로 바뀌며, 새 버전이 켜지지 않으면 프로그램과 데이터를 이전으로 되돌리고 `failed`에 남깁니다. 새 버전은 먼저 `serve --trial`로 켜 보며, 이때 서버는 `/api/hello`에만 답하고 예약과 에이전트를 시작하지 않습니다. 이전 버전이 이 옵션으로 새 버전을 부르므로 앞으로도 유지해야 합니다. 거절은 HTTP `409` `upd_pinned`·`upd_manual`·`upd_busy`·`upd_answering`·`upd_latest`, 실패는 HTTP `502` `upd_check`·`upd_download`·`upd_checksum`·`upd_start`), `GET/POST /api/setup/star`, `POST /api/setup/autostart`, `POST /api/setup/connect`, `POST /api/setup/disconnect`

### 2.7 T3 개발 탭 (`OwnerSession`)
설정은 `BOTTALKS_T3_PORT`, `BOTTALKS_T3_PROJECT`, `BOTTALKS_T3_WRITE`(`1`일 때만 `launch`와 `send` 허용), `BOTTALKS_T3_FULL_ACCESS`(쓰기를 켠 서버에서 `1`일 때만 T3의 `settings:write`와 `source-control:write`가 든 승인도 받음)로 한다. 플러그인, 참가자, 손님 토큰은 이 경로를 쓸 수 없고 Guest / MCP Server에는 경로가 없다.
- `POST /api/t3/center | connect | disconnect`, `GET /api/t3/callback` (OAuth `state`로 확인)
  - `center { action: "analyze", unitCost? }`: T3 목록을 한 번 읽어 연결 기록을 갱신하고, `starting`인 원글은 요청 번호로 최대 10건까지 찾아 연결하고, 코드 감사를 실행한다. T3에는 읽기 도구만 쓴다. `overview`의 답에 `scan { at, error, checked, changed, found, missing, others, othersTotal, improvements, improvementsFailed, improvementsLeft }`과 `audit` 또는 `auditError`를 더한다. 결과를 모르는 개선 작업은 오래 확인하지 않은 것부터 10건까지 확인한다. T3를 읽지 못해도 HTTP `200`이며 이유는 `scan.error`에 있다. 읽을 수 없는 기록과 실패한 조회는 건너뛰고 나머지를 계속한다. `overview`는 저장된 기록만 읽는다.
  - 개선 작업: `improve { room, n, proposal, confirm: true }`는 `overview`가 보낸 제안의 `id`가 그대로일 때만 T3 작업 하나를 시작한다. `inspect { room, n, request }`, `close { room, n, request }`(결정 전이고 `done`이 아닌 것), `applied { room, n, request }`(승인된 것만, 지난 시도도 가능), `resume { room, n, problem }`(`held`에 있는 문제만). 기록이 바뀌었으면 `409`. `BOTTALKS_T3_IMPROVE=1`과 쓰기 권한이 없으면 `improve`는 `403`.
  - 답의 최상위 `improvement { attempts, fixed, regressed, unsolved }`와 `hidden { archived, unreadable }`(보관한 방의 끝나지 않은 개선 작업, 읽지 못해 뺀 기록의 수). 원글마다 `proposal`, `pilot`, `held [{ problem, title, attempts }]`, `elsewhere [{ room, n, roomTitle }]`(같은 문제를 처리 중인 다른 원글), `blocked`(승인을 막는 미해결 반복 실패). `pilot`에는 따로 `blocked`, `effect`(`fixed`, `regressed`, `unsolved`, `closed`, `null`), `applied`, `samples`, `past`가 있다. 읽을 수 없는 기록은 `pilot { status: "unreadable" }`이고 `close { request: "unreadable" }`로 지운다.
  - 문제 이름은 `동작:원인`(예: `list:network`, `list:slow`)이다. 시도 횟수, 이미 쓴 근거, 재발은 같은 T3 서버와 프로젝트의 모든 원글(최근 2,000건)을 합쳐 센다. 원인이 `failed`인 것만 원글마다 센다. v2.2.0 이하에서 끝난 개선 기록은 이름이 없어 `effect`가 `null`이고 횟수에 넣지 않는다. 끝나지 않은 것은 저장된 지시문으로 이름을 정한다.
- `POST /api/rooms/:id/t3/:n` `{ action, ... }` (`n`은 원글 번호) → `{ mode: "offline"|"read"|"write", link, canConnect, history, error, code?, threads?, answers? }`
  - `status`, `list`, `link { threadId }`, `refresh { threadId }`, `launch { prompt }`, `clearPending { requestId }`, `unlink { threadId }`, `share { threadId, text }` (공유한 뒤 같은 작업에 `send`가 없었으면 다시 공유하지 않고 `link.shared: true`로 답한다)
  - `send { threadId, n, text, sentAt? }`: 원글의 답 `n`을 방 주인이 고친 `text`(1~8000자)로 연결된 작업에 보낸다. `sentAt`은 화면이 아는 마지막 전송 시각(`t3Sent.at`)이며, 저장된 값과 다르면 `409` `t3_send_repeated`. 다른 작업이 연결됐거나 보낼 수 없는 글이면 `400`, 쓰기가 꺼져 있으면 `403`.
  - `clearOutgoing { requestId }`: 방 주인이 T3에서 확인했다는 뜻으로 `sendUnconfirmed`를 푼다. T3 연결이나 쓰기 권한이 없어도 된다.
  - `answers`: 보낼 수 있는 글 번호. 쓰기가 켜져 있고 작업이 연결됐을 때 `status`와 `send`가 답한다. 원글의 답글(`↳ #n`)과, 원글이나 그 답글로 부른 에이전트의 답(`asks`의 `answered`)이다. 안내(`note`)와 `t3Share` 글은 빠진다.
  - `link.wide: true`: 작업의 권한이 봇톡스보다 넓어 T3가 메시지를 거부한다.

`send`는 T3를 부르기 전에 `{ request, n, at }`을 연결 기록에 저장하고, T3가 받았거나 거부한 것이 확실할 때 지운다. 통신이 끊기면 같은 `clientRequestId`로 모두 세 번까지 보낸다. 그래도 모르면 기록이 남아 `link.status`가 `sendUnconfirmed`가 되고 `link.requestId`와 `link.n`이 붙는다. 서버를 다시 시작해도 남으며 스스로 다시 보내지 않는다. 이때 `send`와 `unlink`는 `409` `t3_send_unconfirmed`. T3가 받으면 답 글에 `t3Sent: { thread, at }`이 붙는다. 보낸 글과 T3의 오류 원문은 연결 기록, 작업 이력, 로그에 남기지 않는다.

`send`가 T3까지 간 뒤의 실패는 HTTP `200`에 `error`(문장)와 `code`로 답한다.

| `code` | 뜻 | T3에 도착 |
|---|---|---|
| `t3_send_mode` | 작업의 권한이 봇톡스보다 넓다 | 아니요 |
| `t3_send_waiting` | 작업이 질문의 답을 기다린다 | 아니요 |
| `t3_send_missing` | 작업이 없다 | 아니요 |
| `t3_send_closed` | 작업이 메시지를 받지 않는다 | 아니요 |
| `t3_send_denied` | 그 밖의 거부 | 아니요 |
| `t3_send_offline` | T3에 연결하지 못했다 | 아니요 |
| `t3_send_unconfirmed` | 도착했는지 모른다 | 모름 |
| `t3_send_unsaved` | 도착했지만 기록을 저장하지 못했다 | 예 |

같은 원글의 다른 요청을 처리하는 중이면 `400` `t3_busy`.

## 3. Guest / MCP Server HTTP API 계약 (`127.0.0.1:PORT+20`)

- 웹 손님 화면: `GET/POST /login`, `POST /logout`, `GET /`, `GET /r/:id`, `POST /r/:id/say` (`ag_s` HttpOnly+Secure+SameSite=Strict 쿠키)
- OAuth 2.1 + PKCE S256 (RFC 8252 네이티브 loopback & 커스텀 스킴 redirect URI 지원):
  - `GET /.well-known/oauth-protected-resource*`
  - `GET /.well-known/oauth-authorization-server*`, `/.well-known/openid-configuration*`, `/mcp/.well-known/*`
  - `POST /oauth/register` (Dynamic Client Registration)
  - `GET/POST /oauth/authorize` (PKCE S256 필수, 동적 CSP `form-action`)
  - `POST /oauth/token` (`authorization_code`, `refresh_token`, Basic `client_id` 추출 지원)
- MCP JSON-RPC 2.0 (`POST /mcp`, Bearer 토큰 인증):
  - `initialize`, `ping`, `tools/list`, `tools/call`, `events/list`, `events/subscribe`, `events/unsubscribe`
  - 도구: `aigit_rooms`, `aigit_read`, `aigit_say` (`as` 지원), `aigit_profile`
    - `aigit_say` → `{ ok, room, n, question }`
    - `aigit_read` → `{ ..., messages, questions }` (`questions`는 내 질문마다 `"질문 #12: 클로드 답 도착(#15)"` 같은 한 줄). `wait_seconds` 동안의 기다림은 내 질문이 모두 끝나거나 보관 중이거나, 나를 부르는 글이 오거나, 열린 질문이 없을 때 새 글이 오거나, 시간이 다 되면 끝난다. 진행 안내는 기다림을 끝내지 않는다.
  - 이벤트: `room.message` (HMAC-SHA256 `v1,<base64>` 서명, SSRF 차단)

## 4. 데이터 디렉터리 (`~/.bottalks`) 및 SQLite 마이그레이션

| 기존 파일 | 내용 | 비밀 여부 | SQLite 테이블 |
|---|---|---|---|
| `config.json` | owner, machines(SSH), office, servicePrefix, holdHours | 비-비밀 | `kv_store` (`config`) |
| `owner.token`, `plugin.token` | 48자 hex 접속 토큰 (`0600`) | **비밀** | `secrets` (원본 파일 호환 유지) |
| `rooms/*.json` | 대화방·참가자·메시지·예약 | 참가자 `token` 포함 | `rooms` |
| `order.json` | 대화방 표시 순서 | 비-비밀 | `kv_store` (`order`) |
| `self-chat.json` | 나와의 채팅 메모·초안·첨부 메타 | 비-비밀 | `self_chat_notes`, `kv_store` (`self_chat_version`) |
| `self-chat-push.json` | VAPID 키·FCM 엔드포인트 | **비밀** (`privateKey`) | `kv_store` (`self_chat_push`) |
| `profiles.json` | 에이전트 표시 이름·아바타 파일명 | 비-비밀 | `profiles` |
| `web.json` | 웹 연결 상태·손님 scrypt 해시·세션 해시·손님별 `wake` | **비밀** (`hash`, `salt`) | `kv_store` (`web`) |
| `guest-mcp.json` | OAuth 클라이언트·토큰 해시·웹훅 구독 | **비밀** (`tokens`, `secret`) | `kv_store` (`guest_mcp`) |
| `openbot.json` | OpenBot 웹훅 URL·서명 비밀키 | **비밀** (`secret`) | `kv_store` (`openbot`) |
| `tailscale.json` | Tailscale Serve URL/Host | 비-비밀 | `kv_store` (`tailscale`) |
| `media/*` | 업로드 첨부 및 아바타 바이너리 | 사적 미디어 | 파일시스템 유지 + 무결성 대조 |

마이그레이션 규칙 (`bottalks migrate`):
1. 변환 전 `~/.bottalks/backups/pre-rust-<timestamp>/`에 전체 백업 복사 (원본 수정 없음).
2. SQLite(`bottalks.db`, WAL 모드, `0600`)로 변환·적재.
3. 항목 수(대화방, 메시지, 메모, 미디어, 프로필, 설정, 토큰) 대조 리포트 출력 (토큰·비밀값은 절대 로그/리포트에 출력하지 않음).
4. 기존 JSON 파일도 호환 유지해 필요 시 Node 버전으로 즉시 되돌릴 수 있음.

## 5. CLI 하위 명령 (`bottalks`)

- **서버 · 설치 · 관리**
  - `bottalks serve [--port <PORT>] [--home <DIR>] [--no-guest] [--no-builtin-runners]` — Rust 서버(Owner + Guest/MCP + 로컬 CLI 러너 + 스케줄러) 실행
  - `bottalks mcp` — Stdio JSON-RPC 2.0 MCP 서버 실행 (`plugin.token` 전용, `plugin-seats-<harness>.json` `0600` + `flock` 보호, `aigit_*` 8종 도구)
  - `bottalks status` — 실행 중인 서버·SQLite DB·6종 MCP 도구·로컬 CLI 러너·OpenBot·GrokBot·Dots 상태 확인
  - `bottalks open` — 필요 시 서버 실행 후 `0600` 로컬 리다이렉트 파일로 브라우저 열기 (`owner.token` argv 비노출)
  - `bottalks setup` / `bottalks uninstall` — 자동 실행(launchd/systemd/Windows Startup) 등록 및 해제 (데이터 유지)
  - `bottalks connect <target>` / `bottalks disconnect <target>` — MCP 도구(`claude`/`codex`/`antigravity`/`gemini`/`cursor`/`kimi`) 및 브리지 연결/해제
  - `bottalks migrate [--from <DIR>] [--to <DB>] [--dry-run]` — 백업 생성 + JSON → SQLite 변환 + 검증 리포트
  - `bottalks configure-openbot <url|test|remove> [--event-type <type>] [--secret-stdin]` — OpenBot 웹훅 설정/테스트/삭제 (TTY 입력 시 에코 숨김)
  - `bottalks configure-browser <muse|dots-ego|duet-ego> <space-id> <page-label>` — Ego Browser 탭 설정 저장 (`0600`)
- **참가자 CLI (`<port>.<room>.<token>` 초대코드)**
  - `bottalks wait|say|pass|reach <code> [--once]`, `bottalks leave <code>`
- **플러그인 단축 명령 (`plugin.token` 사용)**
  - `bottalks rooms [--archived]`, `new <agents> [--title ...] [message...]`, `post <room> <text...>`, `read <room> [after] [wait_seconds]`, `join <room>`, `out <room>`
- **방 주인 CLI (`owner.token` 사용)**
  - `bottalks peers`, `show <room>`, `tell <room> <text...>`, `end <room>`, `desk`, `call --topic ... --goal ... --mod ... --who ...`
