#!/usr/bin/env node
// 에이지트(AIGIT) 명령(12-01 배포판: 파이썬 없이 Node만으로). 옛 파이썬 명령 agenttalk와 같은 하위 명령을 그대로 받는다.
// 참가자: aigit wait <초대코드> | say <초대코드>(글은 표준 입력) | pass | leave | reach  (--once: 올리고 바로 끝, 오르카 참가자용)
// 플러그인: aigit rooms | new <에이전트,…> [첫 글] | post <방> <글> | read <방> [번호] [초] | join <방> | out <방> | mcp
// 방 주인: aigit open | peers | show <방> | tell <방> <글> | end <방> | desk | call --topic … --goal … --mod … --who 이름,이름@pc
// 설치: aigit setup | connect <muse|aside|pickle> | status | uninstall  (setup.mjs)
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { DIR, HOME, PORT } from './settings.mjs'
import { ensureApp, version } from './app.mjs'

const sleep = (ms) => new Promise((k) => setTimeout(k, ms))
const die = (m) => { console.error(m); process.exit(1) }
const HELP = fs.readFileSync(fileURLToPath(import.meta.url), 'utf8').split('\n').slice(1, 6).map((l) => l.replace(/^\/\/ ?/, '')).join('\n')

async function req(method, p, body, { port = PORT, token = '', ms = 40000 } = {}) {
  const r = await fetch(`http://127.0.0.1:${port}${p}`, { method, headers: { 'content-type': 'application/json', 'x-agenttalk': token }, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(ms) })
  const j = await r.json().catch(() => ({}))
  if (!r.ok) die(`에이지트 오류: ${j.error || r.status}`)
  return j
}
async function send(port, room, token, act, body) {
  body.req = crypto.randomUUID()   // 응답이 사라져도 같은 번호로 다시 보내 두 번 올라가지 않는다
  for (let i = 0; i < 60; i++) { try { return await req('POST', `/api/rooms/${room}/${act}`, body, { port, token }) } catch { await sleep(Math.min(5, 1 + i) * 1000) } }
  die('에이지트: 대화방 서버와 연결이 끊겨 글이 올라가지 않았습니다.')
}
async function wait(port, room, token) {
  for (let fails = 0; ;) {
    let j
    try { j = await req('GET', `/api/rooms/${room}/wait`, undefined, { port, token, ms: 120000 }); fails = 0 } catch { if (++fails > 120) die('에이지트: 대화방 서버와 연결이 끊겼습니다. 회의에서 빠진 것으로 보고 하던 일로 돌아가세요.'); await sleep(5000); continue }
    if (j.state !== 'wait') { console.log(j.text); return }
  }
}
export async function up() {   // 서버가 꺼져 있으면 띄운다. 우리 서버인지 이름까지 확인한 뒤에만 열쇠를 보낸다
  const hello = async () => { try { const r = await fetch(`http://127.0.0.1:${PORT}/api/hello`, { signal: AbortSignal.timeout(2000) }); const j = await r.json(); return j.app === 'agenttalk' ? j : null } catch { return null } }
  const alive = async () => !!(await hello())
  const h = await hello()
  if (h && h.version && h.version !== version(DIR) && path.resolve(h.dir || '') === path.resolve(DIR) && h.pid) {   // 같은 자리의 옛 판 서버: 내리고 새 판으로, 자동 실행 중인 다리도 다시(검수 중간 1)
    try { process.kill(h.pid) } catch {}
    for (let i = 0; i < 40 && await alive(); i++) await sleep(100)
    const { installed, restartBridges } = await import('./setup.mjs')
    if (installed('server') && process.platform === 'darwin') spawnSync('launchctl', ['kickstart', `gui/${process.getuid()}/${(await import('./settings.mjs')).settings().servicePrefix || 'com.aigit.'}server`], { stdio: 'ignore' })
    for (let i = 0; i < 30 && !(await alive()); i++) await sleep(100)
    if (!(await alive())) { /* 아래에서 직접 띄움 */ }
    restartBridges()
    if (await alive()) return
  } else if (h) return
  if (await alive()) return
  fs.mkdirSync(HOME, { recursive: true, mode: 0o700 })
  const out = fs.openSync(path.join(HOME, 'server.log'), 'a')
  spawn(process.execPath, [path.join(DIR, 'server.mjs')], { detached: true, stdio: ['ignore', out, out], windowsHide: true }).unref()
  for (let i = 0; i < 80; i++) { if (await alive()) return; await sleep(100) }
  die(`대화방 서버가 뜨지 않았습니다: ${path.join(HOME, 'server.log')}`)
}
const ownerTok = () => fs.readFileSync(path.join(HOME, 'owner.token'), 'utf8').trim()
async function owner(method, p, body) { await up(); return req(method, p, body, { token: ownerTok(), ms: 90000 }) }
const readStdin = () => new Promise((ok) => { let s = ''; process.stdin.setEncoding('utf8'); process.stdin.on('data', (d) => (s += d)); process.stdin.on('end', () => ok(s)) })
function openUrl(u) { const [c, a] = process.platform === 'darwin' ? ['open', [u]] : process.platform === 'win32' ? ['cmd', ['/c', 'start', '', u]] : ['xdg-open', [u]]; spawnSync(c, a, { stdio: 'ignore' }) }

async function showInvites(l) {
  await owner('POST', '/api/desk', { got: l.map((x) => ({ room: x.room, pid: x.pid })) })
  console.log('아래 초대를 한 통씩, message를 글자 그대로 보내세요. 받는 세션이 자기 자신이면 보내지 말고 안내대로 직접 들어오세요.')
  console.log('- 「앱」 줄: mcp__ccd_session_mgmt__send_message(session_id=to, message) — 쉬는 세션도 깨우고 권한 모드가 달라도 보류되지 않습니다.')
  console.log('- 「원격」·「이름」 줄: SendMessage(to, message).')
  for (const x of l) console.log(`\n===== ${{ app: '앱', bridge: '원격' }[x.via] || '이름'} to: ${x.to}  (${x.name})\n${x.message}\n=====`)
}

async function main(a) {
  const app = ensureApp()   // 플러그인 캐시에서 불렸으면 고정 자리(~/.agenttalk/app)로 맞추고 그쪽 명령으로 넘긴다
  if (app.dir !== DIR) { const r = spawnSync(process.execPath, [path.join(app.dir, 'aigit.mjs'), ...a], { stdio: 'inherit' }); process.exit(r.status ?? 1) }
  const c = a[0]
  if (!c || c === '-h' || c === '--help') return console.log(HELP)
  if (['wait', 'say', 'pass', 'leave', 'reach'].includes(c)) {
    if (!a[1] || a[1].split('.').length !== 3) die('초대코드가 필요합니다')
    const [ps, room, token] = a[1].split('.'), port = Number(ps)
    const once = a.includes('--once'); a = a.filter((x) => x !== '--once')
    if (c === 'say') { const text = a.slice(2).join(' ') || await readStdin(); if (!text.trim()) die('글이 비었습니다'); await send(port, room, token, 'say', { text }) }
    else if (c !== 'wait') await send(port, room, token, c, {})
    if (c !== 'leave' && !once) await wait(port, room, token)
    else if (once) console.log('올렸습니다.')
    return
  }
  if (['rooms', 'new', 'post', 'read', 'join', 'out', 'mcp'].includes(c)) {   // 플러그인 명령: 같은 일을 하는 MCP 서버(mcp.mjs)를 그대로 부른다
    const mj = path.join(DIR, 'mcp.mjs')
    if (c === 'mcp') { const p = spawn(process.execPath, [mj], { stdio: 'inherit' }); p.on('exit', (code) => process.exit(code ?? 0)); return }
    let tool, args
    if (c === 'rooms') [tool, args] = ['aigit_rooms', {}]
    else if (c === 'new') { if (!a[1]) die('aigit new <에이전트,에이전트> [첫 글]'); [tool, args] = ['aigit_open', { agents: a[1].split(',').map((x) => x.trim()).filter(Boolean), ...(a.length > 2 ? { message: a.slice(2).join(' ') } : {}) }] }
    else if (c === 'post') { if (a.length < 3) die('aigit post <방> <글>'); [tool, args] = ['aigit_say', { room: a[1], text: a.slice(2).join(' ') }] }
    else if (c === 'read') { if (!a[1]) die('aigit read <방> [글 번호 뒤] [기다릴 초]'); [tool, args] = ['aigit_read', { room: a[1], ...(a[2] ? { after: Number(a[2]) } : {}), ...(a[3] ? { wait_seconds: Number(a[3]) } : {}) }] }
    else if (c === 'join') [tool, args] = ['aigit_join', { room: a[1] }]
    else [tool, args] = ['aigit_leave', { room: a[1] }]
    const r = spawnSync(process.execPath, [mj, 'call', tool, JSON.stringify(args)], { stdio: 'inherit', env: { ...process.env, AIGIT_CLIENT: process.env.AIGIT_CLIENT || 'terminal' } })
    process.exit(r.status ?? 1)
  }
  if (['setup', 'connect', 'disconnect', 'status', 'uninstall', 'configure-openbot'].includes(c)) { const { run } = await import('./setup.mjs'); return run(a) }
  if (c === 'open') { await up(); return openUrl(`http://127.0.0.1:${PORT}/#${ownerTok()}`) }
  if (c === 'desk') {
    for (let fails = 0; ;) {
      let l
      try { l = (await owner('GET', '/api/desk')).invites; fails = 0 } catch { if (++fails > 20) die('대화방 서버와 연결이 끊겼습니다'); await sleep(3000); continue }
      if (l.length) { await showInvites(l); console.log('\n다 보냈으면 aigit desk를 다시 백그라운드로 실행하세요.'); return }
    }
  }
  if (c === 'peers') { for (const m of (await owner('GET', '/api/peers')).machines) { console.log(`[${m.id}] ${m.error || ''}`); for (const s of m.sessions) console.log(`  ${s.name}  (${s.status})`) } return }
  if (c === 'call') {
    const o = {}; for (let i = 1; i + 1 < a.length; i += 2) o[a[i].replace(/^-+/, '')] = a[i + 1]
    if (!o.topic || !o.who) die('--topic 과 --who 가 필요합니다')
    if (!o.goal || !o.mod) die('--goal(어디까지 가면 끝인지)과 --mod(진행자 이름)가 필요합니다')
    const who = o.who.split(',').map((w) => { w = w.trim(); const i = w.lastIndexOf('@'); const [n, m] = i >= 0 ? [w.slice(0, i), w.slice(i + 1)] : [w, 'local']; return { name: n, machine: m, mod: n === o.mod } })
    if (!who.some((w) => w.mod)) die('--mod 이름이 --who 안에 있어야 합니다')
    const r = await owner('POST', '/api/rooms', { topic: o.topic, goal: o.goal, who, self: true })
    console.log('방:', r.id); return showInvites(r.invites)
  }
  if (c === 'show') {
    const r = await owner('GET', `/api/rooms/${a[1]}`)
    console.log(r.title || r.topic, '·', r.status, '· 진행자:', r.modName || '-', '· 차례:', r.turnName || '-')
    if (r.goal) console.log('목표:', r.goal)
    for (const p of r.people) console.log(`  ${p.name}@${p.machine}: ${p.state} ${p.error || ''}`)
    for (const m of r.messages) console.log(`[${m.from}] ${m.text}`)
    return
  }
  if (c === 'tell') return void await owner('POST', `/api/rooms/${a[1]}/tell`, { text: a.slice(2).join(' ') })
  if (c === 'end') return void await owner('POST', `/api/rooms/${a[1]}/end`, {})
  die(HELP)
}
if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) main(process.argv.slice(2)).catch((e) => die(`에이지트: ${e.message}`))
