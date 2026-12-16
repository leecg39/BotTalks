#!/bin/bash
set -euo pipefail

source_dir="$(cd -- "$(dirname -- "$0")" && pwd)"
repo_dir="$(cd -- "$source_dir/../.." && pwd)"
node_bin="$(command -v node)"
entry="$(cd -- "$repo_dir" && "$node_bin" --input-type=module -e '
  import path from "node:path";
  import { ensureApp } from "./app.mjs";
  console.log(path.join(ensureApp().dir, "aigit.mjs"));
')"
port="$(cd -- "$repo_dir" && "$node_bin" --input-type=module -e 'import {PORT} from "./settings.mjs"; console.log(PORT)')"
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
trap '"$node_bin" -e '\''require("node:fs").rmSync(process.argv[1],{recursive:true,force:true})'\'' "$staging"' EXIT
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
/usr/bin/plutil -insert CFBundleShortVersionString -string "1.0" "$info"
/usr/bin/plutil -insert CFBundleVersion -string "1" "$info"
/usr/bin/plutil -insert LSUIElement -bool true "$info"
/usr/bin/plutil -insert BotTalksNode -string "$node_bin" "$info"
/usr/bin/plutil -insert BotTalksEntry -string "$entry" "$info"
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
/usr/bin/ditto "$bundle" "$app"
/bin/cp "$launch_file" "$agent"
/bin/launchctl bootstrap "$session" "$agent"
