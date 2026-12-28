import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import fs from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

const BRIDGE = fileURLToPath(new URL('../muse-bridge.mjs', import.meta.url))
const POLL_MS = 400, FREE_MS = 3000

// 차례가 끝난 뒤 사용자가 Ego Browser 제어권을 가져간 상황을 그대로 만든다
test('Muse stops reading the screen after the follow-up window and logs a lasting failure once', async (t) => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'bottalks-muse-idle-'))
  const bin = path.join(home, 'ego-browser'), reads = path.join(home, 'reads'), taken = path.join(home, 'taken')
  await fs.writeFile(path.join(home, 'owner.token'), 'test-owner')
  await fs.writeFile(path.join(home, 'muse-ego.json'), JSON.stringify({ spaceId: 3, page: 'p2', resumeKeptTab: true }))
  await fs.writeFile(bin, `#!${process.execPath}
const fs = require('node:fs');
const script = fs.readFileSync(0, 'utf8');
const fail = text => { console.error('Error: ' + text); process.exit(1); };
if (script.includes('Send AIGIT message to Muse')) { fs.writeFileSync(${JSON.stringify(taken)}, ''); fail('시험용 차례 실패'); }
if (fs.existsSync(${JSON.stringify(taken)})) {
  if (script.includes('data-message-item')) fs.appendFileSync(${JSON.stringify(reads)}, '.');
  fail('Ego Browser 제어권을 돌려받은 후 에이전트를 다시 불러 주세요.');
}
console.error('AIGIT_MUSE_EGO_RESULT:' + (script.includes('data-message-item') ? '[]' : '{"ok":true,"name":""}'));
`, { mode: 0o700 })

  let turns = 0, said
  const answered = new Promise((resolve) => { said = resolve })
  const server = http.createServer(async (req, res) => {
    req.resume()
    let body = { ok: true }
    if (req.url === '/api/muse') body = { seats: [{ room: 'r1', pid: 'p1', name: '뮤즈', code: 'a.b.seat-token' }] }
    else if (req.url === '/api/rooms/r1/wait') {
      if (turns++) await wait(200)
      body = turns === 1 ? { state: 'turn', text: '안녕', msgs: [{ from: 'owner', text: '안녕' }] } : { state: 'wait' }
    }
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(body))
    if (req.url === '/api/rooms/r1/say') said()
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const child = spawn(process.execPath, [BRIDGE, 'run'], {
    stdio: 'ignore',
    env: { ...process.env, AGENTTALK_HOME: home, AGENTTALK_PORT: String(server.address().port), EGO_BROWSER_BIN: bin, MUSE_FREE_POLL_MS: String(POLL_MS), MUSE_FREE_MS: String(FREE_MS) },
  })
  t.after(async () => {
    const closed = new Promise((resolve) => child.once('close', resolve))
    if (child.exitCode === null) { child.kill(); await closed }
    server.closeAllConnections(); server.close()
    await fs.rm(home, { recursive: true, force: true })
  })
  const count = async () => (await fs.readFile(reads, 'utf8').catch(() => '')).length

  await Promise.race([answered, wait(15000).then(() => assert.fail('뮤즈 차례가 끝나지 않았습니다'))])
  await wait(FREE_MS)
  assert.ok(await count() >= 2, '이어서 한 말을 기다리는 동안에는 화면을 계속 읽어야 합니다')
  let stopped = false   // 줄 서 있던 읽기가 끝날 시간은 준다
  for (let i = 0; i < 5 && !stopped; i++) { const before = await count(); await wait(POLL_MS * 4); stopped = await count() === before }
  assert.ok(stopped, '시간이 지난 뒤에는 화면을 읽지 않아야 합니다')
  const failures = (await fs.readFile(path.join(home, 'muse-bridge.log'), 'utf8')).split('\n').filter((line) => line.includes('혼잣말 읽기 실패'))
  assert.equal(failures.length, 1, failures.join('\n'))
})

// 탭이 닫혀 있다가 다시 열렸는데 방의 대화로 옮기지 못한 상황: 화면에 있던 옛 대화는 이 방에 올리면 안 된다
test('Muse never posts what was already on screen when a turn fails before reading it', async (t) => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'bottalks-muse-old-'))
  const bin = path.join(home, 'ego-browser'), opened = path.join(home, 'opened'), reads = path.join(home, 'reads')
  await fs.writeFile(path.join(home, 'owner.token'), 'test-owner')
  await fs.writeFile(path.join(home, 'muse-ego.json'), JSON.stringify({ spaceId: 3, page: 'p2', resumeKeptTab: true }))
  await fs.writeFile(bin, `#!${process.execPath}
const fs = require('node:fs');
const script = fs.readFileSync(0, 'utf8');
const fail = text => { console.error('Error: ' + text); process.exit(1); };
const reply = value => console.error('AIGIT_MUSE_EGO_RESULT:' + JSON.stringify(value));
if (script.includes('task.newPage()')) { fs.writeFileSync(${JSON.stringify(opened)}, script.includes('https://muse.ai/thread/new') ? 'new' : 'other'); reply(true); }
else if (!fs.existsSync(${JSON.stringify(opened)})) fail('서비스 탭이 닫혀 있습니다.');
else if (script.includes('const destination')) fail('시험용 이동 실패');
else if (script.includes('data-message-item')) { fs.appendFileSync(${JSON.stringify(reads)}, '.'); reply([{ id: 'old', role: 'assistant', text: '다른 데서 나눈 옛 대화', busy: false, caps: 0, acts: [], media: [] }]); }
else reply({ ok: true, name: '' });
`, { mode: 0o700 })
  let turns = 0, said; const posted = []
  const answered = new Promise((resolve) => { said = resolve })
  const server = http.createServer(async (req, res) => {
    let raw = ''; for await (const part of req) raw += part
    let body = { ok: true }
    if (req.url === '/api/muse') body = { seats: [{ room: 'r1', pid: 'p1', name: '뮤즈', code: 'a.b.seat-token' }] }
    else if (req.url === '/api/rooms/r1/wait') {
      if (turns++) await wait(200)
      body = turns === 1 ? { state: 'turn', text: '안녕', msgs: [{ from: 'owner', text: '안녕' }] } : { state: 'wait' }
    } else if (/\/(say|aside)$/.test(req.url)) posted.push([req.url.split('/').pop(), JSON.parse(raw).text])
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(body))
    if (req.url === '/api/rooms/r1/say') said()
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const child = spawn(process.execPath, [BRIDGE, 'run'], {
    stdio: 'ignore',
    env: { ...process.env, AGENTTALK_HOME: home, AGENTTALK_PORT: String(server.address().port), EGO_BROWSER_BIN: bin, MUSE_FREE_POLL_MS: '200', MUSE_FREE_MS: '60000' },
  })
  t.after(async () => {
    const closed = new Promise((resolve) => child.once('close', resolve))
    if (child.exitCode === null) { child.kill(); await closed }
    server.closeAllConnections(); server.close()
    await fs.rm(home, { recursive: true, force: true })
  })
  await Promise.race([answered, wait(15000).then(() => assert.fail('뮤즈 차례가 끝나지 않았습니다'))])
  await wait(1500)
  assert.equal(await fs.readFile(opened, 'utf8'), 'new', '옛 대화가 보이지 않는 새 채팅으로 열어야 합니다')
  assert.deepEqual(posted.map(([kind]) => kind), ['say'], JSON.stringify(posted))
  assert.match(posted[0][1], /시험용 이동 실패/)
})
