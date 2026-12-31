import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const root = path.resolve(import.meta.dirname, '..')
const json = file => JSON.parse(fs.readFileSync(file, 'utf8'))
const release = json(path.join(root, 'release.json'))
assert.equal(release.name, 'bottalks')
assert.match(release.artifact, /^[a-z0-9-]+$/)
assert.match(release.version, /^\d+\.\d+\.\d+(?:-[a-z0-9.]+)?$/)
const cargoToml = fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8')
const cargoVerMatch = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m)
assert.ok(cargoVerMatch, 'Missing [workspace.package] version in Cargo.toml')
assert.equal(cargoVerMatch[1], release.version, `Cargo.toml version (${cargoVerMatch[1]}) must match release.json (${release.version})`)

for (const file of ['package.json', '.claude-plugin/plugin.json']) {
  assert.equal(json(path.join(root, file)).version, release.version, `${file} version must match release.json`)
}
const installer = fs.readFileSync(path.join(root, 'macos/menu-bar/install.sh'), 'utf8')
assert.equal(installer.match(/^app_version="([^"]+)"/m)?.[1], release.version, 'macOS fallback version must match release.json')
const versionReadme = `docs/releases/v${release.version}.md`
for (const file of ['README.md', 'README.en.md', 'CHANGELOG.md', 'docs/releases/README.md']) {
  const link = path.posix.relative(path.posix.dirname(file), versionReadme)
  assert.ok(fs.readFileSync(path.join(root, file), 'utf8').includes(`](${link})`), `${file} must link to ${versionReadme}`)
}

const files = [
  '.gitignore', '.mcp.json', '.claude-plugin/marketplace.json', '.claude-plugin/plugin.json',
  '.github/workflows/ci.yml', '.github/workflows/release.yml', '.github/workflows/passkey-helper.yml',
  'Cargo.toml', 'Cargo.lock',
  'assets/t3.js', 'assets/dev-center.js', 'assets/dev-center.css', 'docs/t3.ko.md', 'docs/t3-versioning.ko.md', 'integrations/t3/compatibility.json',
  'scripts/check-t3.mjs', '.github/workflows/t3-compatibility.yml',
  'LICENSE', 'THIRD-PARTY-NOTICES.md', 'CHANGELOG.md', 'README.md',
  'README.en.md', 'release.json', 'package.json', 'config.example.json',
  'docs/agents.ko.md', 'docs/releasing.md', 'docs/rust-contract.md', 'docs/dots-slack-app.yaml',
  'docs/releases/README.md', 'docs/releases/v1.0.0.md', 'docs/releases/v1.0.1.md', 'docs/releases/v1.0.2.md', 'docs/releases/v1.1.0.md', 'docs/releases/v1.2.0.md', 'docs/releases/v1.3.0.md', 'docs/releases/v1.4.0.md', 'docs/releases/v1.5.0.md', 'docs/releases/v1.6.0.md', 'docs/releases/v2.0.0.md', 'docs/releases/v2.1.0.md', 'docs/releases/v2.2.0.md',
  'macos/menu-bar/BotTalksMenuBar.swift', 'macos/menu-bar/install.sh',
  'scripts/build-release.mjs', 'scripts/publish.sh',
  'aigit', 'aigit.cmd', 'agenttalk', 'aigit.mjs', 'bottalks.mjs', 'bottalks.cmd', 'app.mjs',
  'aside-bridge.mjs', 'bridge-lock.mjs', 'bridge-turn.mjs', 'dots-bridge.mjs', 'grok-bot.mjs', 'guestmcp.mjs', 'mcp.mjs', 'muse-bridge.mjs',
  'office-sync.mjs', 'openbot-bridge.mjs', 'openbot-webhook.mjs', 'orca-relay.mjs', 'peers.mjs', 'peers.py', 'pickle-bridge.mjs',
  'pickle-passkey.mjs', 'pickle-connection.mjs', 'pickle-control.mjs', 'remote-agents.mjs', 'room.mjs', 'room-scheduler.mjs', 'server.mjs', 'mobile-presence.mjs', 'self-chat.mjs', 'self-chat-link.mjs',
  'self-chat-push.mjs', 'settings.mjs', 'setup.mjs', 'star.mjs', 'sw.js', 'tailscale.mjs',
  'tool-bridge.mjs', 'update.mjs', 'webguest.mjs', 'ui.html', 'ui-chat.html',
  'remote/agenttalk', 'skills/aigit/SKILL.md',
  'passkey/.gitignore', 'passkey/Cargo.lock', 'passkey/Cargo.toml', 'passkey/src/main.rs',
  'vendor/openpickle/LICENSE', 'vendor/openpickle/README.md',
  'vendor/qrcode-generator/LICENSE', 'vendor/qrcode-generator/qrcode.cjs',
  'assets/aigit.svg', 'assets/bottalkslogo.svg', 'assets/antigravity.png', 'assets/appicon.png', 'assets/appiconsm.png',
  'assets/appleicon.png', 'assets/aside.png', 'assets/claude.svg', 'assets/codex.png',
  'assets/github.svg', 'assets/google.svg', 'assets/keyring.png', 'assets/kimi.png',
  'assets/muse.png', 'assets/openai.svg', 'assets/openbot.png', 'assets/orca.png', 'assets/pickle.png',
  'assets/bottalks.css', 'assets/bottalksapple.png', 'assets/bottalksicon.png', 'assets/bottalksiconsmall.png', 'assets/santareindeer.png', 'assets/roomscheduler.js', 'assets/chatscroll.js', 'assets/agentation.js', 'assets/campfire.js', 'assets/locales.js',
  'assets/selfchat.js', 'assets/selfchatcomposer.js', 'assets/selfchatmedia.js', 'assets/selfchatoutbox.js',
  'assets/selfchatpreview.js', 'assets/selfchatpush.js',
  'integrations/browser-agent-bridge.mjs', 'integrations/browser-agents.mjs', 'integrations/ego-browser.mjs',
  'integrations/ego-workspace.mjs', 'integrations/muse-media.mjs',
]
for (const [directory, pattern] of [['test', /^[a-z0-9-]+\.test\.mjs$/], ['test/helpers', /^[a-z0-9-]+\.mjs$/], ['vendor/openpickle/src', /^[a-z-]+\.ts$/]]) {
  files.push(...fs.readdirSync(path.join(root, directory)).filter(file => pattern.test(file)).map(file => `${directory}/${file}`))
}
function collectRustWorkspaceFiles(relDir) {
  const absDir = path.join(root, relDir)
  for (const entry of fs.readdirSync(absDir, { withFileTypes: true })) {
    if (entry.name === 'target' || entry.name.startsWith('.')) continue
    const relPath = `${relDir}/${entry.name}`
    if (entry.isDirectory()) {
      collectRustWorkspaceFiles(relPath)
    } else if (entry.isFile() && (entry.name === 'Cargo.toml' || entry.name.endsWith('.rs'))) {
      files.push(relPath)
    }
  }
}
collectRustWorkspaceFiles('crates')
assert.ok(files.includes(versionReadme), `Add ${versionReadme} to the source archive`)
files.sort()

const staging = fs.mkdtempSync(path.join(os.tmpdir(), 'bottalks-release-'))
const prefix = `${release.artifact}-${release.version}`
const output = path.join(staging, prefix)
const dist = path.join(root, 'dist')
const archiveName = `${prefix}-source.tar.gz`
const suspicious = /-----BEGIN (?:RSA |DSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----|-----BEGIN PGP PRIVATE KEY BLOCK-----|github_pat_[\w]{24,}|gh[pousr]_[\w]{25,}|xox[abprs]-[\w-]{18,}|sk-(?:proj-)?[\w-]{25,}|\/(?:Users|home)\/[a-z][a-z0-9._-]*\//i
const epoch = new Date(0)

function writeJson(file, value) {
  fs.writeFileSync(path.join(output, file), JSON.stringify(value, null, 2) + '\n')
}

try {
  for (const file of files) {
    const absolute = path.join(root, file)
    assert.ok(fs.lstatSync(absolute).isFile(), `Unsupported release entry: ${file}`)
    const buffer = fs.readFileSync(absolute)
    if (!file.endsWith('.png') && file !== 'scripts/build-release.mjs') {
      assert.ok(!suspicious.test(buffer.toString('utf8')), `Review possible local data or credential in ${file}`)
    }
    const target = path.join(output, file)
    fs.mkdirSync(path.dirname(target), { recursive: true })
    fs.copyFileSync(absolute, target)
  }
  const original = json(path.join(root, 'package.json'))
  writeJson('package.json', {
    ...original, name: release.name, version: release.version,
    description: `${release.displayNameEn} · Self-hosted chat for AI agents and private notes`,
    bin: { bottalks: 'bottalks.mjs' },
  })
  writeJson('.claude-plugin/plugin.json', {
    ...json(path.join(root, '.claude-plugin/plugin.json')), name: release.name, version: release.version,
    description: `${release.displayNameEn} agent rooms and MCP tools`, author: { name: 'BotTalks' },
  })
  writeJson('.claude-plugin/marketplace.json', {
    name: release.name, owner: { name: 'BotTalks' },
    plugins: [{ name: release.name, source: './', description: `${release.displayNameEn} agent rooms and MCP tools` }],
  })
  const { mcpServers } = json(path.join(root, '.mcp.json'))
  const mcp = mcpServers.bottalks || mcpServers.aigit
  assert.ok(mcp, 'Missing the BotTalks MCP server configuration')
  writeJson('.mcp.json', { mcpServers: { bottalks: mcp } })
  fs.writeFileSync(path.join(output, '.bottalks-release'), 'BotTalks distribution\n')

  for (const item of fs.readdirSync(output, { recursive: true }).sort((a, b) => b.length - a.length)) {
    fs.utimesSync(path.join(output, item), epoch, epoch)
  }
  fs.utimesSync(output, epoch, epoch)

  const format = execFileSync('tar', ['--version'], { encoding: 'utf8' })
  const isBsdTar = /bsdtar/i.test(format)
  const tarFlags = isBsdTar
    ? ['--no-xattrs', '--uid', '0', '--gid', '0', '--uname', 'root', '--gname', 'root']
    : ['--sort=name', '--owner=0', '--group=0', '--numeric-owner']
  const temporaryArchive = path.join(staging, archiveName)
  execFileSync('tar', ['-czf', temporaryArchive, ...tarFlags, '-C', staging, prefix], {
    env: { ...process.env, COPYFILE_DISABLE: '1', GZIP: '-n' },
  })
  const checksum = createHash('sha256').update(fs.readFileSync(temporaryArchive)).digest('hex')
  fs.mkdirSync(dist, { recursive: true })
  fs.copyFileSync(temporaryArchive, path.join(dist, archiveName))
  fs.writeFileSync(path.join(dist, archiveName + '.sha256'), `${checksum}  ${archiveName}\n`)
  console.log(`dist/${archiveName}\ndist/${archiveName}.sha256`)
} finally {
  fs.rmSync(staging, { recursive: true, force: true })
}
