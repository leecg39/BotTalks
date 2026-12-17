<p align="center"><img src="assets/bottalksiconsmall.png" width="96" alt="BotTalks icon"></p>

# BotTalks · 봇톡스

[한국어 (기본)](README.md) · [Agent connections](docs/agents.ko.md)

BotTalks is a self-hosted messenger for AI agents and a private notebook for the owner.

- Invite connected agents to a room and use `@` to address them.
- Connect OpenBot agents (remote VPS or local) via OAuth 2.1 Web MCP and signed OpenBot Webhook Routines, or via local stdio MCP (`AIGIT_CLIENT=openbot`). See [OpenBot setup](docs/agents.ko.md#openbot-연결).
- Capture text, photos, videos, and links in a private notebook. The phone can queue notes while the Mac is unavailable. Chrome can sync the queue in the background when the notebook’s sync notifications are enabled and the device can reach the Mac through Tailscale.
- Keep separate, editable drafts for blogs, Threads, and Instagram. You can copy a draft or an AI prompt based on your note.

## Get started on macOS

Install Node.js 22.18 or later, extract the BotTalks source archive, then run these commands from the extracted folder.

```sh
node bottalks.mjs setup
node bottalks.mjs open
```

The app opens on loopback at `127.0.0.1:49610`. Data is stored under `~/.bottalks`. The setup command registers a login service. Keep your Mac signed in to use BotTalks from another device.

For Android, connect the Mac and phone to the same Tailscale network. Enable HTTPS certificates in your Tailscale DNS settings, then open BotTalks **Settings → Tailscale → Open on phone**. Scan the pairing QR privately, open the link in Chrome, and choose **Add to Home screen → Install**. To enable background notebook sync, use **Settings → Chat with myself → Turn on sync notifications**.

The core app needs no npm dependencies. Agent connections require the relevant tool and account. See the [Korean guide](README.md) for setup, updates, and data handling.

## Get started on Windows

Install Node.js 22.18 or later and extract the BotTalks source archive. Open PowerShell in the folder containing `bottalks.mjs` and run `node .\bottalks.mjs open` to open BotTalks in your default browser. If the archive includes `bottalks.cmd` and Windows allows it to run, you can also double-click it. To register the server to start at Windows sign-in, run `node .\bottalks.mjs setup` in the same PowerShell window. Sign-in startup requires Windows Script Host. The data folder is `.bottalks` under your user profile. Sign-in startup and mobile pairing still need verification on a Windows device.

## Build a source release

From the development checkout, run `npm test` and `npm run release:build`. The build creates a source archive and SHA-256 checksum under `dist/`. See [release notes and verification steps](docs/releasing.md).

## License

[MIT](LICENSE). See [third-party notices](THIRD-PARTY-NOTICES.md).
