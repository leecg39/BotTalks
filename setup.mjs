import { BROWSER_AGENTS } from './integrations/browser-agents.mjs'
import { ensureBrowserWorkspace } from './integrations/ego-workspace.mjs'
// 에이지트 설치·연결(12-01 배포판). 터미널 명령(aigit setup …)과 화면(설정 패널, 서버의 /api/setup)이 같은 함수를 쓴다.
//   aigit setup               서버를 로그인할 때 자동으로 뜨게 등록하고 지금 띄운다(설정 파일이 없으면 만든다)
//   aigit connect <이름>       muse | aside | pickle | dots — 준비물을 확인하고(로그인 등) 그 다리를 자동 실행에 등록한다
//                             claude | codex | antigravity | gemini | cursor | kimi — 그 도구에 에이지트 MCP를 붙인다
//   aigit disconnect <이름>    그 다리·도구만 뺀다(기록·로그인은 남긴다)
//   aigit status              서버·다리·도구·준비물 상태
//   aigit uninstall           서버와 모든 다리를 자동 실행에서 뺀다(대화 기록·설정은 ~/.agenttalk에 남긴다)
// 자동 실행: 맥 launchd(~/Library/LaunchAgents), 윈도우 시작프로그램 폴더의 숨은 실행 스크립트(관리자 권한·콘솔 창 없음), 리눅스 systemd --user.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawn, spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { DIR, HOME, settings, PORT, BOTTALKS_DISTRIBUTION } from './settings.mjs'
import { bridgePid } from './bridge-lock.mjs'
import { openBotStore, testOpenBotWebhook } from './openbot-webhook.mjs'
import { readOpenBotConnection } from './openbot-bridge.mjs'
import { readGrokBotInfo } from './grok-bot.mjs'
import { webStore } from './webguest.mjs'
import { pickleSessionAvailable, readPickleConnectionStatus } from './pickle-connection.mjs'

const NODE = process.execPath
const toolID = BOTTALKS_DISTRIBUTION ? 'bottalks' : 'aigit'
const pluginID = toolID + '@' + toolID
const toolEnv = client => ({ AIGIT_CLIENT: client, ...(BOTTALKS_DISTRIBUTION ? { BOTTALKS_DISTRIBUTION: '1', AGENTTALK_HOME: HOME, AGENTTALK_PORT: String(PORT) } : {}) })
const envArgs = (flag, client) => Object.entries(toolEnv(client)).flatMap(([name, value]) => [flag, name + '=' + value])
const WIN = process.platform === 'win32', MAC = process.platform === 'darwin'
// Windows에서 Claude Code·Codex·Gemini 등을 찾는 폴더: PATH에 더해 네이티브 설치(.local\bin)·npm 전역·winget 심(WindowsApps)·Programs. 날짜 2026-12-02: 윈도우에서 claude·codex가 「설치 안 됨」으로 떠 연결이 안 되던 것 고침
const WIN_DIRS = () => [path.join(os.homedir(), '.local', 'bin'), path.join(process.env.APPDATA || '', 'npm'), path.join(process.env.LOCALAPPDATA || '', 'Microsoft', 'WindowsApps'), path.join(process.env.LOCALAPPDATA || '', 'Programs', 'claude'), path.join(process.env.LOCALAPPDATA || '', 'Programs', 'codex')].filter(Boolean)
function npmPrefixBins() {
  const home = os.homedir(), dirs = []
  if (process.env.npm_config_prefix) dirs.push(path.join(process.env.npm_config_prefix, 'bin'))
  try {
    for (const line of fs.readFileSync(path.join(home, '.npmrc'), 'utf8').split(/\r?\n/)) {
      const m = /^\s*prefix\s*=\s*(.+?)\s*$/.exec(line)
      if (!m) continue
      let p = m[1].replace(/^['"]|['"]$/g, '')
      if (p === '~') p = home
      else if (p.startsWith('~/')) p = path.join(home, p.slice(2))
      if (p) dirs.push(path.join(p, 'bin'))
    }
  } catch {}
  return dirs
}
// macOS/Linux launchd·systemd는 사용자 셸 PATH를 받지 않으므로 흔한 사용자·패키지 관리자 bin 경로를 함께 살핀다
function unixDirs() {
  const home = os.homedir(), nvmDirs = []
  try {
    const base = path.join(home, '.nvm/versions/node')
    for (const name of fs.readdirSync(base).sort().reverse()) nvmDirs.push(path.join(base, name, 'bin'))
  } catch {}
  return [
    path.join(home, '.local/bin'),
    path.join(home, 'bin'),
    ...npmPrefixBins(),
    path.join(home, '.npm-global/bin'),
    path.join(home, '.npm/bin'),
    path.join(home, '.npm-packages/bin'),
    ...(MAC ? [path.join(home, 'Library/pnpm')] : []),
    path.join(home, '.local/share/pnpm'),
    path.join(home, '.bun/bin'),
    path.join(home, '.volta/bin'),
    path.join(home, '.asdf/shims'),
    path.join(home, '.local/share/mise/shims'),
    path.join(home, '.kimi-code/bin'),
    path.join(home, 'homebrew/bin'),
    path.join(home, '.nvm/current/bin'),
    ...nvmDirs,
    '/opt/homebrew/bin',
    '/usr/local/bin',
    '/usr/bin',
  ]
}
export const SERVICES = {
  server: { file: 'server.mjs', args: [], label: '대화방 서버' },
  muse: { file: 'muse-bridge.mjs', args: ['run'], label: '뮤즈' },
  aside: { file: 'aside-bridge.mjs', args: ['run'], label: 'Aside' },
  openbot: { file: 'openbot-bridge.mjs', args: ['run'], label: 'OpenBot' },
  pickle: { file: 'pickle-bridge.mjs', args: ['run'], label: '피클' },
  dots: { file: 'dots-bridge.mjs', args: ['run'], label: 'Dots' },
  ...(MAC ? { 'ego-workspace': { file: 'integrations/ego-workspace.mjs', args: ['watch'], label: 'Ego Browser 자동 재연결' } } : {}),
  ...Object.fromEntries(Object.entries(BROWSER_AGENTS).map(([id, { label }]) =>
    [id, { file: 'integrations/browser-agent-bridge.mjs', args: ['run', id], label }])),
  toolbridge: { file: 'tool-bridge.mjs', args: ['run'], pidFile: 'tool-bridge.pid', label: '도구 다리' },   // Claude Code·Codex·Gemini를 초대 목록에 띄우고 차례마다 돌린다(12-02)
}
const prefix = () => settings().servicePrefix || 'com.aigit.'   // 서비스 이름 앞부분(만든 사람 PC는 옛 이름 com.lean.agenttalk- 를 설정으로 씀)
const label = (k) => prefix() + (k === 'server' ? 'server' : k + '-bridge')

// ---- 준비물 ----
function which(cmd) {
  const extra = WIN ? WIN_DIRS() : unixDirs()
  for (const d of [...new Set([...(process.env.PATH || '').split(path.delimiter), ...extra].filter(Boolean))]) {
    for (const f of WIN ? [cmd + '.exe', cmd + '.cmd', cmd + '.bat'] : [cmd]) { const p = path.join(d, f); try { fs.accessSync(p, fs.constants.X_OK); if (fs.statSync(p).isFile()) return p } catch {} }
  }
  return null
}
// 윈도우의 .cmd(npm으로 깐 codex·gemini 등)는 셸 없이 못 띄운다(검수 중간 2). 인자는 큰따옴표로 묶어 넘긴다
function exec(bin, args, opt = {}) {
  if (WIN && /\.(cmd|bat)$/i.test(bin)) return spawnSync(`"${bin}" ${args.map((a) => `"${String(a).replace(/"/g, '""')}"`).join(' ')}`, { ...opt, shell: true, windowsHide: true })
  return spawnSync(bin, args, { ...opt, windowsHide: true })
}
export const nodeOk = () => { const [a, b] = process.versions.node.split('.').map(Number); return a > 22 || (a === 22 && b >= 18) }   // 피클 연결 코드(.ts)를 그대로 읽으려면 22.18 이상
export function asideState() {
  const bin = process.env.ASIDE_BIN || which('aside')
  if (!bin) return { ok: false, need: 'install', why: 'Aside 브라우저와 명령줄 도구가 필요합니다(https://aside.com, Aside 설정에서 CLI 설치).' }
  const r = exec(bin, ['session', 'list'], { encoding: 'utf8', timeout: 20000 })
  if (r.status !== 0) return { ok: false, bin, need: 'login', why: 'Aside 명령줄 로그인이 필요합니다. 터미널에서 aside login 을 실행한 뒤 Aside 앱 설정 > 계정 > 기기에서 확인해 주세요.' }
  return { ok: true, bin }
}
function browserState(service) {
  const bin = process.env.EGO_BROWSER_BIN || which('ego-browser')
  if (!bin) return { ok: false, need: 'install', why: 'Ego Browser CLI가 필요합니다.' }
  const configured = fs.existsSync(path.join(HOME, service + '-ego.json'))
  return {
    ok: true,
    bin,
    configured,
    why: configured ? null : '연결을 누르면 Ego Browser에서 자동으로 탭을 열고 연결합니다.',
  }
}
export const pickleLogged = () => pickleSessionAvailable(HOME)
export const dotsReady = () => { try { return !!JSON.parse(fs.readFileSync(path.join(HOME, 'dots.json'), 'utf8')).channel } catch { return false } }
export function openbotLocalState() {
  const conn = readOpenBotConnection()
  if (!conn) return { ok: false, need: 'local_scripts', why: 'OpenBot 앱을 켜고 에이전트 설정 › 권한에서 Local scripts를 켜 주세요.' }
  return { ok: true, url: conn.url }
}
export function openbotState() {
  const web = webStore(HOME)
  const c = web.read()
  const local = openbotLocalState()
  return {
    ...openBotStore(HOME).status(),
    webOn: !!c.on,
    webGuest: !!web.guests().find((g) => g.id === 'openbot'),
    localReady: local.ok,
    localConnected: installed('openbot'),
    localRunning: running('openbot'),
    localWhy: local.ok ? null : local.why,
  }
}
export function grokState() {
  const web = webStore(HOME)
  const c = web.read()
  const info = readGrokBotInfo()
  return {
    ...info,
    webOn: !!c.on,
    webGuest: !!web.guests().find((g) => g.id === 'grok'),
  }
}

// ---- 자동 실행 등록 ----
const envPath = () => {
  const bins = ['aside', 'ego-browser', ...Object.values(TOOLS).map((t) => t.bin).filter(Boolean)]
  const foundDirs = bins.map((c) => which(c)).filter(Boolean).map((bin) => path.dirname(bin))
  const base = WIN
    ? [...WIN_DIRS(), process.env.PATH || '']
    : [path.join(os.homedir(), '.local/bin'), path.join(os.homedir(), 'bin'), ...npmPrefixBins(), '/opt/homebrew/bin', '/usr/local/bin', '/usr/bin', '/bin', '/usr/sbin', '/sbin']
  return [...new Set([path.dirname(NODE), ...foundDirs, ...base].filter((d) => d && d !== '.'))].join(path.delimiter)   // 검수 낮음 1: 현재 폴더(.)는 넣지 않음
}
function extraEnv() {
  const env = Object.fromEntries(['AGENTTALK_HOME', 'AGENTTALK_PORT', 'ASIDE_BIN', 'EGO_BROWSER_BIN', 'OPENBOT_AUTOMATION_DIR', 'BOTTALKS_DISTRIBUTION'].filter((name) => process.env[name]).map((name) => [name, process.env[name]]))
  // Login services can inherit a different home directory from the installer.
  return BOTTALKS_DISTRIBUTION ? { ...env, AGENTTALK_HOME: HOME, AGENTTALK_PORT: String(PORT) } : env
}
const plistPath = (k) => path.join(os.homedir(), 'Library/LaunchAgents', label(k) + '.plist')
const unitPath = (k) => path.join(os.homedir(), '.config/systemd/user', label(k) + '.service')
const startupDir = () => path.join(process.env.APPDATA || path.join(os.homedir(), 'AppData/Roaming'), 'Microsoft/Windows/Start Menu/Programs/Startup')
const vbsPath = (k) => path.join(startupDir(), `${label(k)}.vbs`)
const xml = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
const sd = (s) => `"${String(s).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/%/g, '%%').replace(/\$/g, '$$$$')}"`   // systemd 값(검수 낮음 2)
const assertNoControl = (val, labelName) => {
  if (/[\r\n\0]/.test(String(val))) throw new Error(`${labelName}에 제어 문자가 포함되어 서비스 등록을 거부했습니다.`)
}
function install(k) {
  const s = SERVICES[k], argv = [NODE, path.join(DIR, s.file), ...s.args], log = path.join(HOME, `${k === 'server' ? 'server' : k + '-bridge'}.out`)
  const svcLabel = label(k), pathEnv = envPath()
  assertNoControl(svcLabel, '서비스 이름')
  if (/[\\/]|\.\./.test(svcLabel)) throw new Error('서비스 이름에 허용되지 않은 문자가 포함되어 있습니다.')
  assertNoControl(pathEnv, 'PATH')
  assertNoControl(DIR, '작업 폴더')
  assertNoControl(log, '로그 경로')
  for (const a of argv) assertNoControl(a, '실행 인자')
  const extras = extraEnv()
  for (const [n, v] of Object.entries(extras)) {
    assertNoControl(n, '환경 변수 이름')
    assertNoControl(v, `환경 변수 ${n}`)
  }
  fs.mkdirSync(HOME, { recursive: true, mode: 0o700 })
  if (MAC) {
    const p = plistPath(k); fs.mkdirSync(path.dirname(p), { recursive: true })
    // 서버는 이미 다른 서버가 포트를 쓰면 0으로 끝난다 → 그때는 다시 띄우지 않음. 실패(0이 아닌 끝)일 때만 다시 띄운다
    fs.writeFileSync(p, `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
 <key>Label</key><string>${xml(svcLabel)}</string>
 <key>ProgramArguments</key><array>${argv.map((a) => `<string>${xml(a)}</string>`).join('')}</array>
 <key>WorkingDirectory</key><string>${xml(DIR)}</string>
 <key>EnvironmentVariables</key><dict><key>PATH</key><string>${xml(pathEnv)}</string>${Object.entries(extras).map(([n, v]) => `<key>${xml(n)}</key><string>${xml(v)}</string>`).join('')}</dict>
 <key>RunAtLoad</key><true/>
 <key>KeepAlive</key>${k === 'server' ? '<dict><key>SuccessfulExit</key><false/></dict>' : '<true/>'}
 <key>ThrottleInterval</key><integer>30</integer>
 <key>StandardOutPath</key><string>${xml(log)}</string>
 <key>StandardErrorPath</key><string>${xml(log)}</string>
</dict></plist>
`)
    const uid = process.getuid()
    spawnSync('launchctl', ['bootout', `gui/${uid}/${svcLabel}`], { stdio: 'ignore' })
    const r = spawnSync('launchctl', ['bootstrap', `gui/${uid}`, p], { encoding: 'utf8' })
    if (r.status !== 0) throw new Error(`${s.label} 자동 실행 등록 실패: ${(r.stderr || '').trim()}`)
  } else if (WIN) {   // 검수 중간 3: 작업 스케줄러(관리자 권한·콘솔 창) 대신 시작프로그램 폴더의 숨은 실행
    fs.mkdirSync(startupDir(), { recursive: true })
    const q = (a) => `""${String(a).replace(/"/g, '""')}""`, env = Object.entries(extras).map(([n, v]) => `sh.Environment("Process")("${n}") = "${String(v).replace(/"/g, '""')}"\r\n`).join('')
    // Windows Script Host uses the BOM to read non-ASCII profile and installation paths.
    fs.writeFileSync(vbsPath(k), `\uFEFFSet sh = CreateObject("WScript.Shell")\r\n${env}sh.CurrentDirectory = "${DIR.replace(/"/g, '""')}"\r\nsh.Run "${argv.map(q).join(' ')}", 0, False\r\n`, 'utf16le')
    remove(k, { keepFile: true })
    spawnSync('wscript', [vbsPath(k)], { stdio: 'ignore', windowsHide: true })
  } else {
    const p = unitPath(k); fs.mkdirSync(path.dirname(p), { recursive: true })
    fs.writeFileSync(p, `[Unit]\nDescription=BotTalks ${k}\n\n[Service]\nExecStart=${argv.map(sd).join(' ')}\nWorkingDirectory=${sd(DIR)}\nEnvironment=${sd('PATH=' + pathEnv)}\n${Object.entries(extras).map(([n, v]) => `Environment=${sd(n + '=' + v)}\n`).join('')}Restart=on-failure\nRestartSec=30\n\n[Install]\nWantedBy=default.target\n`)
    spawnSync('systemctl', ['--user', 'daemon-reload'], { stdio: 'ignore' })
    const r = spawnSync('systemctl', ['--user', 'enable', '--now', svcLabel], { encoding: 'utf8' })
    if (r.status !== 0) throw new Error(`${s.label} systemd 등록 실패: ${(r.stderr || '').trim()}`)
  }
}
function remove(k, { keepFile = false } = {}) {
  if (MAC) { spawnSync('launchctl', ['bootout', `gui/${process.getuid()}/${label(k)}`], { stdio: 'ignore' }); fs.rmSync(plistPath(k), { force: true }) }
  else if (WIN) {
    const pid = livePid(k, { sure: true })   // 돌고 있는 것은 pid 파일로 끈다. 그 번호가 우리 것이 확실할 때만
    try { if (pid) process.kill(pid) } catch {}
    if (!keepFile) fs.rmSync(vbsPath(k), { force: true })
  } else { spawnSync('systemctl', ['--user', 'disable', '--now', label(k)], { stdio: 'ignore' }); fs.rmSync(unitPath(k), { force: true }) }
}
export function installed(k) { return fs.existsSync(MAC ? plistPath(k) : WIN ? vbsPath(k) : unitPath(k)) }
const livePid = (k, opts) => bridgePid(path.join(HOME, SERVICES[k].pidFile || (k === 'server' ? 'server.pid' : `${k}-bridge.pid`)), [path.basename(SERVICES[k].file), ...SERVICES[k].args].join(' '), opts)
const running = (k) => !!livePid(k)
export async function hello() { try { const r = await fetch(`http://127.0.0.1:${PORT}/api/hello`, { signal: AbortSignal.timeout(2000) }); const j = await r.json(); return j.app === 'agenttalk' ? j : null } catch { return null } }
const serverUp = async () => !!(await hello())
async function waitServer() { for (let i = 0; i < 60; i++) { if (await serverUp()) return true; await new Promise((k) => setTimeout(k, 250)) } return false }
// 새 판으로 바뀐 뒤 자동 실행 중인 다리를 다시 띄운다(검수 중간 1: 다리는 옛 코드로 계속 돎)
function kick(k) { if (MAC) spawnSync('launchctl', ['kickstart', '-k', `gui/${process.getuid()}/${label(k)}`], { stdio: 'ignore' }); else if (WIN) { remove(k, { keepFile: true }); spawnSync('wscript', [vbsPath(k)], { stdio: 'ignore', windowsHide: true }) } else spawnSync('systemctl', ['--user', 'restart', label(k)], { stdio: 'ignore' }) }
function ensureBridge(k) { if (!installed(k)) install(k); else kick(k) }
// 업데이트 뒤(12-02): 다리들을 먼저 다시 띄우고, 서버는 마지막에. 서버가 자기 자신을 다시 띄우므로 떨어진 프로세스에 맡긴다
// 서버를 다시 띄우는 명령(자동 실행이 등록된 PC만). 업데이트 감시 프로세스도 이것으로 되돌린 판을 띄운다
export function serverRestartCmd() {
  if (!installed('server')) return null
  return MAC ? ['launchctl', 'kickstart', '-k', `gui/${process.getuid()}/${label('server')}`] : WIN ? ['wscript', vbsPath('server')] : ['systemctl', '--user', 'restart', label('server')]
}
export function restartAll() {
  restartBridges()
  const c = serverRestartCmd()
  if (!c) return setTimeout(() => process.exit(0), 300)   // 자동 실행이 없으면 다음에 도구가 부를 때 새 판으로 뜬다
  if (WIN) { spawn('cmd', ['/c', `timeout /t 2 /nobreak >nul & wscript "${vbsPath('server')}"`], { detached: true, stdio: 'ignore', windowsHide: true }).unref(); setTimeout(() => process.exit(0), 300) }
  else spawn(c[0], c.slice(1), { detached: true, stdio: 'ignore' }).unref()
}
export function restartBridges() {
  for (const k of ['ego-workspace', 'muse', ...Object.keys(BROWSER_AGENTS), 'aside', 'openbot', 'pickle', 'dots', 'toolbridge']) {
    if (!installed(k)) continue
    if (MAC) spawnSync('launchctl', ['kickstart', '-k', `gui/${process.getuid()}/${label(k)}`], { stdio: 'ignore' })
    else if (WIN) { remove(k, { keepFile: true }); spawnSync('wscript', [vbsPath(k)], { stdio: 'ignore', windowsHide: true }) }
    else spawnSync('systemctl', ['--user', 'restart', label(k)], { stdio: 'ignore' })
  }
}

// ---- 다른 도구에 MCP 붙이기 ----
const MCP = () => path.join(DIR, 'mcp.mjs')
// 설정 파일 고치기: 읽지 못하면(주석·끝 쉼표·깨짐) 건드리지 않고 멈춘다. 고치기 전에 원본을 옆에 남긴다(검수 높음 2)
function jsonEdit(f, fn) {
  let j = {}, mode = 0o600
  if (fs.existsSync(f)) {
    try { mode = fs.statSync(f).mode & 0o777 || 0o600 } catch {}
    const raw = fs.readFileSync(f, 'utf8')
    try { j = raw.trim() ? JSON.parse(raw) : {} } catch { throw new Error(`${f}를 읽지 못해 건드리지 않았습니다(주석이나 끝 쉼표가 있는 것 같습니다). 그 파일의 mcpServers에 ${toolID} 항목을 직접 넣어 주세요: command "${NODE}", args ["${MCP()}"]`) }
    const bak = f + '.bak-' + toolID
    fs.writeFileSync(bak, raw, { mode: 0o600 })
    if (!WIN) try { fs.chmodSync(bak, 0o600) } catch {}
  }
  fn(j); fs.mkdirSync(path.dirname(f), { recursive: true })
  const tmp = `${f}.tmp.${process.pid}`
  try {
    fs.writeFileSync(tmp, JSON.stringify(j, null, 2), { mode })
    if (!WIN) try { fs.chmodSync(tmp, mode) } catch {}
    fs.renameSync(tmp, f)
  } finally { fs.rmSync(tmp, { force: true }) }
}
export const TOOLS = {
  // Claude Code: 에이지트 플러그인(MCP 도구·쓰는 법)을 깐다. 공개 저장소에서 받고, 안 되면(오프라인 등) 이 프로그램 폴더를 마켓플레이스로 쓴다
  claude: { label: 'Claude Code', bin: 'claude', add: (b) => { let r = exec(b, ['plugin', 'marketplace', 'add', BOTTALKS_DISTRIBUTION ? DIR : 'beyondworks/aigit'], { encoding: 'utf8', timeout: 120000 }); if (r.status !== 0 && !/already/i.test(`${r.stdout}${r.stderr}`)) r = exec(b, ['plugin', 'marketplace', 'add', DIR], { encoding: 'utf8', timeout: 60000 }); return exec(b, ['plugin', 'install', pluginID], { encoding: 'utf8', timeout: 120000 }) }, del: (b) => exec(b, ['plugin', 'uninstall', pluginID], { encoding: 'utf8', timeout: 60000 }), has: (b) => (exec(b, ['plugin', 'list'], { encoding: 'utf8', timeout: 30000 }).stdout || '').includes(pluginID) },
  codex: { label: 'Codex', bin: 'codex', add: (b) => { exec(b, ['mcp', 'remove', toolID], { stdio: 'ignore' }); return exec(b, ['mcp', 'add', toolID, ...envArgs('--env', 'codex'), '--', NODE, MCP()], { encoding: 'utf8' }) }, del: (b) => exec(b, ['mcp', 'remove', toolID], { encoding: 'utf8' }), has: () => read(path.join(process.env.CODEX_HOME || path.join(os.homedir(), '.codex'), 'config.toml')).includes('[mcp_servers.' + toolID + ']') },
  antigravity: { label: 'Antigravity', bin: 'agy', add: (b) => { exec(b, ['mcp', 'remove', toolID], { stdio: 'ignore' }); return exec(b, ['mcp', 'add', ...envArgs('--env', 'antigravity'), toolID, NODE, MCP()], { encoding: 'utf8' }) }, del: (b) => exec(b, ['mcp', 'remove', toolID], { encoding: 'utf8' }), has: (b) => (value => new RegExp('\\b' + toolID + '\\b').test(value))(exec(b, ['mcp', 'list'], { encoding: 'utf8', timeout: 15000 }).stdout || '') },
  gemini: { label: 'Gemini CLI', bin: 'gemini', add: (b) => { exec(b, ['mcp', 'remove', '--scope', 'user', toolID], { stdio: 'ignore' }); return exec(b, ['mcp', 'add', '--scope', 'user', ...envArgs('-e', 'gemini'), toolID, NODE, MCP()], { encoding: 'utf8' }) }, del: (b) => exec(b, ['mcp', 'remove', '--scope', 'user', toolID], { encoding: 'utf8' }), has: () => read(path.join(os.homedir(), '.gemini/settings.json')).includes(JSON.stringify(toolID)) },
  cursor: { label: 'Cursor', file: () => path.join(os.homedir(), '.cursor/mcp.json'), client: 'cursor', app: MAC ? '/Applications/Cursor.app' : null },
  kimi: { label: 'Kimi Code', file: () => path.join(os.homedir(), '.kimi-code/mcp.json'), client: 'kimi', bin: 'kimi' },
}
const read = (f) => { try { return fs.readFileSync(f, 'utf8') } catch { return '' } }
function toolState(k) {
  const t = TOOLS[k]
  if (t.file) { const found = fs.existsSync(path.dirname(t.file())) || (t.app && fs.existsSync(t.app)) || (t.bin && !!which(t.bin)); let on = false; try { on = !!JSON.parse(read(t.file()) || '{}').mcpServers?.[toolID] } catch {} return { found: !!found, connected: on } }
  const b = which(t.bin); return { found: !!b, connected: !!b && !!t.has(b) }
}
function connectTool(k, on = true) {
  const t = TOOLS[k]
  if (t.file) { jsonEdit(t.file(), (j) => { j.mcpServers ??= {}; if (on) j.mcpServers[toolID] = { command: NODE, args: [MCP()], env: toolEnv(t.client) }; else delete j.mcpServers[toolID] }); return `${t.label}: ${on ? '봇톡스 도구를 붙였습니다. 그 앱을 다시 켜면 보입니다.' : '봇톡스 도구를 뺐습니다.'}` }
  const b = which(t.bin); if (!b) throw new Error(`${t.label}(${t.bin})를 찾지 못했습니다. 먼저 설치해 주세요.`)
  const r = on ? t.add(b) : t.del(b)
  if (r.status !== 0) throw new Error(`${t.label}: ${(r.stderr || r.stdout || r.error?.message || '실패').toString().trim().slice(0, 300)}`)
  return `${t.label}: ${on ? (k === 'claude' ? '봇톡스 플러그인을 깔았습니다. 새 세션부터 aigit_ 도구가 보입니다.' : '봇톡스 도구를 붙였습니다. 새 세션부터 aigit_ 도구가 보입니다.') : '봇톡스 도구를 뺐습니다.'}`
}

// 터미널에서 bottalks로 부를 수 있게: PATH에 있는 ~/.local/bin에 링크
function linkCli() {
  const command = BOTTALKS_DISTRIBUTION ? 'bottalks.mjs' : 'aigit'
  const entry = path.join(DIR, command)
  if (WIN) return BOTTALKS_DISTRIBUTION ? `터미널 명령: node "${entry}"` : `터미널 명령: "${path.join(DIR, 'aigit.cmd')}"`
  const bin = path.join(os.homedir(), '.local/bin'), name = BOTTALKS_DISTRIBUTION ? 'bottalks' : 'aigit', f = path.join(bin, name)
  try { if (fs.realpathSync(f) === fs.realpathSync(entry)) return '' } catch {}
  if (fs.existsSync(f) || !(process.env.PATH || '').split(path.delimiter).includes(bin)) return `터미널 명령: ${entry}`
  fs.mkdirSync(bin, { recursive: true }); fs.symlinkSync(entry, f); return `터미널에서 ${name} 명령을 쓸 수 있습니다(${f}).`
}

// ---- 동작(화면·터미널 공용, 결과 문장을 돌려주고 실패는 throw) ----
// inServer: 서버 안에서 부름(설정 패널). 이때는 지금 도는 서버를 내리지 않고 자동 실행만 등록한다
export async function setup({ inServer = false } = {}) {
  const out = []
  fs.mkdirSync(HOME, { recursive: true, mode: 0o700 })
  const cf = path.join(HOME, 'config.json')
  if (!fs.existsSync(cf)) { fs.writeFileSync(cf, fs.readFileSync(path.join(DIR, 'config.example.json')), { mode: 0o600 }); out.push(`설정 파일을 만들었습니다: ${cf}`) }
  if (!installed('server')) {
    const h = await hello()
    if (h && h.dir && path.resolve(h.dir) !== path.resolve(DIR)) out.push(`다른 자리(${h.dir})의 대화방 서버가 돌고 있어 그대로 둡니다.`)
    else {
      if (h?.pid && !inServer) { try { process.kill(h.pid) } catch {} for (let i = 0; i < 40 && await serverUp(); i++) await new Promise((k) => setTimeout(k, 100)) }   // 필요할 때 띄운 같은 자리 서버는 내리고 자동 실행으로 다시
      install('server'); out.push('대화방 서버가 로그인할 때 뜨게 등록했습니다.')
    }
  }
  if (!(await waitServer())) throw new Error(`대화방 서버가 뜨지 않았습니다: ${path.join(HOME, 'server.out')}`)
  const l = linkCli(); if (l) out.push(l)
  return out.join('\n')
}
export async function connect(k, { inServer = false, interactive = false } = {}) {
  if (TOOLS[k]) { const msg = connectTool(k)   // 도구는 MCP 경로만 적으면 됨(서버는 도구가 처음 부를 때 뜸)
    if (['claude', 'codex', 'gemini'].includes(k)) { if (!installed('server') && !inServer) await setup({ inServer }).catch(() => {}); ensureBridge('toolbridge') }   // 헤드리스 도구를 연결하면 도구 다리를 켠다(초대 목록에 뜨고 차례마다 돌린다)
    return msg }
  if (!SERVICES[k] || k === 'server') throw new Error(`연결할 수 있는 것: muse, aside, openbot, pickle, ${Object.keys(TOOLS).join(', ')}`)
  const pre = installed('server') ? '' : await setup({ inServer })
  if (k === 'muse' || Object.hasOwn(BROWSER_AGENTS, k)) {
    const state = browserState(k)
    if (!state.ok) throw new Error(state.why)
    await ensureBrowserWorkspace(k, { binPath: state.bin })
    if (MAC) ensureBridge('ego-workspace')
  }
  if (k === 'aside') { const aside = asideState(); if (!aside.ok) throw new Error(aside.why) }
  if (k === 'openbot') { const ob = openbotLocalState(); if (!ob.ok) throw new Error(ob.why) }
  if (k === 'dots' && !dotsReady()) throw new Error('설정 화면의 Dots에서 슬랙 토큰을 넣고 닷과의 DM을 먼저 골라 주세요.')
  if (k === 'pickle') {
    if (!nodeOk()) throw new Error(`피클 연결에는 Node 22.18 이상이 필요합니다(지금 ${process.versions.node}).`)
    if (!pickleLogged()) {
      if (!interactive) throw new Error('피클 로그인이 먼저 필요합니다.')
      const r = spawnSync(NODE, [path.join(DIR, 'pickle-bridge.mjs'), 'login'], { stdio: 'inherit' })
      if (r.status !== 0 || !pickleLogged()) throw new Error('피클 로그인을 마치지 못했습니다.')
    }
  }
  install(k)
  const egoHint = k === 'muse'
    ? ' 열린 Ego Browser의 muse.ai 탭에 로그인되어 있으면 바로 대화하며, 앱을 다시 켜도 자동으로 재연결됩니다.'
    : k === 'dots-ego'
      ? ' 열린 Ego Browser의 ChatGPT Dots 탭에 로그인되어 있으면 바로 대화하며, 앱을 다시 켜도 자동으로 재연결됩니다.'
      : Object.hasOwn(BROWSER_AGENTS, k)
        ? ' 열린 Ego Browser 탭에 로그인되어 있으면 바로 대화하며, 앱을 다시 켜도 자동으로 재연결됩니다.'
        : ''
  return [pre, `${SERVICES[k].label}를 연결했습니다.${egoHint}`].filter(Boolean).join('\n')
}
export function disconnect(k) {
  if (TOOLS[k]) { const msg = connectTool(k, false); if (['claude', 'codex', 'gemini'].includes(k) && !['claude', 'codex', 'gemini'].some((t) => t !== k && which(TOOLS[t].bin)) && installed('toolbridge')) remove('toolbridge'); return msg }
  if (!SERVICES[k] || k === 'server') throw new Error('뺄 수 있는 것: muse, aside, openbot, pickle, ' + Object.keys(TOOLS).join(', '))
  remove(k)
  if (MAC && (k === 'muse' || Object.hasOwn(BROWSER_AGENTS, k)) && !['muse', ...Object.keys(BROWSER_AGENTS)].some((b) => b !== k && installed(b)) && installed('ego-workspace')) {
    remove('ego-workspace')
  }
  return `${SERVICES[k].label} 연결을 뺐습니다.`
}
export async function statusData() {
  const h = await hello()
  const states = {
    pickle: { ok: nodeOk() && pickleLogged(), need: !nodeOk() ? 'node' : pickleLogged() ? null : 'login', why: nodeOk() ? null : `Node 22.18 이상 필요(지금 ${process.versions.node})` },
    muse: browserState('muse'),
    ...(MAC ? { 'ego-workspace': { ok: fs.existsSync(path.join(HOME, 'ego-workspace.json')) } } : {}),
    ...Object.fromEntries(Object.keys(BROWSER_AGENTS).map(id => [id, browserState(id)])),
    aside: asideState(),
    dots: { ok: dotsReady(), need: dotsReady() ? null : 'token' },
  }
  return {
    server: { up: !!h, autostart: installed('server'), dir: DIR, version: h?.version || null },
    agents: Object.fromEntries(Object.entries(states).map(([k, state]) => [k, {
      label: SERVICES[k].label, connected: installed(k), running: running(k),
      ready: state.ok, need: state.need || null, why: state.why || null,
      ...(k === 'pickle' ? readPickleConnectionStatus(HOME) || {} : {}),
    }])),
    tools: Object.fromEntries(Object.keys(TOOLS).map((k) => [k, { label: TOOLS[k].label, ...toolState(k) }])),
    openbot: openbotState(),
    grok: grokState(),
    node: process.versions.node, platform: process.platform, config: path.join(HOME, 'config.json'),
  }
}
export function uninstall() { for (const k of Object.keys(SERVICES)) remove(k); return `자동 실행을 모두 뺐습니다. 대화 기록과 설정은 ${HOME}에 남아 있습니다.` }

// ---- 터미널 ----
// 설치(aigit setup) 끝에 한 번만: GitHub 별을 눌러 줄지 묻는다. 「y」일 때만 누른다(12-02)
async function askStar() {
  if (BOTTALKS_DISTRIBUTION) return
  const St = await import('./star.mjs'); if (St.asked() || !process.stdin.isTTY) return
  const rl = (await import('node:readline/promises')).createInterface({ input: process.stdin, output: process.stdout })
  const a = (await rl.question(`\n봇톡스가 마음에 드시면 GitHub에서 별(★)을 눌러 주실래요? 내 GitHub 계정으로 ${St.URL} 에 별을 누릅니다. [y/N] `)).trim().toLowerCase(); rl.close()
  const r = await St.answer(a === 'y' || a === 'yes' || a === 'ㅛ')
  console.log(r.starred ? '별을 눌렀습니다. 고맙습니다!' : r.url ? `GitHub CLI(gh)로 누르지 못했습니다. 여기서 직접 눌러 주세요: ${r.url}` : '알겠습니다. 다시 묻지 않습니다.')
}
export async function configureOpenBot(args = []) {
  const store = openBotStore(HOME)
  const [sub] = args
  if (!sub || sub === '-h' || sub === '--help') {
    throw new Error('사용법: bottalks configure-openbot <웹훅 URL> [--event-type <종류>] | test | remove')
  }
  if (sub === 'remove') {
    store.clear()
    console.log('OpenBot 웹훅 설정을 지웠습니다.')
    return
  }
  if (sub === 'test') {
    const cfg = store.read()
    if (!cfg) throw new Error('저장된 OpenBot 웹훅 설정이 없습니다. 먼저 웹훅 주소와 비밀키를 설정해 주세요.')
    const res = await testOpenBotWebhook(cfg)
    if (!res.ok) throw new Error(res.message)
    console.log(`${res.message} (HTTP ${res.status}, ${res.deliveryId})`)
    return
  }
  let url = null
  let eventType
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--event-type') { eventType = args[++i]; continue }
    if (args[i].startsWith('--event-type=')) { eventType = args[i].slice('--event-type='.length); continue }
    if (!url && !args[i].startsWith('-')) { url = args[i]; continue }
    throw new Error(`알 수 없는 옵션: ${args[i]}`)
  }
  if (!url) throw new Error('OpenBot 웹훅 URL을 넣어 주세요.')
  let secret = process.env.OPENBOT_WEBHOOK_SECRET || ''
  const existing = store.read()
  if (!secret && process.stdin.isTTY) {
    const rl = (await import('node:readline/promises')).createInterface({ input: process.stdin, output: process.stdout })
    try {
      const prompt = existing?.secret
        ? 'OpenBot Webhook Signing secret (비우면 기존 비밀키 유지): '
        : 'OpenBot Webhook Signing secret: '
      secret = (await rl.question(prompt)).trim()
    } finally {
      rl.close()
    }
  }
  const st = store.save({ url, secret, ...(eventType !== undefined ? { eventType } : {}) })
  console.log(`OpenBot 웹훅을 저장했습니다: ${st.url} (${st.eventType})`)
}
export async function run(a) {
  const [c, k] = a, say = (t) => t && console.log(t)
  try {
    if (c === 'setup') { say(await setup()); return askStar() }
    if (c === 'connect') return say(await connect(k, { interactive: true }))
    if (c === 'disconnect') return say(disconnect(k))
    if (c === 'uninstall') return say(uninstall())
    if (c === 'configure-openbot') return await configureOpenBot(a.slice(1))
    if (c === 'status') {
      const s = await statusData()
      say(`대화방 서버: ${s.server.up ? '켜짐' : '꺼짐'}${s.server.autostart ? ' · 자동 실행 등록됨' : ''} · 프로그램 위치 ${s.server.dir}`)
      for (const x of Object.values(s.agents)) say(`${x.label}: ${x.connected ? '연결됨' : '연결 안 됨'} · ${x.running ? '돌고 있음' : '멈춤'}${x.why ? ' · ' + x.why : x.need === 'login' ? ' · 로그인 필요' : ''}`)
      for (const x of Object.values(s.tools)) say(`${x.label}: ${x.connected ? '연결됨' : x.found ? '연결 안 됨' : '설치 안 됨'}`)
      const ob = s.openbot
      const obParts = []
      if (ob.localConnected) obParts.push(`로컬 연결됨 · ${ob.localRunning ? '돌고 있음' : '멈춤'}`)
      else if (ob.localReady) obParts.push('로컬 연결 가능')
      if (ob.configured && ob.webGuest && ob.webOn) obParts.push('웹 연결됨')
      else if (ob.configured) obParts.push('웹훅 설정됨')
      else if (ob.webGuest) obParts.push('웹 연결됨 · 웹훅 미설정')
      const obLabel = obParts.length ? obParts.join(' / ') : '연결 안 됨'
      say(`OpenBot: ${obLabel}${ob.url ? ' · ' + ob.url : ''}`)
      return say(`Node ${s.node} · 설정 ${s.config}`)
    }
  } catch (e) { console.error('봇톡스:', e.message); process.exit(1) }
}
if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  run(process.argv.slice(2))
}
