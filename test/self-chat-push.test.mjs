import assert from 'node:assert/strict'
import { createPublicKey, verify } from 'node:crypto'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'
import vm from 'node:vm'
import { openSelfChatPush } from '../self-chat-push.mjs'

const actionError = (message, status = 400) => Object.assign(new Error(message), { status })
const origin = 'https://bottalks.test.ts.net:48610'
const endpoint = 'https://fcm.googleapis.com/fcm/send/example-test:abcdefghijklmnop'

test('a restart sends a signed, empty wake signal to the previously enrolled Chrome endpoint', { timeout: 5000 }, async t => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'bottalks-push-'))
  t.after(() => fs.rm(home, { recursive: true, force: true }))
  const settings = { home, bad: actionError, serveUrl: () => origin }
  const enrolling = openSelfChatPush(settings)
  const { publicKey } = enrolling.route('GET', [], {})
  const raw = Buffer.from(publicKey, 'base64url')
  assert.equal(raw.length, 65)
  assert.throws(() => enrolling.route('POST', ['subscribe'], { endpoint: 'https://example.com/' }), /Chrome/)
  enrolling.route('POST', ['subscribe'], { endpoint })
  enrolling.route('POST', ['subscribe'], { endpoint })
  const file = path.join(home, 'self-chat-push.json')
  assert.equal((await fs.stat(file)).mode & 0o777, 0o600)

  const sent = Promise.withResolvers()
  const calls = []
  const waking = openSelfChatPush({
    ...settings,
    request: async (url, options) => {
      if (String(url) === origin + '/api/hello') return Response.json({ pid: process.pid })
      calls.push({ url, options })
      sent.resolve()
      return new Response(null, { status: 410 })
    },
  })
  assert.equal(waking.route('GET', [], {}).publicKey, publicKey)
  const stop = waking.start()
  t.after(stop)
  await sent.promise

  assert.equal(calls.length, 1)
  const [{ url, options }] = calls
  assert.equal(url, endpoint)
  assert.equal(options.method, 'POST')
  assert.equal(options.redirect, 'error')
  assert.equal(options.body, undefined)
  assert.equal(options.headers['Content-Length'], '0')
  assert.equal(options.headers['x-agenttalk'], undefined)
  const [, jwt, signingKey] = /^vapid t=([^,]+), k=(.+)$/.exec(options.headers.Authorization)
  assert.equal(signingKey, publicKey)
  const [header, claims, signature] = jwt.split('.')
  assert.deepEqual(JSON.parse(Buffer.from(header, 'base64url')), { typ: 'JWT', alg: 'ES256' })
  const token = JSON.parse(Buffer.from(claims, 'base64url'))
  assert.equal(token.aud, 'https://fcm.googleapis.com')
  assert.equal(token.sub, origin + '/')
  assert.ok(token.exp > Math.floor(Date.now() / 1000))
  const key = createPublicKey({ format: 'jwk', key: {
    kty: 'EC', crv: 'P-256',
    x: raw.subarray(1, 33).toString('base64url'),
    y: raw.subarray(33).toString('base64url'),
  } })
  assert.ok(verify('sha256', Buffer.from(header + '.' + claims), { key, dsaEncoding: 'ieee-p1363' }, Buffer.from(signature, 'base64url')))
  let endpoints
  for (let i = 0; i < 10; i++) {
    endpoints = JSON.parse(await fs.readFile(file)).endpoints
    if (!endpoints.length) break
    await delay(10)
  }
  assert.deepEqual(endpoints, [])
})

test('push sync uploads pending notes without an open app and shows only the result', async () => {
  const handlers = {}
  const notifications = []
  const retry = []
  const note = { id: 'note-id', text: '비공개 메모', at: 123, owner: 'owner-key' }
  const queue = [note]
  let connected = false
  const context = {
    navigator: { language: 'ko' },
    AbortSignal,
    importScripts() {},
    self: {
      addEventListener: (type, handler) => { handlers[type] = handler },
      clients: { matchAll: async () => [] },
      registration: {
        sync: { register: async tag => retry.push(tag) },
        showNotification: async (title, options) => notifications.push({ title, ...options }),
      },
    },
    selfChatOutbox: {
      syncTag: 'bottalks-self-chat-notes',
      list: async () => [...queue],
      async flush(rows, send, received) {
        for (const { owner, ...item } of rows) {
          await send(item, owner)
          queue.shift()
          received()
        }
      },
    },
    selfChatMedia: { submit: (note, post) => post('self-chat/notes', note) },
    async fetch(url, request) {
      assert.equal(url, '/api/self-chat/notes')
      assert.equal(request.headers['x-agenttalk'], note.owner)
      assert.equal(JSON.parse(request.body).text, note.text)
      if (!connected) throw new Error('Mac offline')
      return Response.json({ notes: [{ id: note.id, text: note.text }] })
    },
  }
  vm.runInNewContext(await fs.readFile(new URL('../sw.js', import.meta.url), 'utf8'), context)
  const push = async () => {
    let work
    handlers.push({ waitUntil: promise => { work = promise } })
    await work
  }
  await push()
  assert.equal(queue.length, 1)
  assert.deepEqual(retry, ['bottalks-self-chat-notes'])
  connected = true
  await push()
  assert.equal(queue.length, 0)
  assert.equal(notifications[1].body, '메모 1개를 동기화했어요.')
  assert.ok(!notifications.some(notification => notification.body.includes(note.text)))
})

test('modern Chrome /wp/ endpoint is accepted and wake() immediately re-triggers delivery without restart', { timeout: 5000 }, async t => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'bottalks-push-wp-'))
  t.after(() => fs.rm(home, { recursive: true, force: true }))
  const wpEndpoint = 'https://fcm.googleapis.com/wp/example-token_1234567890'
  const calls = []
  let resolveFirst
  const firstBatch = new Promise(resolve => { resolveFirst = resolve })

  const push = openSelfChatPush({
    home,
    bad: actionError,
    serveUrl: () => origin,
    request: async (url, options) => {
      if (String(url) === origin + '/api/hello') return Response.json({ pid: process.pid })
      calls.push({ url: String(url), options })
      if (calls.length === 2) resolveFirst()
      return new Response(null, { status: 201 })
    },
  })

  const { publicKey } = push.route('GET', [], {})
  const raw = Buffer.from(publicKey, 'base64url')
  push.route('POST', ['subscribe'], { endpoint })
  push.route('POST', ['subscribe'], { endpoint: wpEndpoint })

  const stop = push.start()
  t.after(stop)
  await firstBatch

  assert.equal(calls.length, 2)
  assert.deepEqual(calls.map(c => c.url).sort(), [endpoint, wpEndpoint].sort())
  for (const { options } of calls) {
    assert.equal(options.method, 'POST')
    assert.equal(options.headers['Content-Length'], '0')
    const [, jwt, signingKey] = /^vapid t=([^,]+), k=(.+)$/.exec(options.headers.Authorization)
    assert.equal(signingKey, publicKey)
    const [header, claims, signature] = jwt.split('.')
    const key = createPublicKey({
      format: 'jwk',
      key: {
        kty: 'EC', crv: 'P-256',
        x: raw.subarray(1, 33).toString('base64url'),
        y: raw.subarray(33).toString('base64url'),
      },
    })
    assert.ok(verify('sha256', Buffer.from(header + '.' + claims), { key, dsaEncoding: 'ieee-p1363' }, Buffer.from(signature, 'base64url')))
  }

  const wakeResult = await push.wake()
  assert.deepEqual(wakeResult, { ok: true, pending: 2 })
  assert.equal(calls.length, 4)
  assert.deepEqual(calls.slice(2).map(c => c.url).sort(), [endpoint, wpEndpoint].sort())

  const routeWake = push.route('POST', ['wake'], {})
  assert.deepEqual(routeWake, { ok: true, count: 2 })
})

test('selfchatpush.js pads base64url VAPID key for strict atob and explains non-secure HTTP context', async () => {
  const source = await fs.readFile(new URL('../assets/selfchatpush.js', import.meta.url), 'utf8')
  const makeDom = () => {
    const els = {
      'note-push-settings': { hidden: true },
      'note-push-title': { textContent: '' },
      'note-push': {
        disabled: false,
        textContent: '',
        attrs: {},
        setAttribute(k, v) { this.attrs[k] = v },
      },
      'note-push-status': { textContent: '' },
    }
    return { els, $: id => els[id] }
  }

  // 1) Non-secure HTTP context still shows section with disabled button and HTTPS guidance
  {
    const { els, $ } = makeDom()
    const ctx = {
      window: { isSecureContext: false },
      navigator: {},
      localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
      atob: globalThis.atob,
      Uint8Array,
    }
    vm.runInNewContext(source, ctx)
    const ctrl = ctx.createNotePushControl({ request: async () => ({}), $, language: () => 'ko' })
    assert.ok(ctrl)
    assert.equal(els['note-push-settings'].hidden, false)
    assert.equal(els['note-push'].disabled, true)
    assert.match(els['note-push-status'].textContent, /HTTPS/)
    assert.match(els['note-push-status'].textContent, /HTTPS Certificates/)
  }

  // 2) Unpadded 87-char base64url publicKey (65 bytes) is padded before strict atob()
  {
    const { els, $ } = makeDom()
    const bytes65 = Uint8Array.from({ length: 65 }, (_, i) => (i * 7 + 4) & 0xff)
    const unpaddedBase64url = Buffer.from(bytes65).toString('base64url')
    assert.equal(unpaddedBase64url.length, 87)
    let subscribedKey = null
    let subscribedEndpoint = null
    const strictAtob = str => {
      assert.equal(str.length % 4, 0, 'base64 must be padded to a multiple of 4')
      assert.doesNotMatch(str, /[-_]/)
      return Buffer.from(str, 'base64').toString('binary')
    }
    const pushManager = {
      sub: null,
      async getSubscription() { return this.sub },
      async subscribe({ applicationServerKey }) {
        subscribedKey = applicationServerKey
        this.sub = { endpoint: 'https://fcm.googleapis.com/wp/padded-test-endpoint_12345', async unsubscribe() { pushManager.sub = null } }
        return this.sub
      },
    }
    const store = new Map()
    const ctx = {
      window: { isSecureContext: true, PushManager: function () {}, Notification: { permission: 'granted', requestPermission: async () => 'granted' } },
      Notification: { permission: 'granted', requestPermission: async () => 'granted' },
      navigator: { serviceWorker: { ready: Promise.resolve({ pushManager }) } },
      localStorage: { getItem: k => store.get(k) ?? null, setItem: (k, v) => store.set(k, v), removeItem: k => store.delete(k) },
      atob: strictAtob,
      Uint8Array,
    }
    vm.runInNewContext(source, ctx)
    const ctrl = ctx.createNotePushControl({
      request: async (route, body) => {
        if (route === 'self-chat/push') return { publicKey: unpaddedBase64url }
        if (route === 'self-chat/push/subscribe') {
          subscribedEndpoint = body.endpoint
          return { ok: true }
        }
        return { ok: true }
      },
      $,
      language: () => 'ko',
    })
    assert.ok(ctrl)
    await new Promise(resolve => setImmediate(resolve))
    assert.equal(els['note-push'].disabled, false)
    await els['note-push'].onclick()
    assert.deepEqual(Buffer.from(subscribedKey), Buffer.from(bytes65))
    assert.equal(subscribedEndpoint, 'https://fcm.googleapis.com/wp/padded-test-endpoint_12345')
    assert.equal(els['note-push'].attrs['aria-pressed'], 'true')
    assert.equal(els['note-push-status'].textContent, '앱을 닫아도 맥에 다시 연결되면 저장한 메모를 보내요.')
  }

  // 3) Subscribe failure surfaces exact server error message instead of swallowing it
  {
    const { els, $ } = makeDom()
    const bytes65 = Uint8Array.from({ length: 65 }, (_, i) => (i * 7 + 4) & 0xff)
    const unpaddedBase64url = Buffer.from(bytes65).toString('base64url')
    const pushManager = {
      sub: null,
      async getSubscription() { return this.sub },
      async subscribe() {
        this.sub = { endpoint: 'https://fcm.googleapis.com/wp/error-test-endpoint_12345', async unsubscribe() { pushManager.sub = null } }
        return this.sub
      },
    }
    const ctx = {
      window: { isSecureContext: true, PushManager: function () {}, Notification: { permission: 'granted', requestPermission: async () => 'granted' } },
      Notification: { permission: 'granted', requestPermission: async () => 'granted' },
      navigator: { serviceWorker: { ready: Promise.resolve({ pushManager }) } },
      localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
      atob: globalThis.atob,
      Uint8Array,
    }
    vm.runInNewContext(source, ctx)
    ctx.createNotePushControl({
      request: async route => {
        if (route === 'self-chat/push') return { publicKey: unpaddedBase64url }
        if (route === 'self-chat/push/subscribe') throw new Error('Chrome 알림 주소를 확인해 주세요')
        return { ok: true }
      },
      $,
      language: () => 'ko',
    })
    await new Promise(resolve => setImmediate(resolve))
    await els['note-push'].onclick()
    assert.equal(els['note-push'].disabled, false)
    assert.equal(els['note-push-status'].textContent, 'Chrome 알림 주소를 확인해 주세요')
  }
})
