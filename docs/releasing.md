# BotTalks release guide

## 1. Version & pre-release verification

1. Synchronize the version across `release.json`, `package.json`, `.claude-plugin/plugin.json`, root `Cargo.toml` (`[workspace.package].version`), and the `app_version` fallback in `macos/menu-bar/install.sh`. Refresh `Cargo.lock` with a local build. The [T3 connector and T3 Code](t3-versioning.ko.md) have independent versions.
   Create `docs/releases/v<version>.md`, add it to the file list in `scripts/build-release.mjs`, and link it from both root READMEs, `CHANGELOG.md` and `docs/releases/README.md`. The source build checks these links and versions before packaging.
2. Run the full Rust verification suite (Rust `>= 1.91`):
   ```sh
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   cargo build --release --locked -p bottalks-cli
   ```
3. Run the legacy Node.js 22 parity tests and source archive builder:
   ```sh
   npm test
   npm run release:build
   ```
   `npm run release:build` writes `dist/bottalks-<version>-source.tar.gz` and `dist/bottalks-<version>-source.tar.gz.sha256` from an explicit file allowlist (including the Rust workspace `Cargo.toml`, `Cargo.lock`, and `crates/**`), runs secret-pattern checks, and excludes Git metadata, local state, keys, and `target/`.

## 2. Automated multi-platform binary release (GitHub Actions)

Pushing a version tag matching `v*` (for example `v1.0.2`) or triggering `.github/workflows/release.yml` via `workflow_dispatch` builds and publishes:

- `bottalks-darwin-arm64` (macOS Apple Silicon)
- `bottalks-darwin-x64` (macOS Intel)
- `bottalks-linux-x64` (Linux x86_64)
- `bottalks-win32-x64.exe` (Windows x86_64)
- `bottalks-<version>-source.tar.gz` + `.sha256`
- `SHA256SUMS.txt` covering all binaries and the source archive

The in-app update button reads the latest published release, so a release reaches users as soon as it is published. It needs the asset names above, `SHA256SUMS.txt`, and a plain `X.Y.Z` version. Pre-releases are not offered.

## 3. Verification on target hosts

- Verify the archive or binary SHA-256 checksum before distribution.
- Keep `LICENSE` and `THIRD-PARTY-NOTICES.md` alongside release artifacts.
- Confirm data directory preservation (`~/.bottalks`, port `49610`, `com.bottalks.` service prefix) and `bottalks migrate --dry-run` / `bottalks migrate` on an existing JSON profile.
- Fresh Mac install and login service (`bottalks setup` + `bash macos/menu-bar/install.sh`).
- Browser access on loopback and Tailscale HTTPS.
- Android Chrome PWA installation, offline note queue, reconnect, and optional Web Push wake.
- Verify any separately advertised agent service with its actual CLI and account.
