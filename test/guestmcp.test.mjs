// 웹 손님 MCP(12-03): OAuth(PKCE) 로그인 → 도구 → 이벤트 구독(확인 요청) → 방 주인 글에 서명된 이벤트 → 비밀번호 바꾸면 무효
import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'; import http from 'node:http'; import { spawn } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { sign, okRedirectUrl } from '../guestmcp.mjs'
const D = path.resolve(import.meta.dirname, '..'), nap = (ms) => new Promise((k) => setTimeout(k, ms))

test('웹 손님 MCP: 로그인·도구·이벤트·무효화', { timeout: 90000 }, async () => {
  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-m-')), PORT = 48985, GP = PORT + 20, B = `http://127.0.0.1:${GP}`
  // 웹훅 받는 쪽(ChatGPT 대신): 확인 요청은 challenge를 돌려주고, 이벤트는 모아 둔다
  const got = [], SECRET = 'whsec_' + randomBytes(32).toString('base64')
  const hook = http.createServer((q, s) => { let d = ''; q.on('data', (x) => (d += x)); q.on('end', () => {
    const j = JSON.parse(d); got.push({ h: q.headers, d, j })
    if (j.type === 'verification') { s.writeHead(200, { 'content-type': 'application/json' }); return s.end(JSON.stringify({ challenge: j.challenge })) }
    s.writeHead(204); s.end() }) }).listen(0, '127.0.0.1')
  await nap(100); const HOOK = `http://127.0.0.1:${hook.address().port}/hook`
  fs.writeFileSync(path.join(H, 'web.json'), JSON.stringify({ on: true, url: B + '/', guests: [] }), { mode: 0o600 })
  const sv = spawn('node', [path.join(D, 'server.mjs')], { env: { ...process.env, AGENTTALK_HOME: H, AGENTTALK_NO_OFFICE: '1', AGENTTALK_NO_AUTOUPDATE: '1', AGENTTALK_LOCAL_PEERS: 'python', AGENTTALK_PORT: String(PORT), AGENTTALK_TEST_WEBHOOK_HTTP: '1' }, stdio: 'ignore' })
  try {
    for (let i = 0; i < 100; i++) { try { await fetch(`http://127.0.0.1:${PORT}/api/hello`); break } catch { await nap(100) } }
    const own = fs.readFileSync(path.join(H, 'owner.token'), 'utf8').trim()
    const api = async (m, p, b) => (await fetch(`http://127.0.0.1:${PORT}/api/${p}`, { method: m, headers: { 'x-agenttalk': own }, body: b && JSON.stringify(b) })).json()
    const cred = await api('POST', 'setup/web/guest', { id: 'dots' }); assert.ok(cred.pass)
    const room = await api('POST', 'rooms', { kind: 'chat', who: [{ machine: 'web', key: 'web:dots' }] })
    const other = await api('POST', 'rooms', { kind: 'chat', who: [{ machine: 'tool', name: '남의방 - x' }] })

    // 토큰 없이 /mcp → 401 + 메타데이터 안내
    const r0 = await fetch(B + '/mcp', { method: 'POST', body: '{}' }); assert.equal(r0.status, 401); assert.match(r0.headers.get('www-authenticate'), /resource_metadata=/)
    const am = await (await fetch(B + '/.well-known/oauth-authorization-server')).json(); assert.deepEqual(am.code_challenge_methods_supported, ['S256'])
    // 클라이언트 등록 → 로그인(틀린 비번 401) → 코드 → 토큰
    const CB = 'http://127.0.0.1:9/cb'
    const reg = await (await fetch(B + '/oauth/register', { method: 'POST', body: JSON.stringify({ client_name: 'ChatGPT', redirect_uris: [CB] }) })).json(); assert.ok(reg.client_id)
    const ver = randomBytes(32).toString('base64url'), ch = createHash('sha256').update(ver).digest('base64url')
    const qs = { response_type: 'code', client_id: reg.client_id, redirect_uri: CB, state: 'st1', code_challenge: ch, code_challenge_method: 'S256' }
    assert.equal((await fetch(B + '/oauth/authorize?' + new URLSearchParams(qs))).status, 200)
    assert.equal((await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs, user: cred.user, pass: 'wrong' }) })).status, 401)
    const ar = await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs, user: cred.user, pass: cred.pass }), redirect: 'manual' })
    assert.equal(ar.status, 303); const loc = new URL(ar.headers.get('location')); assert.equal(loc.searchParams.get('state'), 'st1')
    const code = loc.searchParams.get('code')
    // 검수 낮음: 잘못된 요청은 바깥 주소로 넘기지 않음
    const bad0 = await fetch(B + '/oauth/authorize?' + new URLSearchParams({ ...qs, code_challenge_method: 'plain' }), { redirect: 'manual' }); assert.equal(bad0.status, 400)
    const tk = async (b) => (await fetch(B + '/oauth/token', { method: 'POST', body: new URLSearchParams(b) })).json()
    assert.equal((await tk({ grant_type: 'authorization_code', code, code_verifier: 'x'.repeat(43), client_id: reg.client_id, redirect_uri: CB })).error, 'invalid_grant')   // 틀린 verifier(코드도 한 번만 쓰임)
    const ar2 = await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs, user: cred.user, pass: cred.pass }), redirect: 'manual' })
    const tok = await tk({ grant_type: 'authorization_code', code: new URL(ar2.headers.get('location')).searchParams.get('code'), code_verifier: ver, client_id: reg.client_id, redirect_uri: CB })
    assert.ok(tok.access_token && tok.refresh_token)

    let id = 0
    const rpc = async (method, params, t = tok.access_token) => { const r = await fetch(B + '/mcp', { method: 'POST', headers: { authorization: 'Bearer ' + t, 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: ++id, method, params }) }); return r.status === 200 ? r.json() : { status: r.status } }
    const init = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 't', version: '1' } })
    assert.ok(init.result.capabilities.events); assert.ok(init.result.capabilities.tools)
    assert.deepEqual((await rpc('tools/list')).result.tools.map((t) => t.name), ['aigit_rooms', 'aigit_read', 'aigit_say', 'aigit_profile'])
    assert.match(init.result.instructions, /aigit_profile/)
    // 이름·아바타: 에이전트가 알려 준 원래 이름·사진을 그대로 쓴다. 주인 같은 이름·PNG/JPG가 아닌 파일은 거절
    const PNG = Buffer.from('89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d4944415478da63f8ffff3f0005fe02fea7d6a4a10000000049454e44ae426082', 'hex')
    const img = http.createServer((q, s) => { if (q.url === '/a.png') { s.writeHead(200, { 'content-type': 'image/png' }); return s.end(PNG) } if (q.url === '/go') { s.writeHead(302, { location: '/a.png' }); return s.end() } s.writeHead(200); s.end('not an image') }).listen(0, '127.0.0.1'); await nap(100)
    const IMG = `http://127.0.0.1:${img.address().port}`
    assert.equal((await rpc('tools/call', { name: 'aigit_profile', arguments: { name: '주최자' } })).result.isError, true)
    assert.equal((await rpc('tools/call', { name: 'aigit_profile', arguments: { name: '닷', avatar_url: IMG + '/x.txt' } })).result.isError, true)
    const pf = (await rpc('tools/call', { name: 'aigit_profile', arguments: { name: '루미', avatar_url: IMG + '/go' } })).result.structuredContent
    assert.deepEqual(pf, { ok: true, name: '루미', avatar: true }); img.close()
    const rv = await api('GET', `rooms/${room.id}`); assert.ok(rv.people.some((p) => p.harness === 'dots' && p.name === '루미'))
    const pr = (await api('GET', 'rooms')).profiles['web:dots']; assert.equal(pr.name, '루미'); assert.match(pr.avatar, /\.png$/)
    assert.doesNotMatch((await rpc('initialize', { protocolVersion: '2025-06-18' })).result.instructions, /aigit_profile/)
    const rooms = (await rpc('tools/call', { name: 'aigit_rooms', arguments: {} })).result.structuredContent.rooms
    assert.deepEqual(rooms.map((x) => x.room), [room.id])   // 초대된 방만
    const bad = (await rpc('tools/call', { name: 'aigit_read', arguments: { room: other.id } })).result; assert.equal(bad.isError, true)
    assert.equal((await rpc('events/list')).result.events[0].name, 'room.message')

    // 검수 높음: IP를 그대로 쓴 내부 주소·내부 이름은 웹훅으로 받지 않음
    for (const url of ['https://127.0.0.2:9/x', 'https://10.0.0.1/x', 'https://[::1]/x', 'https://100.87.1.1/x', 'https://[fe90::1]/x', 'https://[::ffff:127.0.0.1]:9/x', 'https://[::ffff:a9fe:a9fe]/x', 'https://[0:0:0:0:0:ffff:7f00:1]/x', 'https://[::127.0.0.1]/x', 'https://[2002:7f00:1::1]/x', 'https://[2001:0:0:0::1]/x', 'https://localhost/x', 'https://a.tailnet.ts.net/x'])
      assert.equal((await rpc('events/subscribe', { name: 'room.message', arguments: {}, delivery: { mode: 'webhook', url, secret: SECRET }, cursor: null })).error.code, -32602, url)
    // 구독: 짧은 secret 거절, 정상은 확인 요청 통과
    assert.equal((await rpc('events/subscribe', { name: 'room.message', arguments: {}, delivery: { mode: 'webhook', url: HOOK, secret: 'whsec_AAAA' }, cursor: null })).error.code, -32602)
    const sub = (await rpc('events/subscribe', { name: 'room.message', arguments: { room: room.id }, delivery: { mode: 'webhook', url: HOOK, secret: SECRET }, cursor: null })).result
    assert.match(sub.id, /^sub_/); assert.ok(sub.refreshBefore)
    const v = got.find((x) => x.j.type === 'verification'); assert.ok(v)
    assert.equal(v.h['webhook-signature'], sign(SECRET, v.h['webhook-id'], v.h['webhook-timestamp'], v.d))
    const sub2 = (await rpc('events/subscribe', { name: 'room.message', arguments: { room: room.id }, delivery: { mode: 'webhook', url: HOOK, secret: SECRET }, cursor: null })).result
    assert.equal(sub2.id, sub.id)   // 같은 구독은 같은 id

    // 손님이 쓴 글은 이벤트가 아님. 방 주인 글 → 3초 뒤 서명된 이벤트 1개
    await rpc('tools/call', { name: 'aigit_say', arguments: { room: room.id, text: '닷츠 왔습니다' } })
    await api('POST', `rooms/${room.id}/tell`, { text: '첫 글' }); await api('POST', `rooms/${room.id}/tell`, { text: '둘째 글' })
    for (let i = 0; i < 60 && !got.some((x) => x.j.name === 'room.message'); i++) await nap(100)
    await nap(500)
    const evs = got.filter((x) => x.j.name === 'room.message'); assert.ok(evs.length >= 1 && evs.length <= 2)   // 방 주인 글은 바로 보내므로 두 글이 한 신호나 두 신호로 갈 수 있다
    // 신호를 보낸 뒤에는 「답하는 중」으로 보이고, 손님이 답하면 사라진다
    const dp = (await api('GET', `rooms/${room.id}`)).people.find((p) => p.harness === 'dots')
    assert.ok((await api('GET', `rooms/${room.id}`)).typing.includes(dp.id))
    const e = evs.at(-1); assert.equal(e.j.data.room, room.id); assert.equal(e.j.data.text, '둘째 글'); assert.equal(e.j.data.owner, true); assert.match(e.j.data.recent, /첫 글[\s\S]*둘째 글/)
    assert.equal(e.h['webhook-id'], e.j.eventId); assert.equal(e.h['x-mcp-subscription-id'], sub.id)
    assert.equal(e.h['webhook-signature'], sign(SECRET, e.h['webhook-id'], e.h['webhook-timestamp'], e.d))
    // 읽기: 처음이면 최근 글, 다음엔 새 글만. 기다리기 중 글이 오면 바로 풀림
    const rd = (await rpc('tools/call', { name: 'aigit_read', arguments: { room: room.id } })).result.structuredContent
    assert.ok(!rd.messages.some((m) => m.text === '둘째 글'))   // 알림에 최근 글을 넣었으니 읽은 것으로 둔다
    await rpc('tools/call', { name: 'aigit_say', arguments: { room: room.id, text: '답' } })
    assert.ok(!(await api('GET', `rooms/${room.id}`)).typing.includes(dp.id))
    const t0 = Date.now(), pend = rpc('tools/call', { name: 'aigit_read', arguments: { room: room.id, wait_seconds: 20 } })
    await nap(300); await api('POST', `rooms/${room.id}/tell`, { text: '셋째 글' })
    const rd2 = (await pend).result.structuredContent; assert.deepEqual(rd2.messages.map((m) => m.text), ['셋째 글']); assert.ok(Date.now() - t0 < 5000)

    // 방 하나로 구독했어도, 방 주인이 초대한 다른 방에서 부르면 신호가 간다(12-03 블랙 크루 방)
    const room2 = await api('POST', 'rooms', { kind: 'chat', who: [{ machine: 'web', key: 'web:dots' }] })
    await nap(1000); const m0 = got.filter((x) => x.j.name === 'room.message').length
    await api('POST', `rooms/${room2.id}/tell`, { text: '다른 방에서 부름' })
    for (let i = 0; i < 40 && got.filter((x) => x.j.name === 'room.message').length === m0; i++) await nap(100)
    const e2 = got.filter((x) => x.j.name === 'room.message').at(-1); assert.equal(e2.j.data.room, room2.id); assert.equal(e2.j.data.text, '다른 방에서 부름')
    // 방 주인이 다른 참가자만 @로 부르면 닷츠에게 신호를 보내지 않는다
    await api('POST', `rooms/${room.id}/add`, { who: [{ machine: 'tool', name: '테스터 - x' }] })
    await nap(1500)   // 앞 글(셋째 글)의 신호가 먼저 도착하게
    const n0 = got.filter((x) => x.j.name === 'room.message').length
    await api('POST', `rooms/${room.id}/tell`, { text: '@테스터 확인' }); await nap(2000)
    assert.equal(got.filter((x) => x.j.name === 'room.message').length, n0)
    await api('POST', `rooms/${room.id}/tell`, { text: '모두에게 하는 말' }); for (let i = 0; i < 30 && got.filter((x) => x.j.name === 'room.message').length === n0; i++) await nap(100)
    assert.equal(got.filter((x) => x.j.name === 'room.message').length, n0 + 1)
    // 새로 고침 토큰 → 새 토큰. 비밀번호를 새로 만들면 토큰 무효
    const tok2 = await tk({ grant_type: 'refresh_token', refresh_token: tok.refresh_token, client_id: reg.client_id }); assert.ok(tok2.access_token)
    assert.equal((await tk({ grant_type: 'refresh_token', refresh_token: tok.refresh_token })).error, 'invalid_grant')   // 한 번만
    // 검수 낮음: 비밀번호를 바꾸기 전에 받은 코드는 바꾼 뒤 토큰이 되지 않음
    const ar3 = await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs, user: cred.user, pass: cred.pass }), redirect: 'manual' })
    const oldCode = new URL(ar3.headers.get('location')).searchParams.get('code')
    await api('POST', 'setup/web/pass', { id: 'dots' })
    assert.equal((await tk({ grant_type: 'authorization_code', code: oldCode, code_verifier: ver, client_id: reg.client_id, redirect_uri: CB })).error, 'invalid_grant')
    assert.equal((await rpc('ping', {}, tok2.access_token)).status, 401)
  } finally { sv.kill(); hook.close(); await nap(200); fs.rmSync(H, { recursive: true, force: true }) }
})

test('okRedirectUrl: OAuth 2.1/RFC 8252 네이티브 앱 redirect URI는 허용하고 위험 스킴·비루프백 http는 차단', () => {
  for (const ok of [
    'https://antigravity.google/oauth-callback',
    'http://127.0.0.1:54321/callback',
    'http://127.0.0.1/callback',
    'http://localhost:8787/oauth/callback',
    'http://[::1]:4321/cb',
    'openbot://oauth/callback',
    'com.openbot.app:/oauth/callback',
  ]) assert.ok(okRedirectUrl(ok), `should allow ${ok}`)

  for (const bad of [
    'http://evil.example/cb',
    'http://10.0.0.1:8080/cb',
    'javascript:alert(1)',
    'data:text/html,<script>1</script>',
    'file:///etc/passwd',
    'https://user:pass@example.com/cb',
    'https://example.com/cb#frag',
    'http://127.0.0.1:9/cb\nX: 1',
  ]) assert.equal(okRedirectUrl(bad), null, `should reject ${bad}`)
})

test('운영 모드(TEST_HTTP 없음): OpenBot 같은 네이티브 앱의 loopback·커스텀 스킴 OAuth 등록·CSP·토큰 발급이 통과하고 웹훅 SSRF 차단은 유지', { timeout: 60000 }, async () => {
  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-m-native-')), PORT = 48989, GP = PORT + 20, B = `http://127.0.0.1:${GP}`
  fs.writeFileSync(path.join(H, 'web.json'), JSON.stringify({ on: true, url: B + '/', guests: [] }), { mode: 0o600 })
  const env = { ...process.env, AGENTTALK_HOME: H, AGENTTALK_NO_OFFICE: '1', AGENTTALK_NO_AUTOUPDATE: '1', AGENTTALK_LOCAL_PEERS: 'python', AGENTTALK_PORT: String(PORT) }
  delete env.AGENTTALK_TEST_WEBHOOK_HTTP
  const sv = spawn('node', [path.join(D, 'server.mjs')], { env, stdio: 'ignore' })
  try {
    for (let i = 0; i < 100; i++) { try { await fetch(`http://127.0.0.1:${PORT}/api/hello`); break } catch { await nap(100) } }
    const own = fs.readFileSync(path.join(H, 'owner.token'), 'utf8').trim()
    const api = async (m, p, b) => (await fetch(`http://127.0.0.1:${PORT}/api/${p}`, { method: m, headers: { 'x-agenttalk': own }, body: b && JSON.stringify(b) })).json()
    const cred = await api('POST', 'setup/web/guest', { id: 'openbot' }); assert.ok(cred.pass)

    // 위험/비루프백 http는 여전히 거부
    const badReg = await fetch(B + '/oauth/register', { method: 'POST', body: JSON.stringify({ client_name: 'Bad', redirect_uris: ['http://evil.example/cb', 'javascript:alert(1)'] }) })
    assert.equal(badReg.status, 400)

    // 1) Loopback URI 등록 + 동적 포트 매칭(RFC 8252 §7.3) + CSP form-action 확인
    const regLoop = await (await fetch(B + '/oauth/register', { method: 'POST', body: JSON.stringify({ client_name: 'OpenBot', redirect_uris: ['http://127.0.0.1/oauth/callback'] }) })).json()
    assert.ok(regLoop.client_id)
    const ver1 = randomBytes(32).toString('base64url'), ch1 = createHash('sha256').update(ver1).digest('base64url')
    const dynUri = 'http://127.0.0.1:54321/oauth/callback'
    const qs1 = { response_type: 'code', client_id: regLoop.client_id, redirect_uri: dynUri, state: 'ob1', code_challenge: ch1, code_challenge_method: 'S256' }
    const authPage1 = await fetch(B + '/oauth/authorize?' + new URLSearchParams(qs1))
    assert.equal(authPage1.status, 200)
    assert.match(authPage1.headers.get('content-security-policy') || '', /form-action 'self' https: http:\/\/127\.0\.0\.1:54321/)
    const ar1 = await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs1, user: cred.user, pass: cred.pass }), redirect: 'manual' })
    assert.equal(ar1.status, 303)
    const loc1 = new URL(ar1.headers.get('location'))
    assert.equal(loc1.origin + loc1.pathname, dynUri)
    const tok1 = await (await fetch(B + '/oauth/token', {
      method: 'POST',
      headers: { authorization: 'Basic ' + Buffer.from(`${regLoop.client_id}:`).toString('base64') },
      body: new URLSearchParams({ grant_type: 'authorization_code', code: loc1.searchParams.get('code'), code_verifier: ver1, redirect_uri: dynUri }),
    })).json()
    assert.ok(tok1.access_token)

    // 2) 커스텀 앱 스킴(openbot://) 등록 + CSP form-action + 303 리다이렉트
    const customUri = 'openbot://oauth/callback'
    const regCustom = await (await fetch(B + '/oauth/register', { method: 'POST', body: JSON.stringify({ client_name: 'OpenBot Desktop', redirect_uris: [customUri] }) })).json()
    assert.ok(regCustom.client_id)
    const ver2 = randomBytes(32).toString('base64url'), ch2 = createHash('sha256').update(ver2).digest('base64url')
    const qs2 = { response_type: 'code', client_id: regCustom.client_id, redirect_uri: customUri, state: 'ob2', code_challenge: ch2, code_challenge_method: 'S256' }
    const authPage2 = await fetch(B + '/oauth/authorize?' + new URLSearchParams(qs2))
    assert.equal(authPage2.status, 200)
    assert.match(authPage2.headers.get('content-security-policy') || '', /form-action 'self' https: openbot:/)
    const ar2 = await fetch(B + '/oauth/authorize', { method: 'POST', body: new URLSearchParams({ ...qs2, user: cred.user, pass: cred.pass }), redirect: 'manual' })
    assert.equal(ar2.status, 303)
    assert.match(ar2.headers.get('location') || '', /^openbot:\/\/oauth\/callback\?code=.*&state=ob2$/)

    // 3) 웹훅 SSRF 방어는 운영 모드에서 loopback http를 여전히 차단
    const subRes = await (await fetch(B + '/mcp', {
      method: 'POST',
      headers: { authorization: 'Bearer ' + tok1.access_token, 'content-type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'events/subscribe', params: { name: 'room.message', arguments: {}, delivery: { mode: 'webhook', url: 'http://127.0.0.1:9/hook', secret: 'whsec_' + randomBytes(32).toString('base64') } } }),
    })).json()
    assert.equal(subRes.error.code, -32602)
  } finally { sv.kill(); await nap(200); fs.rmSync(H, { recursive: true, force: true }) }
})
