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
