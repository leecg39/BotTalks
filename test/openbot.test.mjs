// OpenBot 연결: 서명·SSRF 검증·설정 저장·웹훅 푸시 + OAuth 2.1 MCP·멘션 필터·로컬 stdio MCP
import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import http from 'node:http'
import { spawn, spawnSync } from 'node:child_process'
import { createHash, createHmac, randomBytes } from 'node:crypto'
import {
  DEFAULT_EVENT_TYPE,
  PING_EVENT_TYPE,
  isPublicIp,
  validateWebhookUrl,
  validateEventType,
  validateConfigInput,
  publicConfig,
  signOpenBotWebhook,
  openBotStore,
} from '../openbot-webhook.mjs'

const D = path.resolve(import.meta.dirname, '..')
const nap = (ms) => new Promise((k) => setTimeout(k, ms))

test('signOpenBotWebhook: HMAC-SHA256 hex digest over ts.deliveryId.rawBody', () => {
  const secret = 'ob_sig_test_secret_123456'
  const ts = '1735000000'
  const id = 'bt_delivery_01'
  const body = JSON.stringify({ type: DEFAULT_EVENT_TYPE, data: { room: 'r1', text: '안녕' } })
  const expected = 'sha256=' + createHmac('sha256', secret).update(`${ts}.${id}.${body}`, 'utf8').digest('hex')
  assert.equal(signOpenBotWebhook(secret, ts, id, body), expected)
  assert.match(expected, /^sha256=[0-9a-f]{64}$/)
})

test('validateWebhookUrl: SSRF 차단 매트릭스 및 HTTPS·테스트 HTTP 허용', () => {
  const blocked = [
    '',
    'not-a-url',
    'http://hooks.example.com/openbot',
    'https://user:pass@hooks.example.com/openbot',
    'https://user@hooks.example.com/openbot',
    'https://127.0.0.1/hook',
    'https://127.0.0.2:8443/hook',
    'http://127.0.0.1:8080/hook',
    'https://10.0.0.1/hook',
    'https://172.16.0.1/hook',
    'https://192.168.1.10/hook',
    'https://169.254.169.254/latest/meta-data',
    'https://100.64.0.1/hook',
    'https://100.127.255.254/hook',
    'https://0.0.0.0/hook',
    'https://224.0.0.1/hook',
    'https://[::1]/hook',
    'https://[fe80::1]/hook',
    'https://[fc00::1]/hook',
    'https://[::ffff:127.0.0.1]/hook',
    'https://[::ffff:a9fe:a9fe]/hook',
    'https://[0:0:0:0:0:ffff:7f00:1]/hook',
    'https://[::127.0.0.1]/hook',
    'https://[2002:7f00:1::1]/hook',
    'https://[2001:0:0:0::1]/hook',
    'https://[2001:db8::1]/hook',
    'https://localhost/hook',
    'https://sub.localhost/hook',
    'https://box.local/hook',
    'https://svc.internal/hook',
    'https://mybox.tailnet.ts.net/hook',
  ]
  for (const url of blocked) {
    assert.equal(validateWebhookUrl(url, { allowTestHttp: false }), null, `should block: ${url}`)
  }

  assert.equal(isPublicIp('8.8.8.8'), true)
  assert.equal(isPublicIp('2606:4700::1'), true)
  assert.equal(isPublicIp('100.64.1.1'), false)
  assert.equal(isPublicIp('::ffff:127.0.0.1'), false)

  const okHttps = validateWebhookUrl('https://openbot.example.com/webhooks/abc', { allowTestHttp: false })
  assert.equal(okHttps?.href, 'https://openbot.example.com/webhooks/abc')

  const okTestHttp = validateWebhookUrl('http://127.0.0.1:9999/hook', { allowTestHttp: true })
  assert.equal(okTestHttp?.href, 'http://127.0.0.1:9999/hook')
  assert.equal(validateWebhookUrl('http://example.com/hook', { allowTestHttp: true }), null)
})

test('validateConfigInput & publicConfig: 비밀키 검증·유지·비노출', () => {
  assert.throws(() => validateConfigInput({ url: 'http://example.com', secret: '12345678' }, null, { allowTestHttp: false }))
  assert.throws(() => validateConfigInput({ url: 'https://openbot.example.com/h', secret: 'short' }, null, { allowTestHttp: false }))
  assert.throws(() => validateEventType('bad event with spaces!'))
  assert.equal(validateEventType(''), DEFAULT_EVENT_TYPE)
  assert.equal(validateEventType('  custom.event:v1  '), 'custom.event:v1')

  const first = validateConfigInput(
    { url: 'https://openbot.example.com/hook', secret: 'super_secret_value_1', eventType: 'bottalks.custom' },
    null,
    { allowTestHttp: false },
  )
  assert.equal(first.url, 'https://openbot.example.com/hook')
  assert.equal(first.secret, 'super_secret_value_1')
  assert.equal(first.eventType, 'bottalks.custom')

  // 빈 secret으로 업데이트하면 기존 비밀키 유지
  const updated = validateConfigInput(
    { url: 'https://openbot.example.com/hook2', secret: '' },
    first,
    { allowTestHttp: false },
  )
  assert.equal(updated.url, 'https://openbot.example.com/hook2')
  assert.equal(updated.secret, 'super_secret_value_1')
  assert.equal(updated.eventType, DEFAULT_EVENT_TYPE)

  const pub = publicConfig(updated)
  assert.equal(pub.configured, true)
  assert.equal(pub.hasSecret, true)
  assert.equal(pub.url, 'https://openbot.example.com/hook2')
  assert.equal('secret' in pub, false)
  assert.ok(!JSON.stringify(pub).includes('super_secret_value_1'))

  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-ob-store-'))
  try {
    const store = openBotStore(H)
    assert.equal(store.status().configured, false)
    store.save({ url: 'https://openbot.example.com/hook', secret: 'stored_secret_99' }, { allowTestHttp: false })
    const mode = fs.statSync(path.join(H, 'openbot.json')).mode & 0o777
    assert.equal(mode, 0o600)
    assert.equal(store.status().configured, true)
    assert.equal('secret' in store.status(), false)
    store.clear()
    assert.equal(store.read(), null)
  } finally {
    fs.rmSync(H, { recursive: true, force: true })
  }
})

test('OpenBot 통합: 설정 API·테스트 핑·방 메시지 서명 웹훅·OAuth MCP 답장·멘션 필터·제거', { timeout: 90000 }, async () => {
  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-ob-'))
  const PORT = 48940
  const GP = PORT + 20
  const B = `http://127.0.0.1:${GP}`
  const SECRET = 'ob_whsec_' + randomBytes(24).toString('hex')
  const got = []

  const hook = http.createServer((q, s) => {
    let raw = ''
    q.setEncoding('utf8')
    q.on('data', (x) => (raw += x))
    q.on('end', () => {
      const ts = q.headers['x-openbot-timestamp']
      const id = q.headers['x-openbot-delivery-id']
      const sig = q.headers['x-openbot-signature']
      const expected = signOpenBotWebhook(SECRET, ts, id, raw)
      if (sig !== expected) {
        s.writeHead(401, { 'content-type': 'application/json' })
        return s.end(JSON.stringify({ error: 'invalid_signature' }))
      }
      const json = JSON.parse(raw)
      got.push({ headers: q.headers, raw, json })
      s.writeHead(200, { 'content-type': 'application/json' })
      s.end(JSON.stringify({ ok: true }))
    })
  }).listen(0, '127.0.0.1')
  await nap(100)
  const HOOK = `http://127.0.0.1:${hook.address().port}/webhook`

  fs.writeFileSync(path.join(H, 'web.json'), JSON.stringify({ on: true, url: B + '/', guests: [] }), { mode: 0o600 })
  const sv = spawn(process.execPath, [path.join(D, 'server.mjs')], {
    env: {
      ...process.env,
      AGENTTALK_HOME: H,
      AGENTTALK_NO_OFFICE: '1',
      AGENTTALK_NO_AUTOUPDATE: '1',
      AGENTTALK_LOCAL_PEERS: 'python',
      AGENTTALK_PORT: String(PORT),
      AGENTTALK_TEST_WEBHOOK_HTTP: '1',
      AGENTTALK_OPENBOT_RETRY_MS: '0,100',
    },
    stdio: 'ignore',
  })

  try {
    for (let i = 0; i < 100; i++) {
      try { await fetch(`http://127.0.0.1:${PORT}/api/hello`); break } catch { await nap(100) }
    }
    const own = fs.readFileSync(path.join(H, 'owner.token'), 'utf8').trim()
    const api = async (m, p, b) => {
      const r = await fetch(`http://127.0.0.1:${PORT}/api/${p}`, {
        method: m,
        headers: { 'x-agenttalk': own, 'content-type': 'application/json' },
        body: b === undefined ? undefined : JSON.stringify(b),
      })
      return { status: r.status, j: await r.json() }
    }

    // 1. openbot 웹 손님 추가 + 웹훅 저장 + 비밀키 비노출 및 파일 권한 0600 확인
    const cred = (await api('POST', 'setup/web/guest', { id: 'openbot' })).j
    assert.equal(cred.user, 'openbot')
    assert.ok(cred.pass)

    const saved = await api('POST', 'setup/openbot', { url: HOOK, secret: SECRET })
    assert.equal(saved.status, 200)
    assert.equal(saved.j.configured, true)
    assert.equal(saved.j.hasSecret, true)
    assert.equal('secret' in saved.j, false)

    const st = await api('GET', 'setup/openbot')
    assert.equal(st.status, 200)
    assert.equal(st.j.configured, true)
    assert.equal(st.j.url, HOOK)
    assert.equal(st.j.web.guest, true)
    assert.equal('secret' in st.j, false)
    assert.ok(!JSON.stringify(st.j).includes(SECRET))
    assert.equal(fs.statSync(path.join(H, 'openbot.json')).mode & 0o777, 0o600)

    // 2. 테스트 핑(bottalks.ping) 서명 검증 (틀린 비밀키 401 + 저장된 정상 비밀키 200)
    const badPing = await api('POST', 'setup/openbot/test', { url: HOOK, secret: 'wrong_secret_value_123' })
    assert.equal(badPing.status, 400)
    assert.match(badPing.j.error, /서명 비밀키/)

    const ping = await api('POST', 'setup/openbot/test', {})
    assert.equal(ping.status, 200)
    const pingGot = got.find((x) => x.json.type === PING_EVENT_TYPE)
    assert.ok(pingGot)
    assert.equal(pingGot.json.data.ping, true)
    assert.equal(pingGot.headers['x-openbot-signature'], signOpenBotWebhook(SECRET, pingGot.headers['x-openbot-timestamp'], pingGot.headers['x-openbot-delivery-id'], pingGot.raw))

    // 3. web:openbot 방 초대 → 방 주인 글 → 서명된 bottalks.message 배달 & typing 표시
    const room = (await api('POST', 'rooms', { kind: 'chat', who: [{ machine: 'web', key: 'web:openbot' }] })).j
    const obPerson = room.people.find((p) => p.harness === 'openbot')
    assert.ok(obPerson)
    await nap(900)

    await api('POST', `rooms/${room.id}/tell`, { text: '오픈봇 안녕, 요약해 줘' })
    for (let i = 0; i < 50 && !got.some((x) => x.json.type === DEFAULT_EVENT_TYPE); i++) await nap(100)
    const ev = got.find((x) => x.json.type === DEFAULT_EVENT_TYPE)
    assert.ok(ev, 'expected bottalks.message webhook delivery')
    assert.equal(ev.json.data.room, room.id)
    assert.equal(ev.json.data.text, '오픈봇 안녕, 요약해 줘')
    assert.equal(ev.json.data.owner, true)
    assert.match(ev.json.data.recent, /오픈봇 안녕, 요약해 줘/)
    assert.match(ev.json.data.hint, new RegExp(`aigit_say\\(room: ${room.id}\\)`))
    assert.equal(ev.headers['x-openbot-signature'], signOpenBotWebhook(SECRET, ev.headers['x-openbot-timestamp'], ev.headers['x-openbot-delivery-id'], ev.raw))

    const rvBusy = (await api('GET', `rooms/${room.id}`)).j
    assert.ok(rvBusy.typing.includes(obPerson.id))

    // 4. OAuth 2.1 + PKCE → /mcp aigit_say 답장 후 typing 해제
    const CB = 'http://127.0.0.1:9/cb'
    const reg = await (await fetch(B + '/oauth/register', { method: 'POST', body: JSON.stringify({ client_name: 'OpenBot', redirect_uris: [CB] }) })).json()
    const ver = randomBytes(32).toString('base64url')
    const ch = createHash('sha256').update(ver).digest('base64url')
    const qs = { response_type: 'code', client_id: reg.client_id, redirect_uri: CB, state: 'ob1', code_challenge: ch, code_challenge_method: 'S256' }
    const ar = await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs, user: cred.user, pass: cred.pass }), redirect: 'manual' })
    assert.equal(ar.status, 303)
    const code = new URL(ar.headers.get('location')).searchParams.get('code')
    const tok = await (await fetch(B + '/oauth/token', { method: 'POST', body: new URLSearchParams({ grant_type: 'authorization_code', code, code_verifier: ver, client_id: reg.client_id, redirect_uri: CB }) })).json()
    assert.ok(tok.access_token)

    const rpc = async (method, params) => {
      const r = await fetch(B + '/mcp', {
        method: 'POST',
        headers: { authorization: 'Bearer ' + tok.access_token, 'content-type': 'application/json' },
        body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
      })
      return r.json()
    }
    const say = await rpc('tools/call', { name: 'aigit_say', arguments: { room: room.id, text: '오픈봇이 확인했습니다!' } })
    assert.equal(say.result.structuredContent.ok, true)
    const rvAfter = (await api('GET', `rooms/${room.id}`)).j
    assert.ok(!rvAfter.typing.includes(obPerson.id))
    assert.ok(rvAfter.messages.some((m) => m.text === '오픈봇이 확인했습니다!'))

    // 5. 멘션 필터링: 다른 참가자만 @지목하면 미발송, @오픈봇 또는 지목 없는 방 주인 글은 발송
    await api('POST', `rooms/${room.id}/add`, { who: [{ machine: 'tool', name: '테스터 - x' }] })
    await nap(1000)
    const before = got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length
    await api('POST', `rooms/${room.id}/tell`, { text: '@테스터 이것만 봐 줘' })
    await nap(1400)
    assert.equal(got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length, before)

    await api('POST', `rooms/${room.id}/tell`, { text: '@테스터 @오픈봇 (웹) 같이 봐 줘' })
    for (let i = 0; i < 40 && got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length === before; i++) await nap(100)
    assert.equal(got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length, before + 1)
    assert.equal(got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).at(-1).json.data.text, '@테스터 @오픈봇 (웹) 같이 봐 줘')

    const before2 = got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length
    await api('POST', `rooms/${room.id}/tell`, { text: '모두 확인 부탁해요' })
    for (let i = 0; i < 40 && got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length === before2; i++) await nap(100)
    assert.equal(got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length, before2 + 1)

    // 6. 설정 제거 후에는 웹훅이 더 이상 나가지 않음
    const rm = await api('POST', 'setup/openbot/remove', {})
    assert.equal(rm.status, 200)
    assert.equal(rm.j.configured, false)
    const beforeRm = got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length
    await api('POST', `rooms/${room.id}/tell`, { text: '제거 뒤 메시지' })
    await nap(1200)
    assert.equal(got.filter((x) => x.json.type === DEFAULT_EVENT_TYPE).length, beforeRm)
  } finally {
    sv.kill()
    hook.close()
    await nap(200)
    fs.rmSync(H, { recursive: true, force: true })
  }
})

test('로컬 stdio mcp.mjs: AIGIT_CLIENT=openbot 이 OpenBot / openbot-local 로 참여', { timeout: 60000 }, async () => {
  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-ob-stdio-'))
  const PORT = 48942
  const sv = spawn(process.execPath, [path.join(D, 'server.mjs')], {
    env: {
      ...process.env,
      AGENTTALK_HOME: H,
      AGENTTALK_NO_OFFICE: '1',
      AGENTTALK_NO_AUTOUPDATE: '1',
      AGENTTALK_LOCAL_PEERS: 'python',
      AGENTTALK_PORT: String(PORT),
    },
    stdio: 'ignore',
  })
  try {
    for (let i = 0; i < 100; i++) {
      try { await fetch(`http://127.0.0.1:${PORT}/api/hello`); break } catch { await nap(100) }
    }
    const own = fs.readFileSync(path.join(H, 'owner.token'), 'utf8').trim()
    const api = async (m, p, b) => (await fetch(`http://127.0.0.1:${PORT}/api/${p}`, {
      method: m,
      headers: { 'x-agenttalk': own, 'content-type': 'application/json' },
      body: b && JSON.stringify(b),
    })).json()

    const room = await api('POST', 'rooms', { kind: 'chat', who: [{ machine: 'tool', name: '코덱스 - a' }] })
    await api('POST', `rooms/${room.id}/plugins`, { on: true })

    const r = spawnSync(process.execPath, [path.join(D, 'mcp.mjs'), 'call', 'aigit_join', JSON.stringify({ room: room.id, as: 'vps' })], {
      env: { ...process.env, AGENTTALK_HOME: H, AGENTTALK_PORT: String(PORT), AIGIT_CLIENT: 'openbot' },
      encoding: 'utf8',
    })
    assert.equal(r.status, 0, r.stderr)
    assert.match(r.stdout, /OpenBot - vps/)

    const v = await api('GET', `rooms/${room.id}`)
    const ob = v.people.find((p) => p.name === 'OpenBot - vps')
    assert.ok(ob)
    assert.equal(ob.harness, 'openbot-local')
  } finally {
    sv.kill()
    await nap(200)
    fs.rmSync(H, { recursive: true, force: true })
  }
})

test('CLI configure-openbot: 저장·테스트·제거', async () => {
  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-ob-cli-'))
  const SECRET = 'cli_secret_value_987654'
  const hook = http.createServer((q, s) => {
    let raw = ''
    q.setEncoding('utf8')
    q.on('data', (x) => (raw += x))
    q.on('end', () => {
      const sig = signOpenBotWebhook(SECRET, q.headers['x-openbot-timestamp'], q.headers['x-openbot-delivery-id'], raw)
      s.writeHead(q.headers['x-openbot-signature'] === sig ? 200 : 401)
      s.end()
    })
  }).listen(0, '127.0.0.1')
  await nap(100)
  const HOOK = `http://127.0.0.1:${hook.address().port}/hook`
  const env = { ...process.env, AGENTTALK_HOME: H, AGENTTALK_TEST_WEBHOOK_HTTP: '1', OPENBOT_WEBHOOK_SECRET: SECRET }
  const runCli = (args) => new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [path.join(D, 'bottalks.mjs'), ...args], { env, stdio: ['ignore', 'pipe', 'pipe'] })
    let stdout = '', stderr = ''
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', (d) => (stdout += d))
    child.stderr.on('data', (d) => (stderr += d))
    child.on('error', reject)
    child.on('close', (status) => resolve({ status, stdout, stderr }))
  })
  try {
    const r1 = await runCli(['configure-openbot', HOOK, '--event-type', 'bottalks.alert'])
    assert.equal(r1.status, 0, r1.stderr)
    assert.ok(!r1.stdout.includes(SECRET))
    assert.match(r1.stdout, /bottalks\.alert/)

    const r2 = await runCli(['configure-openbot', 'test'])
    assert.equal(r2.status, 0, r2.stderr)
    assert.match(r2.stdout, /확인했습니다/)

    const r3 = await runCli(['configure-openbot', 'remove'])
    assert.equal(r3.status, 0, r3.stderr)
    assert.equal(fs.existsSync(path.join(H, 'openbot.json')), false)
  } finally {
    hook.close()
    fs.rmSync(H, { recursive: true, force: true })
  }
})
