import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { PickleConnection, readPickleConnectionStatus } from '../pickle-connection.mjs'

function fixture(t, factory) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'bottalks-pickle-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true }))
  let now = 1000
  const c = new PickleConnection({ home, factory, now: () => now, retryMs: 100, healthMs: 500 })
  const session = token => fs.writeFileSync(path.join(home, 'pickle-session.json'), JSON.stringify({ login_session_token: token }), { mode: 0o600 })
  const advance = ms => { now += ms }
  return { c, home, session, advance }
}

const syncResult = { rooms: [{ room_id: 'test-room', kind: 'character', last_seq: 1 }] }

test('missing session waits; a new login connects without restarting the bridge', async t => {
  let attempts = 0
  const { c, home, session } = fixture(t, () => ({ sync: async () => { attempts++; return syncResult } }))
  await c.tick()
  assert.equal(c.status.state, 'waiting_login')
  assert.equal(attempts, 0)
  session('private-login')
  await c.tick()
  assert.equal(c.status.state, 'connected')
  assert.equal(attempts, 1)
  assert.deepEqual(c.syncResult, syncResult)
  assert.ok(!fs.readFileSync(path.join(home, 'pickle-bridge-status.json'), 'utf8').includes('private-login'))
  if (process.platform !== 'win32') assert.equal(fs.statSync(path.join(home, 'pickle-bridge-status.json')).mode & 0o777, 0o600)
})

test('a network outage backs off and recovers automatically without a new login', async t => {
  let fail = true, attempts = 0
  const { c, session, advance } = fixture(t, () => ({ sync: async () => { attempts++; if (fail) throw new Error('fetch failed'); return syncResult } }))
  session('network-session')
  await c.tick()
  assert.equal(c.status.state, 'reconnecting')
  await c.tick()
  assert.equal(attempts, 1)
  advance(100)
  fail = false
  await c.tick()
  assert.equal(c.status.connected, true)
  assert.equal(attempts, 2)
})

test('app proof failure stops blind retries and resumes only after a new login', async t => {
  let attempts = 0
  const { c, home, session, advance } = fixture(t, ({ token }) => ({ sync: async () => {
    attempts++
    if (token === 'old-private-session') throw Object.assign(new Error('must not expose old-private-session'), { status: 401, detail: 'app_proof_required' })
    return syncResult
  } }))
  session('old-private-session')
  await c.tick()
  assert.equal(c.status.state, 'app_proof_required')
  assert.equal(c.status.connected, false)
  advance(10000)
  await c.tick()
  assert.equal(attempts, 1)
  assert.ok(!fs.readFileSync(path.join(home, 'pickle-bridge-status.json'), 'utf8').includes('old-private-session'))
  session('new-private-session')
  await c.tick()
  assert.equal(c.status.connected, true)
  assert.equal(attempts, 2)
})

test('deleted, malformed and blank sessions never keep the bridge connected', async t => {
  const { c, home, session } = fixture(t, () => ({ sync: async () => syncResult }))
  session('valid-session')
  await c.tick()
  fs.unlinkSync(path.join(home, 'pickle-session.json'))
  await c.tick()
  assert.equal(c.status.state, 'waiting_login')
  fs.writeFileSync(path.join(home, 'pickle-session.json'), '{broken')
  await c.tick()
  assert.equal(c.status.state, 'waiting_login')
  session('  ')
  await c.tick()
  assert.equal(c.status.connected, false)
})

test('rotating tokens and concurrent health probes keep one client and one request', async t => {
  let options, factories = 0, probes = 0
  let release
  const { c, session, advance } = fixture(t, opts => {
    options = opts; factories++
    return { sync: async () => { probes++; if (probes === 1) await new Promise(r => { release = r }); return syncResult } }
  })
  session('before-rotation')
  const p = c.tick()
  await Promise.resolve()
  const other = c.tick()
  release()
  await Promise.all([p, other])
  assert.equal(probes, 1)
  options.onRotate({ login_session_token: 'after-rotation' })
  advance(600)
  await c.tick()
  assert.equal(factories, 1)
  assert.equal(probes, 2)
})

test('an in-flight response from an old session cannot restore a disconnected session', async t => {
  let release
  const { c, session } = fixture(t, () => ({
    sync: async () => syncResult,
    getCharacter: async () => new Promise(r => { release = r }),
  }))
  session('old-session')
  await c.tick()
  const pending = c.client.getCharacter()
  fs.unlinkSync(path.join(c.home, 'pickle-session.json'))
  await c.tick()
  release({ name: 'test' })
  await pending
  assert.equal(c.status.connected, false)
})

test('an old token rotation cannot overwrite a newer login or undo a disconnect', async t => {
  let options
  const { c, session } = fixture(t, opts => { options = opts; return { sync: async () => syncResult } })
  session('old')
  await c.tick()
  session('new-login')
  options.onRotate({ login_session_token: 'late-rotation' })
  assert.equal(c.readToken(), 'new-login')
  fs.unlinkSync(c.sessionPath)
  options.onRotate({ login_session_token: 'late-rotation' })
  assert.equal(c.readToken(), null)
})

test('an established connection recovers after a request fails, while card errors do not disconnect it', async t => {
  let fail = true
  const { c, session, advance } = fixture(t, () => ({
    sync: async () => syncResult,
    request: async () => { if (fail) throw new Error('fetch failed'); return { ok: true } },
    getCharacter: async () => { throw Object.assign(new Error('not found'), { status: 404 }) },
  }))
  session('outage-session')
  await c.tick()
  await assert.rejects(c.client.getCharacter())
  assert.equal(c.status.connected, true)
  await assert.rejects(c.client.request())
  assert.equal(c.status.connected, false)
  assert.equal(c.status.state, 'reconnecting')
  fail = false
  advance(100)
  await c.tick()
  assert.deepEqual(await c.client.request(), { ok: true })
})

test('stopping a bridge during a pending health probe cannot resurrect it', async t => {
  let release
  const { c, session } = fixture(t, () => ({ sync: () => new Promise(r => { release = r }) }))
  session('pending')
  const pending = c.tick()
  c.stop()
  release(syncResult)
  await pending
  assert.equal(c.status.state, 'stopped')
  assert.equal(c.status.connected, false)
})

// 설정 화면은 need가 있으면 「연결」 대신 「다시 확인」만 보여 준다. 로그인이 남은 채 멈춘 브리지는
// 「연결」로 다시 띄울 수 있어야 하므로 need를 비우고 이유만 알린다.
test('a stopped bridge with a saved login stays reconnectable from Settings', async t => {
  const { c, home, session } = fixture(t, () => ({ sync: async () => syncResult }))
  const write = (state, updatedAt) => fs.writeFileSync(path.join(home, 'pickle-bridge-status.json'), JSON.stringify({ state, connected: state === 'connected', updatedAt }))
  assert.equal(readPickleConnectionStatus(home), null)
  session('saved-login')
  await c.tick()
  c.stop()
  write('stopped', Date.now())
  for (const age of [0, 60000]) {
    if (age) write('connected', Date.now() - age) // 종료를 기록하지 못하고 죽은 브리지
    const st = readPickleConnectionStatus(home)
    assert.deepEqual([st.state, st.connected, st.running, st.need], ['stopped', false, false, null])
    assert.ok(st.why)
  }
  write('app_proof_required', Date.now())
  assert.equal(readPickleConnectionStatus(home).need, 'app_proof')
  write('connected', Date.now())
  assert.equal(readPickleConnectionStatus(home).connected, true)
  fs.unlinkSync(path.join(home, 'pickle-session.json'))
  assert.equal(readPickleConnectionStatus(home).need, 'login')
})
