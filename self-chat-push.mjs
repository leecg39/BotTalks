import { createPrivateKey, generateKeyPairSync, sign } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'

const FCM = 'https://fcm.googleapis.com'
const ENDPOINT = /^https:\/\/fcm\.googleapis\.com\/(?:fcm\/send|wp)\/[A-Za-z0-9_.:-]{10,2048}$/
const MAX_DEVICES = 16
const POLL_MS = 12000
const RETRY_WAKE_MS = 10 * 60 * 1000
const encode = value => Buffer.from(JSON.stringify(value)).toString('base64url')

function generateKeys() {
  const { privateKey, publicKey } = generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  const { x, y } = publicKey.export({ format: 'jwk' })
  return {
    privateKey: privateKey.export({ format: 'jwk' }),
    publicKey: Buffer.concat([Buffer.from([4]), Buffer.from(x, 'base64url'), Buffer.from(y, 'base64url')]).toString('base64url'),
  }
}

// RFC 8292. The Web Push request has an empty body. The phone fetches and uploads through Tailscale.
function authorization(keys, subject) {
  const claims = [encode({ typ: 'JWT', alg: 'ES256' }), encode({ aud: FCM, exp: Math.floor(Date.now() / 1000) + 3600, sub: subject })].join('.')
  const signature = sign('sha256', Buffer.from(claims), {
    key: createPrivateKey({ key: keys.privateKey, format: 'jwk' }),
    dsaEncoding: 'ieee-p1363',
  }).toString('base64url')
  return 'vapid t=' + claims + '.' + signature + ', k=' + keys.publicKey
}

export function openSelfChatPush({ home, bad, serveUrl, request = fetch }) {
  const file = path.join(home, 'self-chat-push.json')
  let state

  function read() {
    if (state) return state
    try {
      state = JSON.parse(fs.readFileSync(file, 'utf8'))
    } catch (error) {
      if (error.code !== 'ENOENT') throw bad('동기화 알림 설정을 읽지 못했습니다', 500)
      state = { endpoints: [] }
    }
    return state
  }

  function save(next) {
    try {
      fs.writeFileSync(file + '.tmp', JSON.stringify(next), { mode: 0o600 })
      fs.renameSync(file + '.tmp', file)
    } catch {
      throw bad('동기화 알림 설정을 저장하지 못했습니다', 500)
    }
    state = next
  }

  let lastTick = Date.now()
  let expires = 0
  let delivered = new Set()
  let inFlight = null
  let started = false

  async function tick() {
    const now = Date.now()
    if (now - lastTick > POLL_MS + 8000) {
      expires = now + RETRY_WAKE_MS
      delivered = new Set()
    }
    lastTick = now
    if (inFlight || now > expires) return
    const run = (async () => {
      try {
        const current = read()
        const pending = current.endpoints.filter(endpoint => !delivered.has(endpoint))
        if (!pending.length) {
          expires = 0
          return
        }

        const url = new URL(serveUrl())
        if (url.protocol !== 'https:' || !url.hostname.endsWith('.ts.net')) return
        const health = await request(new URL('/api/hello', url), { signal: AbortSignal.timeout(6000), redirect: 'error' })
        if (!health.ok || (await health.json()).pid !== process.pid) return
        const auth = authorization(current, url.origin + '/')

        const results = await Promise.all(pending.map(async endpoint => {
          try {
            const response = await request(endpoint, {
              method: 'POST',
              headers: { Authorization: auth, TTL: '21600', Topic: 'bottalks-notes-wake', Urgency: 'normal', 'Content-Length': '0' },
              signal: AbortSignal.timeout(8000),
              redirect: 'error',
            })
            await response.body?.cancel().catch(() => {})
            if (response.ok || response.status === 404 || response.status === 410) delivered.add(endpoint)
            if (response.status === 404 || response.status === 410) route('POST', ['unsubscribe'], { endpoint })
            return response.ok
          } catch {}
        }))
        const accepted = results.filter(Boolean).length
        if (accepted) console.log('메모 동기화 알림 요청 수락:', accepted)
      } catch {
        // Tailscale, DNS and HTTPS can become ready after the app server has already started.
      } finally {
        inFlight = null
      }
    })()
    inFlight = run
    await run
  }

  async function wake() {
    const pending = read().endpoints.length
    if (!started) return { ok: true, pending }
    if (inFlight) await inFlight
    lastTick = Date.now()
    expires = lastTick + RETRY_WAKE_MS
    delivered = new Set()
    await tick()
    return { ok: true, pending }
  }

  function route(method, segments, body) {
    if (method === 'GET' && !segments.length) {
      let current = read()
      if (!current.publicKey) {
        current = { ...current, ...generateKeys() }
        save(current)
      }
      return { publicKey: current.publicKey }
    }
    if (method === 'POST' && segments.length === 1 && segments[0] === 'wake') {
      const count = read().endpoints.length
      wake().catch(() => {})
      return { ok: true, count }
    }
    if (method !== 'POST' || segments.length !== 1 || !['subscribe', 'unsubscribe'].includes(segments[0])) throw bad('없는 동작', 404)
    const { endpoint } = body ?? {}
    if (typeof endpoint !== 'string' || !ENDPOINT.test(endpoint)) throw bad('Chrome 알림 주소를 확인해 주세요')
    const current = read()
    const exists = current.endpoints.includes(endpoint)
    if (segments[0] === 'subscribe' && !exists) {
      if (!current.publicKey) throw bad('알림 설정을 다시 열어 주세요')
      if (current.endpoints.length >= MAX_DEVICES) throw bad('동기화 알림은 기기 16대까지 켤 수 있습니다')
      save({ ...current, endpoints: [...current.endpoints, endpoint] })
    }
    if (segments[0] === 'unsubscribe' && exists) {
      save({ ...current, endpoints: current.endpoints.filter(value => value !== endpoint) })
    }
    return { ok: true }
  }

  function start() {
    started = true
    lastTick = Date.now()
    expires = lastTick + RETRY_WAKE_MS
    delivered = new Set()
    const timer = setInterval(tick, POLL_MS)
    timer.unref()
    tick()
    return () => {
      started = false
      clearInterval(timer)
    }
  }

  return { route, start, wake }
}
