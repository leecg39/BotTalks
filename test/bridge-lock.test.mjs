// 다리 프로그램의 중복 실행 막기: 컴퓨터를 다시 켠 뒤 남은 pid 파일의 번호를 다른 프로그램이 쓰는 상황을 실제 프로세스로 본다
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { setTimeout as wait } from 'node:timers/promises'

const ROOT = path.resolve(import.meta.dirname, '..')
const BRIDGES = ['aside', 'dots', 'muse', 'openbot', 'pickle', 'tool']

function setup(t) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'bt-lock-'))
  const children = []
  t.after(async () => {
    for (const c of children) if (c.exitCode === null && c.signalCode === null) { c.kill('SIGKILL'); await once(c, 'exit') }
    fs.rmSync(home, { recursive: true, force: true })
  })
  // 실제 서버와 앱에 닿지 않게: 쓰지 않는 포트, 없는 실행 파일
  const env = {
    ...process.env, HOME: home, AGENTTALK_HOME: home, AGENTTALK_PORT: String(20000 + Math.floor(Math.random() * 9000)), PICKLE_FAKE: '0',
    ASIDE_BIN: path.join(home, 'none'), EGO_BROWSER_BIN: path.join(home, 'none'), OPENBOT_AUTOMATION_DIR: home,
  }
  const node = (...args) => { const c = spawn(process.execPath, args, { env, stdio: ['ignore', 'pipe', 'pipe'] }); children.push(c); return c }
  return {
    home, env,
    lock: (name) => path.join(home, `${name}-bridge.pid`),
    bridge: (name) => node(path.join(ROOT, `${name}-bridge.mjs`), 'run'),
    stranger: () => node('-e', 'setInterval(() => {}, 1000)'),
  }
}
const read = (file) => { try { return fs.readFileSync(file, 'utf8') } catch { return '' } }
async function until(check, what) {
  for (let i = 0; i < 100; i++) { if (check()) return; await wait(100) }
  assert.fail(what)
}

for (const name of BRIDGES) {
  test(`${name}: a number now used by another program does not keep the bridge from starting`, async (t) => {
    const s = setup(t), other = s.stranger()
    fs.writeFileSync(s.lock(name), String(other.pid))
    const bridge = s.bridge(name)
    await until(() => read(s.lock(name)) === String(bridge.pid) || bridge.exitCode !== null, '다리가 뜨지도 끝나지도 않음')
    assert.equal(bridge.exitCode, null, '남의 번호 때문에 끝남')
    assert.equal(other.exitCode, null, '남의 프로그램은 그대로 둔다')
  })
}

test('a second copy of a running bridge still stops, and leaves the first one its lock', async (t) => {
  const s = setup(t), first = s.bridge('dots')
  await until(() => read(s.lock('dots')) === String(first.pid), '첫 다리가 뜨지 않음')
  const second = s.bridge('dots')
  let out = ''
  second.stdout.on('data', (d) => { out += d })
  const [code] = await once(second, 'close')
  assert.equal(code, 1)
  assert.match(out, new RegExp(`이미 돌고 있습니다\\(pid ${first.pid}\\)`))
  assert.equal(read(s.lock('dots')), String(first.pid))
  assert.equal(first.exitCode, null)
})

test('status says running only for the bridge itself', async (t) => {
  const s = setup(t), other = s.stranger()
  const status = () => {
    const code = `const { statusData } = await import(${JSON.stringify(path.join(ROOT, 'setup.mjs'))}); const { agents } = await statusData(); console.log(JSON.stringify([agents.aside.running, agents.dots.running]))`
    const r = spawnSync(process.execPath, ['--input-type=module', '-e', code], { env: s.env, encoding: 'utf8' })
    assert.equal(r.status, 0, r.stderr)
    return JSON.parse(r.stdout.trim().split('\n').at(-1))
  }
  const dots = s.bridge('dots')
  await until(() => read(s.lock('dots')) === String(dots.pid), '다리가 뜨지 않음')
  fs.writeFileSync(s.lock('aside'), String(other.pid))
  assert.deepEqual(status(), [false, true])
  fs.writeFileSync(s.lock('aside'), '')
  assert.deepEqual(status(), [false, true], '빈 파일은 도는 다리가 아니다')
})
