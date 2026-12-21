#!/bin/bash
set -euo pipefail

source_dir="$(cd -- "$(dirname -- "$0")" && pwd)"
repo_dir="$(cd -- "$source_dir/../.." && pwd)"

abs_file() {
  local p="$1"
  local dir base
  dir="$(cd -- "$(dirname -- "$p")" && pwd -P)"
  base="$(basename -- "$p")"
  printf '%s/%s' "$dir" "$base"
}

is_rust_bottalks_bin() {
  local cand="$1"
  [[ -f "$cand" && -x "$cand" ]] || return 1
  # Reject shebang scripts (such as npm/Node `bottalks.mjs` shims) that cannot run under launchd without PATH
  local magic
  magic="$(LC_ALL=C head -c 2 "$cand" 2>/dev/null || true)"
  [[ "$magic" != "#!" ]] || return 1
  return 0
}

rust_bin=""
if [[ -n "${BOTTALKS_BIN:-}" ]]; then
  if ! is_rust_bottalks_bin "${BOTTALKS_BIN}"; then
    printf 'BOTTALKS_BIN이 유효한 Rust 바이너리가 아닙니다: %s\n' "${BOTTALKS_BIN}" >&2
    exit 1
  fi
  rust_bin="$(abs_file "${BOTTALKS_BIN}")"
elif is_rust_bottalks_bin "$repo_dir/target/release/bottalks"; then
  rust_bin="$(abs_file "$repo_dir/target/release/bottalks")"
elif command -v bottalks >/dev/null 2>&1; then
  cand="$(command -v bottalks)"
  if is_rust_bottalks_bin "$cand"; then
    rust_bin="$(abs_file "$cand")"
  fi
fi

node_bin="$(command -v node || true)"
entry=""
port="${AGENTTALK_PORT:-49610}"

# Only probe Node/ensureApp when no Rust binary is installed, avoiding unintended copies into ~/.bottalks/app
if [[ -z "$rust_bin" && -n "$node_bin" && -f "$repo_dir/app.mjs" ]]; then
  entry="$(cd -- "$repo_dir" && "$node_bin" --input-type=module -e '
    import path from "node:path";
    import { ensureApp } from "./app.mjs";
    console.log(path.join(ensureApp().dir, "aigit.mjs"));
  ')"
  if [[ -z "${AGENTTALK_PORT:-}" && -f "$repo_dir/settings.mjs" ]]; then
    port="$(cd -- "$repo_dir" && "$node_bin" --input-type=module -e 'import {PORT} from "./settings.mjs"; console.log(PORT)')"
  fi
fi

if [[ -z "$rust_bin" && ( -z "$node_bin" || -z "$entry" ) ]]; then
  printf 'bottalks Rust 바이너리 또는 Node.js 실행 경로를 찾지 못했습니다.\n' >&2
  exit 1
fi

if [[ ! "$port" =~ ^[0-9]+$ ]] || (( 10#$port < 1 || 10#$port > 65535 )); then
  printf '포트 번호가 올바르지 않습니다(1-65535): %s\n' "$port" >&2
  exit 1
fi
port="$(( 10#$port ))"

app_version="1.1.0"
if [[ -f "$repo_dir/release.json" ]]; then
  parsed_ver="$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$repo_dir/release.json" | head -n 1 || true)"
  if [[ -n "$parsed_ver" ]]; then
    app_version="$parsed_ver"
  fi
fi

label="com.bottalks.menubar"
app="$HOME/Applications/봇톡스 메뉴 막대.app"
agent="$HOME/Library/LaunchAgents/$label.plist"
session="gui/$(id -u)"

if [[ -d "$app" ]]; then
  existing_id="$(/usr/bin/plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist" 2>/dev/null || true)"
  if [[ "$existing_id" != "$label" ]]; then
    printf '이미 다른 앱이 같은 위치에 있습니다: %s\n' "$app" >&2
    exit 1
  fi
fi

staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
bundle="$staging/BotTalks.app"
info="$bundle/Contents/Info.plist"
binary="$bundle/Contents/MacOS/BotTalksMenuBar"

mkdir -p "$bundle/Contents/MacOS"
/usr/bin/xcrun swiftc "$source_dir/BotTalksMenuBar.swift" -o "$binary"
/usr/bin/plutil -create xml1 "$info"
/usr/bin/plutil -insert CFBundleIdentifier -string "$label" "$info"
/usr/bin/plutil -insert CFBundleName -string "봇톡스" "$info"
/usr/bin/plutil -insert CFBundleExecutable -string "BotTalksMenuBar" "$info"
/usr/bin/plutil -insert CFBundlePackageType -string APPL "$info"
/usr/bin/plutil -insert CFBundleShortVersionString -string "$app_version" "$info"
/usr/bin/plutil -insert CFBundleVersion -string "2" "$info"
/usr/bin/plutil -insert LSUIElement -bool true "$info"
if [[ -n "$rust_bin" ]]; then
  /usr/bin/plutil -insert BotTalksBin -string "$rust_bin" "$info"
fi
if [[ -n "$node_bin" && -n "$entry" ]]; then
  /usr/bin/plutil -insert BotTalksNode -string "$node_bin" "$info"
  /usr/bin/plutil -insert BotTalksEntry -string "$entry" "$info"
fi
/usr/bin/plutil -insert BotTalksPort -integer "$port" "$info"
/usr/bin/codesign --force --sign - "$bundle"

placement="NSStatusItem Preferred Position bottalks-window"
if ! /usr/bin/defaults read "$label" "$placement" >/dev/null 2>&1; then
  awake="$(/usr/bin/defaults read kr.office.menubar "NSStatusItem Preferred Position bigstone-awake" 2>/dev/null || true)"
  office="$(/usr/bin/defaults read kr.office.menubar "NSStatusItem Preferred Position bigstone-office" 2>/dev/null || true)"
  if [[ "$awake" =~ ^[0-9]+([.][0-9]+)?$ && "$office" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
    position="$(/usr/bin/awk -v left="$awake" -v right="$office" 'BEGIN { print (left + right) / 2 }')"
    /usr/bin/defaults write "$label" "$placement" -float "$position"
  fi
fi

launch_file="$staging/LaunchAgent.plist"
/usr/bin/plutil -create xml1 "$launch_file"
/usr/bin/plutil -insert Label -string "$label" "$launch_file"
/usr/bin/plutil -insert ProgramArguments -array "$launch_file"
/usr/bin/plutil -insert ProgramArguments.0 -string "$app/Contents/MacOS/BotTalksMenuBar" "$launch_file"
/usr/bin/plutil -insert ProgramArguments.1 -string "--open-at-login" "$launch_file"
/usr/bin/plutil -insert RunAtLoad -bool true "$launch_file"
/usr/bin/plutil -lint "$launch_file"

mkdir -p "$HOME/Applications" "$HOME/Library/LaunchAgents"
/bin/launchctl bootout "$session/$label" 2>/dev/null || true
rm -rf "$app"
/usr/bin/ditto "$bundle" "$app"
/bin/cp "$launch_file" "$agent"
/bin/launchctl bootstrap "$session" "$agent"
