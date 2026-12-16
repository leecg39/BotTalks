// 오르카 알림 중계(12-02): 오르카는 「누가 보냈는지」를 아는 곳에서만 세션에 메시지를 보내게 한다.
// 대화방 서버가 오르카 밖(로그인 자동 실행·패널이 띄운 서버 등)에서 돌면 `orca orchestration send`가 no_active_sender_terminal로 거절된다.
// 그럴 때 오르카 안에 「AIGIT」 터미널을 하나 띄워 그 안에서 이 중계를 돌리고, 서버는 보낼 글을 우편함 폴더에 넣어 중계가 대신 보낸다.
//   node orca-relay.mjs     # 오르카 터미널 안에서(서버가 알아서 띄움)
import fs from 'node:fs'
import path from 'node:path'
import { spawn } from 'node:child_process'
import { HOME, DIR, settings } from './settings.mjs'

const BOX = path.join(HOME, 'orca-outbox'), BEAT = path.join(HOME, 'orca-relay.alive')
const sleep = (ms) => new Promise((k) => setTimeout(k, ms))
function run(cmd, args, ms = 30000) {
  return new Promise((ok) => {
    const c = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'] }); let out = '', err = ''
    const t = setTimeout(() => { c.kill(); ok({ code: -1, out, err: err + ' 시간 초과' }) }, ms)
    c.stdout.on('data', (d) => (out += d)); c.stderr.on('data', (d) => (err += d))
    c.on('error', (e) => { clearTimeout(t); ok({ code: -1, out, err: e.message }) }); c.on('close', (code) => { clearTimeout(t); ok({ code, out, err }) })
  })
}
const sendArgs = (j) => ['orchestration', 'send', '--to', j.to, '--subject', j.subject, '--body-file', j.bodyFile, '--type', j.type || 'handoff']
const relayAlive = () => { try { return Date.now() - Number(fs.readFileSync(BEAT, 'utf8')) < 15000 } catch { return false } }

let starting = 0
async function ensureRelay() {   // 중계 터미널이 없으면 오르카에 하나 띄운다(30초에 한 번만 시도)
  if (relayAlive() || Date.now() - starting < 30000) return
  starting = Date.now()
  const wt = settings().orcaRelayWorktree || 'active'
  const r = await run('orca', ['terminal', 'create', '--worktree', wt, '--title', 'AIGIT', '--command', `"${process.execPath}" "${path.join(DIR, 'orca-relay.mjs')}"`, '--json'], 30000)
  if (r.code !== 0) console.error(`오르카 중계 터미널을 띄우지 못함: ${(r.err || r.out).trim().slice(0, 300)}`)
}

// 서버가 부른다: 먼저 직접 보내 보고, 보낸 사람을 모른다고 거절되면 중계로 보낸다
export async function orcaSend(j) {
  if (!relayAlive()) {
    const d = await run('orca', sendArgs(j))
    if (d.code === 0) return d
    if (!/no_active_sender_terminal|session_caller/.test(d.err + d.out)) return d
    await ensureRelay()
  }
  fs.mkdirSync(BOX, { recursive: true, mode: 0o700 })
  const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`, f = path.join(BOX, id + '.json'), done = path.join(BOX, id + '.done')
  fs.writeFileSync(f + '.tmp', JSON.stringify(j), { mode: 0o600 }); fs.renameSync(f + '.tmp', f)
  for (let i = 0; i < 90; i++) {   // 중계가 뜨고 보낼 때까지 최대 45초
    await sleep(500)
    if (fs.existsSync(done)) { const r = JSON.parse(fs.readFileSync(done, 'utf8')); fs.rmSync(done, { force: true }); return r }
  }
  fs.rmSync(f, { force: true })
  return { code: -1, out: '', err: '오르카 중계가 응답하지 않음' }
}

async function main() {   // 중계: 우편함의 글을 하나씩 보내고 결과를 남긴다
  fs.mkdirSync(BOX, { recursive: true, mode: 0o700 })
  process.stdout.write('AIGIT 오르카 중계: 에이지트가 오르카 세션에 차례를 알릴 때 씁니다. 이 탭은 닫지 마세요.\n')
  for (;;) {
    fs.writeFileSync(BEAT, String(Date.now()), { mode: 0o600 })
    for (const n of fs.readdirSync(BOX).filter((x) => x.endsWith('.json')).sort()) {
      const f = path.join(BOX, n); let j
      try { j = JSON.parse(fs.readFileSync(f, 'utf8')) } catch { continue }
      fs.rmSync(f, { force: true })
      const r = await run('orca', sendArgs(j))
      fs.writeFileSync(path.join(BOX, n.replace(/\.json$/, '.done')), JSON.stringify(r), { mode: 0o600 })
      process.stdout.write(`${new Date().toLocaleTimeString()} ${r.code === 0 ? '보냄' : '실패'}: ${j.subject}\n`)
    }
    await sleep(700)
  }
}
if (process.argv[1] && process.argv[1].endsWith('orca-relay.mjs')) main()
