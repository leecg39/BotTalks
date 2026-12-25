import test from 'node:test'
import assert from 'node:assert/strict'
import crypto from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawn } from 'node:child_process'
import {
  assetName,
  parseSha256Sums,
  qrSvg,
  qrTerminal,
  resolveHelper,
  startPasskeyLogin,
  passkeyStatus,
  cancelPasskeyLogin,
  cliPasskeyLogin,
  loginErrorCode,
  APP_PROOF_MSG,
} from '../pickle-passkey.mjs'

const tmpDir = () => fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-pk-test-'))

function makeFakeHelper(dir, name, scriptBody) {
  const js = path.join(dir, name)
  fs.writeFileSync(js, `#!/usr/bin/env node\n${scriptBody}\n`, { mode: 0o755 })
  if (process.platform === 'win32') {
    const cmd = path.join(dir, name.replace(/\.mjs$/, '.cmd'))
    fs.writeFileSync(cmd, `@echo off\r\n"${process.execPath}" "${js}" %*\r\n`)
    return cmd
  }
  return js
}

test('assetName maps supported OS/arch and rejects unsupported', () => {
  assert.equal(assetName('darwin', 'arm64'), 'aigit-passkey-darwin-arm64')
  assert.equal(assetName('darwin', 'x64'), 'aigit-passkey-darwin-x64')
  assert.equal(assetName('win32', 'x64'), 'aigit-passkey-win32-x64.exe')
  assert.equal(assetName('linux', 'x64'), 'aigit-passkey-linux-x64')
  assert.equal(assetName('freebsd', 'arm64'), null)
})

test('parseSha256Sums parses GNU and BSD formats', () => {
  const h1 = 'a'.repeat(64), h2 = 'b'.repeat(64)
  const txt = `${h1}  aigit-passkey-darwin-arm64\n${h2} *dist/aigit-passkey-win32-x64.exe\n`
  assert.equal(parseSha256Sums(txt, 'aigit-passkey-darwin-arm64'), h1)
  assert.equal(parseSha256Sums(txt, 'aigit-passkey-win32-x64.exe'), h2)
  assert.equal(parseSha256Sums(txt, 'missing'), null)
})

test('qrSvg and qrTerminal render FIDO URL', () => {
  const url = 'FIDO:/01234567890123456789'
  const svg = qrSvg(url)
  assert.match(svg, /^<svg[\s\S]+<\/svg>$/)
  const term = qrTerminal(url)
  assert.ok(term.includes('\n') && term.length > 40)
})

test('resolveHelper downloads and verifies SHA-256 checksum, rejecting tampered binaries', async () => {
  const home = tmpDir(), emptyDir = tmpDir()
  const prevOverride = process.env.AIGIT_PASSKEY_BIN
  delete process.env.AIGIT_PASSKEY_BIN
  try {
    const asset = assetName()
    if (!asset) return
    const payload = Buffer.from('#!/bin/sh\necho ok\n')
    const goodHash = crypto.createHash('sha256').update(payload).digest('hex')
    const badHash = '0'.repeat(64)

    // 1) Tampered checksum must fail with helper_integrity (never fall back) and not leave file
    const badFetch = async (u) => {
      if (String(u).endsWith('SHA256SUMS.txt')) return new Response(`${badHash}  ${asset}\n`, { status: 200 })
      return new Response(payload, { status: 200 })
    }
    await assert.rejects(
      () => resolveHelper({ home, dir: emptyDir, fetchImpl: badFetch }),
      (e) => e.code === 'helper_integrity'
    )
    assert.equal(fs.existsSync(path.join(home, 'bin')), false)

    // 2) Valid checksum installs executable and caches it
    const statuses = []
    const goodFetch = async (u) => {
      if (String(u).endsWith('SHA256SUMS.txt')) return new Response(`${goodHash}  ${asset}\n`, { status: 200 })
      return new Response(payload, { status: 200 })
    }
    const bin = await resolveHelper({ home, dir: emptyDir, fetchImpl: goodFetch, onStatus: (s) => statuses.push(s) })
    assert.ok(fs.existsSync(bin))
    assert.deepEqual(statuses, ['downloading'])

    // 3) Second call uses cache without downloading
    const statuses2 = []
    const bin2 = await resolveHelper({
      home,
      dir: emptyDir,
      fetchImpl: async () => { throw new Error('should not fetch when cached') },
      onStatus: (s) => statuses2.push(s),
    })
    assert.equal(bin2, bin)
    assert.deepEqual(statuses2, [])
  } finally {
    if (prevOverride !== undefined) process.env.AIGIT_PASSKEY_BIN = prevOverride
    fs.rmSync(home, { recursive: true, force: true })
    fs.rmSync(emptyDir, { recursive: true, force: true })
  }
})

test('startPasskeyLogin streams qr -> status -> done -> calls onDone without leaking token', async () => {
  const dir = tmpDir(), home = tmpDir()
  const fake = makeFakeHelper(dir, 'fake-ok.mjs', `
    import fs from 'node:fs'
    import path from 'node:path'
    const outIdx = process.argv.indexOf('--out')
    const outPath = process.argv[outIdx + 1]
    console.log(JSON.stringify({ event: 'status', state: 'initializing' }))
    console.log(JSON.stringify({ event: 'qr', url: 'FIDO:/9999888877776666' }))
    console.log(JSON.stringify({ event: 'status', state: 'waiting_touch' }))
    const waitForQrCheck = setInterval(() => {
      if (!fs.existsSync(outPath + '.qr-observed')) return
      clearInterval(waitForQrCheck)
      fs.mkdirSync(path.dirname(outPath), { recursive: true })
      fs.writeFileSync(outPath, JSON.stringify({ login_session_token: 'ls_secret_never_printed' }), { mode: 0o600 })
      console.log(JSON.stringify({ event: 'done', user_id: 'user-test-1', expires_at: '2026-12-15T00:00:00Z', saved: true }))
    }, 25)
  `)
  const prev = process.env.AIGIT_PASSKEY_BIN
  process.env.AIGIT_PASSKEY_BIN = fake
  try {
    let connected = false
    startPasskeyLogin({ home, onDone: async () => { connected = true; return '피클을 연결했습니다.' } })
    let sawQr = false, finalSt = null
    for (let i = 0; i < 200; i++) {
      await new Promise((r) => setTimeout(r, 25))
      const st = passkeyStatus()
      assert.ok(!JSON.stringify(st).includes('ls_secret_never_printed'))
      if (st.qr && !sawQr) {
        assert.match(st.qr, /^<svg/)
        sawQr = true
        fs.writeFileSync(path.join(home, 'pickle-session.json.qr-observed'), '')
      }
      if (st.done) { finalSt = st; break }
    }
    assert.equal(sawQr, true)
    assert.equal(connected, true)
    assert.equal(finalSt?.done, true)
    assert.equal(finalSt?.state, 'done')
    assert.equal(finalSt?.msg, '피클을 연결했습니다.')
    assert.equal(fs.existsSync(path.join(home, 'pickle-session.json')), true)
  } finally {
    cancelPasskeyLogin()
    if (prev !== undefined) process.env.AIGIT_PASSKEY_BIN = prev
    else delete process.env.AIGIT_PASSKEY_BIN
    fs.rmSync(dir, { recursive: true, force: true })
    fs.rmSync(home, { recursive: true, force: true })
  }
})

test('startPasskeyLogin surfaces structured error codes and cancel stops running helper', async () => {
  const dir = tmpDir(), home = tmpDir()
  const errFake = makeFakeHelper(dir, 'fake-err.mjs', `
    console.log(JSON.stringify({ event: 'qr', url: 'FIDO:/1234123412341234' }))
    setTimeout(() => {
      console.log(JSON.stringify({ event: 'error', code: 'bluetooth_denied', message: 'Bluetooth permission denied' }))
      process.exit(2)
    }, 30)
  `)
  const hangFake = makeFakeHelper(dir, 'fake-hang.mjs', `
    console.log(JSON.stringify({ event: 'qr', url: 'FIDO:/1111222233334444' }))
    setInterval(() => {}, 1000)
  `)
  const prev = process.env.AIGIT_PASSKEY_BIN
  try {
    process.env.AIGIT_PASSKEY_BIN = errFake
    startPasskeyLogin({ home })
    let st
    for (let i = 0; i < 200; i++) {
      await new Promise((r) => setTimeout(r, 25))
      st = passkeyStatus()
      if (!st.active) break
    }
    assert.equal(st.state, 'error')
    assert.equal(st.errorCode, 'bluetooth_denied')
    assert.equal(st.qr, null)

    process.env.AIGIT_PASSKEY_BIN = hangFake
    startPasskeyLogin({ home })
    for (let i = 0; i < 200; i++) {
      await new Promise((r) => setTimeout(r, 25))
      if (passkeyStatus().qr) break
    }
    assert.ok(passkeyStatus().qr)
    cancelPasskeyLogin()
    assert.equal(passkeyStatus().active, false)
    assert.equal(passkeyStatus().state, 'idle')
  } finally {
    cancelPasskeyLogin()
    if (prev !== undefined) process.env.AIGIT_PASSKEY_BIN = prev
    else delete process.env.AIGIT_PASSKEY_BIN
    fs.rmSync(dir, { recursive: true, force: true })
    fs.rmSync(home, { recursive: true, force: true })
  }
})

test('app proof rejection is told apart from a passkey rejection', async () => {
  assert.equal(loginErrorCode('server_rejected', 'HTTP 401: {"detail":"app_proof_required"}'), 'app_proof_required')
  assert.equal(loginErrorCode('server_rejected', 'HTTP 401: {"detail":"invalid_proof"}'), 'server_rejected')
  assert.equal(loginErrorCode('network', 'app_proof_required'), 'network')
  assert.equal(loginErrorCode(undefined, ''), 'unknown')

  const dir = tmpDir(), home = tmpDir()
  const fake = makeFakeHelper(dir, 'fake-proof.mjs', `
    console.log(JSON.stringify({ event: 'error', code: 'server_rejected', message: 'HTTP 401: {"detail":"app_proof_required"}' }))
    process.exit(1)
  `)
  const prev = process.env.AIGIT_PASSKEY_BIN
  process.env.AIGIT_PASSKEY_BIN = fake
  try {
    startPasskeyLogin({ home })
    for (let i = 0; i < 200 && passkeyStatus().active; i++) await new Promise((r) => setTimeout(r, 25))
    assert.equal(passkeyStatus().state, 'error')
    assert.equal(passkeyStatus().errorCode, 'app_proof_required')
    await assert.rejects(cliPasskeyLogin({ home }), { code: 'app_proof_required', message: APP_PROOF_MSG })
  } finally {
    cancelPasskeyLogin()
    if (prev !== undefined) process.env.AIGIT_PASSKEY_BIN = prev
    else delete process.env.AIGIT_PASSKEY_BIN
    fs.rmSync(dir, { recursive: true, force: true })
    fs.rmSync(home, { recursive: true, force: true })
  }
})

test('server exposes owner-only /api/setup/pickle/passkey/{start,status,cancel}', async () => {
  const dir = tmpDir(), home = tmpDir()
  const port = 49200 + Math.floor(Math.random() * 500)
  const fake = makeFakeHelper(dir, 'fake-srv.mjs', `
    console.log(JSON.stringify({ event: 'qr', url: 'FIDO:/5555666677778888' }))
    setInterval(() => {}, 1000)
  `)
  const srv = spawn(process.execPath, [path.resolve(import.meta.dirname, '..', 'server.mjs')], {
    env: { ...process.env, AGENTTALK_HOME: home, AGENTTALK_PORT: String(port), AGENTTALK_NO_OFFICE: '1', AIGIT_PASSKEY_BIN: fake },
    stdio: 'ignore',
  })
  try {
    let tok = ''
    for (let i = 0; i < 40; i++) {
      await new Promise((r) => setTimeout(r, 100))
      try {
        tok = fs.readFileSync(path.join(home, 'owner.token'), 'utf8').trim()
        const h = await fetch(`http://127.0.0.1:${port}/api/hello`)
        if (h.ok && tok) break
      } catch {}
    }
    assert.ok(tok, 'server started')

    // Non-owner rejected
    const unauth = await fetch(`http://127.0.0.1:${port}/api/setup/pickle/passkey/start`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })
    assert.equal(unauth.status, 403)

    // Owner starts and receives QR SVG
    const st1 = await fetch(`http://127.0.0.1:${port}/api/setup/pickle/passkey/start`, { method: 'POST', headers: { 'x-agenttalk': tok, 'content-type': 'application/json' }, body: '{}' })
    assert.equal(st1.status, 200)
    let st = null
    for (let i = 0; i < 40; i++) {
      await new Promise((r) => setTimeout(r, 50))
      const r = await fetch(`http://127.0.0.1:${port}/api/setup/pickle/passkey/status`, { headers: { 'x-agenttalk': tok } })
      st = await r.json()
      if (st.qr) break
    }
    assert.ok(st?.qr?.startsWith('<svg'))

    // Cancel cleans up
    const c = await fetch(`http://127.0.0.1:${port}/api/setup/pickle/passkey/cancel`, { method: 'POST', headers: { 'x-agenttalk': tok, 'content-type': 'application/json' }, body: '{}' })
    assert.equal(c.status, 200)
    const after = await (await fetch(`http://127.0.0.1:${port}/api/setup/pickle/passkey/status`, { headers: { 'x-agenttalk': tok } })).json()
    assert.equal(after.active, false)
  } finally {
    srv.kill('SIGTERM')
    if (srv.exitCode === null) await new Promise((r) => srv.once('close', r))
    fs.rmSync(dir, { recursive: true, force: true })
    fs.rmSync(home, { recursive: true, force: true })
  }
})
