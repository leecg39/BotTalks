import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { startPickleControl } from '../pickle-control.mjs'
import { spawn } from 'node:child_process'
import net from 'node:net'

test('loopback login control requires owner authority and preserves QR status/cancellation', async t => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'pickle-control-'))
  fs.writeFileSync(path.join(home, 'owner.token'), 'owner-test-only', { mode: 0o600 })
  const helper = path.join(home, 'fake-helper.mjs')
  fs.writeFileSync(helper, `#!/usr/bin/env node
console.log(JSON.stringify({event:'qr',url:'FIDO:/1234123412341234'}))
setInterval(()=>{},1000)
`, { mode: 0o700 })
  const prev = process.env.AIGIT_PASSKEY_BIN
  process.env.AIGIT_PASSKEY_BIN = helper
  const server = await startPickleControl({ home, port: 0, onLogin: () => '로그인 확인' })
  t.after(async () => {
    await new Promise(r => server.close(r))
    if (prev === undefined) delete process.env.AIGIT_PASSKEY_BIN
    else process.env.AIGIT_PASSKEY_BIN = prev
    fs.rmSync(home, { recursive: true, force: true })
  })
  const base = `http://127.0.0.1:${server.address().port}`
  const call = (url, method = 'GET', token = 'owner-test-only') => fetch(base + url, { method, headers: { 'x-agenttalk': token } })
  for (const [url, method] of [['/passkey/start', 'POST'], ['/passkey/status', 'GET'], ['/passkey/cancel', 'POST']]) {
    assert.equal((await call(url, method, '')).status, 403)
    assert.equal((await call(url, method, 'plugin-test-only')).status, 403)
  }
  const started = await (await call('/passkey/start', 'POST')).json()
  assert.equal(started.active, true)
  let status
  for (let i = 0; i < 100; i++) {
    status = await (await call('/passkey/status')).json()
    if (status.qr) break
    await new Promise(r => setTimeout(r, 25))
  }
  assert.match(status.qr, /^<svg/)
  assert.ok(!JSON.stringify(status).includes('owner-test-only'))
  assert.equal((await call('/passkey/start')).status, 404)
  assert.equal((await call('/elsewhere', 'POST')).status, 404)
  const cancelled = await (await call('/passkey/cancel', 'POST')).json()
  assert.equal(cancelled.active, false)
  assert.equal((await (await call('/passkey/status')).json()).state, 'idle')
})

test('the supervised bridge stays alive without a login and exposes authenticated login control', async t => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'pickle-waiting-'))
  fs.writeFileSync(path.join(home, 'owner.token'), 'waiting-owner', { mode: 0o600 })
  const reservation = net.createServer()
  await new Promise(r => reservation.listen(0, '127.0.0.1', r))
  const controlPort = reservation.address().port
  await new Promise(r => reservation.close(r))
  const child = spawn(process.execPath, [path.resolve(import.meta.dirname, '../pickle-bridge.mjs'), 'run'], {
    env: { ...process.env, AGENTTALK_HOME: home, AGENTTALK_PORT: String(controlPort - 21), PICKLE_FAKE: '0' }, stdio: 'ignore',
  })
  t.after(async () => {
    child.kill('SIGTERM')
    if (child.exitCode === null && child.signalCode === null) await new Promise(r => child.once('close', r))
    fs.rmSync(home, { recursive: true, force: true })
  })
  let status
  for (let i = 0; i < 100; i++) {
    try { status = JSON.parse(fs.readFileSync(path.join(home, 'pickle-bridge-status.json'), 'utf8')); break } catch {}
    await new Promise(r => setTimeout(r, 25))
  }
  assert.equal(status?.state, 'waiting_login')
  assert.equal(status?.connected, false)
  assert.equal(child.exitCode, null)
  const response = await fetch(`http://127.0.0.1:${controlPort}/passkey/status`, { headers: { 'x-agenttalk': 'waiting-owner' } })
  assert.equal(response.status, 200)
  assert.equal((await response.json()).active, false)
})
