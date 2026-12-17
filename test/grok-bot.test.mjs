import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawn } from 'node:child_process'
import { readGrokBotInfo } from '../grok-bot.mjs'

const ROOT = path.resolve(import.meta.dirname, '..')
const B32 = 'abcdefghijklmnopqrstuvwxyz234567'
function encodeBase32(str) {
  const bytes = Buffer.from(str, 'utf8')
  let bits = 0, val = 0, out = ''
  for (const b of bytes) {
    val = (val << 8) | b
    bits += 8
    while (bits >= 5) {
      bits -= 5
      out += B32[(val >>> bits) & 31]
    }
  }
  if (bits > 0) out += B32[(val << (5 - bits)) & 31]
  return out
}

const PNG = Buffer.from('89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d4944415478da63f8ffff3f0005fe02fea7d6a4a10000000049454e44ae426082', 'hex')

test('readGrokBotInfo: 최신 계정의 Grok Bot 상태·로스터·대표 에이전트·아바타만 읽고 숨김 에이전트는 제외한다', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'bottalks-grok-'))
  try {
    fs.writeFileSync(path.join(tmp, 'desktop-status.json'), JSON.stringify({
      version: 1, pid: process.pid, appVersion: '1.11.1', signedIn: true,
    }))
    const persist = path.join(tmp, 'sand-client-persistence')
    const avatars = path.join(tmp, 'roster-avatars')
    fs.mkdirSync(persist, { recursive: true })
    fs.mkdirSync(avatars, { recursive: true })
    fs.writeFileSync(path.join(avatars, 'avkey1'), PNG)

    const acct = 'sand.client.slice.account.auth0%7Cuser_test'
    fs.writeFileSync(path.join(persist, encodeBase32(acct + '.roster.last-roster') + '.blob'), JSON.stringify({
      schemaVersion: 4,
      value: {
        rows: [
          { id: 'ag-1', name: '블로그 봇', description: '블로그 작성', isHiddenFromSidebar: false, isRemovedFromSidebar: false },
          { id: 'ag-2', name: '안나', description: '대표 에이전트', avatarPhoto: { kind: 'file', key: 'avkey1' }, isHiddenFromSidebar: false, isRemovedFromSidebar: false },
          { id: 'ag-3', name: '숨긴 봇', isHiddenFromSidebar: true, isRemovedFromSidebar: false },
        ],
      },
    }))
    fs.writeFileSync(path.join(persist, encodeBase32(acct + '.selection.last-agent') + '.blob'), JSON.stringify({
      schemaVersion: 1, value: { agentId: 'ag-2' },
    }))

    const info = readGrokBotInfo(tmp)
    assert.equal(info.installed, true)
    assert.equal(info.running, true)
    assert.equal(info.signedIn, true)
    assert.equal(info.appVersion, '1.11.1')
    assert.equal(info.agentCount, 2)
    assert.equal(info.primary.id, 'ag-2')
    assert.equal(info.primary.name, '안나')
    assert.equal(info.primary.avatarKey, 'avkey1')
    assert.deepEqual(info.agents.map((a) => a.name), ['블로그 봇', '안나'])
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true })
  }
})

test('서버 /api/setup 및 /api/rooms: GrokBot 상태와 프로필 아바타를 동기화해 내려준다', { timeout: 30000 }, async () => {
  const H = fs.mkdtempSync(path.join(os.tmpdir(), 'bottalks-grok-srv-'))
  const G = fs.mkdtempSync(path.join(os.tmpdir(), 'bottalks-grok-dir-'))
  const PORT = 49329
  fs.writeFileSync(path.join(G, 'desktop-status.json'), JSON.stringify({ version: 1, pid: process.pid, appVersion: '1.11.1', signedIn: true }))
  const persist = path.join(G, 'sand-client-persistence')
  const avatars = path.join(G, 'roster-avatars')
  fs.mkdirSync(persist, { recursive: true })
  fs.mkdirSync(avatars, { recursive: true })
  fs.writeFileSync(path.join(avatars, 'anna01'), PNG)
  const acct = 'sand.client.slice.account.auth0%7Cuser_srv'
  fs.writeFileSync(path.join(persist, encodeBase32(acct + '.roster.last-roster') + '.blob'), JSON.stringify({
    schemaVersion: 4,
    value: { rows: [{ id: 'g-anna', name: '안나', description: '팀원', avatarPhoto: { kind: 'file', key: 'anna01' } }] },
  }))

  const srv = spawn(process.execPath, [path.join(ROOT, 'server.mjs')], {
    env: {
      ...process.env,
      AGENTTALK_HOME: H,
      AGENTTALK_PORT: String(PORT),
      AGENTTALK_NO_OFFICE: '1',
      AGENTTALK_NO_AUTOUPDATE: '1',
      GROK_BOT_DIR: G,
    },
    stdio: 'ignore',
  })

  try {
    for (let i = 0; i < 60; i++) {
      try { const r = await fetch(`http://127.0.0.1:${PORT}/api/hello`); if (r.ok) break } catch {}
      await new Promise((r) => setTimeout(r, 150))
    }
    const own = fs.readFileSync(path.join(H, 'owner.token'), 'utf8').trim()
    const setupRes = await (await fetch(`http://127.0.0.1:${PORT}/api/setup`, { headers: { 'x-agenttalk': own } })).json()
    assert.equal(setupRes.grok.installed, true)
    assert.equal(setupRes.grok.appVersion, '1.11.1')
    assert.equal(setupRes.grok.primary.name, '안나')
    assert.equal(setupRes.grok.agents.length, 1)

    const roomsRes = await (await fetch(`http://127.0.0.1:${PORT}/api/rooms`, { headers: { 'x-agenttalk': own } })).json()
    assert.equal(roomsRes.profiles.grok.name, '안나')
    assert.match(roomsRes.profiles.grok.avatar, /^[0-9a-f]{24}\.png$/)
    assert.equal(roomsRes.profiles['grok:g-anna'].avatar, roomsRes.profiles.grok.avatar)
  } finally {
    srv.kill('SIGTERM')
    await new Promise((r) => setTimeout(r, 250))
    fs.rmSync(H, { recursive: true, force: true })
    fs.rmSync(G, { recursive: true, force: true })
  }
})
