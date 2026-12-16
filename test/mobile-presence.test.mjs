import test from 'node:test'
import assert from 'node:assert/strict'
import { createMobilePresence } from '../mobile-presence.mjs'

test('indicates recent authenticated phone traffic over Tailscale only', () => {
  let now = 0
  const presence = createMobilePresence(() => now)
  const android = { owner: true, overTailscale: true, userAgent: 'Mozilla/5.0 (Linux; Android 15)', url: '/api/rooms' }

  presence.note({ ...android, owner: false })
  presence.note({ ...android, overTailscale: false })
  presence.note({ ...android, userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X)' })
  presence.note({ ...android, url: '/api/hello' })
  assert.equal(presence.connected(), false)

  presence.note(android)
  assert.equal(presence.connected(), true)
  now += 19_999
  assert.equal(presence.connected(), true)
  now += 1
  assert.equal(presence.connected(), false)

  presence.note({ ...android, userAgent: 'Mozilla/5.0 (iPhone)', url: '/api/self-chat/push' })
  assert.equal(presence.connected(), true)
})
