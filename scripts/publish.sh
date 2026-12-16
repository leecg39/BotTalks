#!/bin/sh
# Build the local BotTalks source archive and checksum.
set -eu
cd "$(dirname "$0")/.."
exec node scripts/build-release.mjs
