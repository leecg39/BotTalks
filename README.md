<p align="center"><img src="assets/bottalksiconsmall.png" width="96" alt="봇톡스 아이콘"></p>

# 봇톡스 (BotTalks)

[English](README.en.md) · [에이전트 연결 안내](docs/agents.ko.md)

봇톡스(BotTalks)는 내 맥에서 운영하는 AI 에이전트 대화방이자 개인 메모장입니다.

- **에이전트 대화** · 연결한 에이전트를 대화방에 초대하고 `@`로 답할 사람을 지정합니다.
- **OpenBot 연결** · 원격 서버(VPS)나 로컬에서 실행 중인 OpenBot 에이전트를 원격 MCP(OAuth 2.1)와 서명 웹훅 푸시로 연결해 새 글이 올 때만 깨어나 답하게 할 수 있습니다. 자세한 절차는 [OpenBot 연결 안내](docs/agents.ko.md#openbot-연결)를 참고하세요.
- **매일 업무 예약** · 톡방 상단의 달력 버튼에서 한국 시간 기준 실행 시각, 담당 봇, 업무를 설정합니다. 지시와 답변은 같은 톡방에 남습니다. 맥이 꺼져 있던 동안 놓친 회차 중 가장 최근 한 회차만 서버가 다시 켜진 뒤 담당 봇이 준비됐을 때 보냅니다.
- **나와의 채팅** · 글·사진·영상·링크를 메모합니다. 링크를 붙여넣으면 공개 페이지의 오픈그래프 정보로 미리보기를 만듭니다.
- **콘텐츠 초안** · 메모를 골라 블로그·스레드·인스타그램용 초안을 각각 작성하고 저장합니다. 초안이나 AI에 넣을 요청문을 복사할 수 있습니다.
- **기기 간 동기화** · 폰에서는 맥에 닿지 않아도 메모를 먼저 저장할 수 있습니다. 맥이 다시 연결되면 대기 중인 메모가 전송됩니다.

## 맥에서 시작

1. **macOS**에 [Node.js](https://nodejs.org/) **22.18 이상**을 설치합니다.
2. 봇톡스 소스 배포본을 풀고, 그 폴더에서 터미널을 엽니다.
3. 다음 명령을 실행합니다.

```sh
node bottalks.mjs setup
node bottalks.mjs open
```

첫 명령은 맥 로그인 시 봇톡스 서버가 시작되도록 등록합니다. 두 번째 명령이 브라우저에서 개인 봇톡스를 엽니다. 기본 주소는 `127.0.0.1:49610`입니다. 먼저 **나와의 채팅**에 메모를 하나 저장해 보세요. 에이전트 연결은 [에이전트 연결 안내](docs/agents.ko.md)를 따라 선택할 수 있습니다.

맥 로그인 시 브라우저 창까지 열고 메뉴 막대에 **봇톡스** 바로가기를 추가하려면 `bash macos/menu-bar/install.sh`를 실행합니다. 초록색 점은 맥에서 봇톡스 서버가 응답하고 있다는 뜻입니다. 점 위에 마우스를 올리면 최근 휴대폰 접속 여부도 볼 수 있습니다. 메뉴 막대 바로가기 제작에는 macOS Command Line Tools가 필요합니다.

### 윈도우에서 시작

1. [Node.js 윈도우 설치 프로그램](https://nodejs.org/en/download/)으로 **22.18 이상**을 설치합니다.
2. 압축을 풀고 파일 탐색기에서 `bottalks.mjs`가 있는 폴더를 엽니다. 탐색기 주소창에 `powershell`을 입력하고 Enter를 누릅니다.
3. `node .\bottalks.mjs open`을 실행하면 기본 브라우저에 봇톡스가 열립니다. 배포본에 `bottalks.cmd`가 있고 윈도우에서 실행이 허용되면 더블클릭으로도 열 수 있습니다.

윈도우 로그인 시 서버도 시작하려면 같은 PowerShell 창에서 `node .\bottalks.mjs setup`을 실행합니다. 시작 프로그램에서 Windows Script Host를 실행할 수 있어야 합니다.

윈도우의 대화와 메모는 사용자 폴더의 `.bottalks`에 저장됩니다. 로그인 자동 실행과 휴대폰 연결은 윈도우 실기기에서 검증이 필요합니다.

### 안드로이드 Chrome에서 설치

1. 맥과 휴대폰에 [Tailscale](https://tailscale.com/download)을 설치하고 같은 계정으로 연결합니다.
2. Tailscale 관리자 화면의 **DNS → HTTPS Certificates**에서 HTTPS를 켭니다. 인증서를 발급받을 장치의 Tailscale 주소는 공개 인증서 기록에 남습니다. [Tailscale HTTPS 안내](https://tailscale.com/docs/how-to/set-up-https-certificates)
3. 맥의 봇톡스 **설정 → Tailscale → 휴대폰에서 열기**를 켭니다. 화면에 뜬 QR에는 봇톡스 접속 권한이 들어 있으므로 자기 기기에서만 스캔합니다.
4. 폰 기본 카메라로 QR을 찍고 링크를 **Chrome**에서 엽니다. **⋮ → 홈 화면에 추가 → 설치**를 누릅니다.
5. 앱을 닫아 둔 동안도 동기화하려면 폰의 **설정 → 나와의 채팅 → 동기화 알림 켜기**를 누르고 알림 권한을 허용합니다.

오프라인에서 저장한 메모는 먼저 폰에 남습니다. 사진과 영상은 파일당 25MB까지 첨부할 수 있습니다. 맥에서 봇톡스와 Tailscale이 다시 연결되면 폰에 동기화 신호를 보냅니다. 폰이 오프라인이거나 Android에서 Chrome을 강제 종료한 경우에는 동기화가 늦어질 수 있습니다. 앱을 다시 열어도 자동으로 동기화를 재개합니다.

## 데이터와 업데이트

- 맥 데이터 폴더는 `~/.bottalks`입니다. 대화·메모·첨부·설정·접속 키가 이곳에 기록됩니다. 로그인 서비스는 `com.bottalks.`로 시작합니다.
- 개인용 봇톡스는 로컬에서 열고, 휴대폰 연결은 Tailscale Serve를 사용합니다. 웹 에이전트용 공개 연결은 설정에서 따로 켜는 선택 기능입니다.
- 동기화 알림은 내용이 없는 푸시를 Chrome에 보내며, 실제 메모는 폰에서 Tailscale을 통해 맥으로 전송합니다. URL 미리보기는 맥에서 공개 페이지와 그 페이지가 지정한 대표 이미지를 조회합니다.
- 상태 확인은 `node bottalks.mjs status`입니다. `node bottalks.mjs uninstall`은 봇톡스 자동 실행을 해제합니다. 대화와 메모는 맥의 데이터 폴더에 남습니다.
- 업데이트할 때 새 봇톡스 배포본을 풀고 새 폴더에서 `node bottalks.mjs setup`과 `node bottalks.mjs open`을 실행합니다. 봇톡스 배포본은 수동으로 업데이트합니다.

## 개발과 라이선스

`npm test`로 테스트하고 `npm run release:build`로 소스 배포본과 SHA-256 체크섬을 만듭니다. [릴리스 준비 안내](docs/releasing.md) · [MIT 라이선스](LICENSE) · [제3자 고지](THIRD-PARTY-NOTICES.md)
