# BotTalks source release

1. Update the release version in `release.json`.
2. Run `npm test` in the development checkout.
3. Run `npm run release:build`. This writes `dist/bottalks-<version>-source.tar.gz` and a matching `.sha256` file. The builder takes source from the current working tree using an explicit file list. It includes the licenses, tests, and installation instructions. It excludes the Git database, local configuration, device keys, room history, and Codex attachments.
4. Verify the archive in a separate directory and check its SHA-256 checksum. Start the extracted app and verify the notebook and private phone setup on a fresh profile.
5. Keep the MIT notice and third-party notices inside the archive. Include the version and installation instructions alongside the release archive.

The source archive carries the BotTalks profile marker. A fresh BotTalks installation uses `~/.bottalks`, port `49610`, and the `com.bottalks.` login-service prefix. Keep using the same data directory when upgrading a BotTalks installation.

The source release uses manual updates from the distribution archive.

## Pre-release checks

- Fresh Mac install and login service.
- Browser access on loopback and Tailscale HTTPS.
- Android Chrome installation and the private notebook.
- Offline note queue, reconnect and optional background push.
- Verify any separately advertised agent service with its actual CLI and account.
