import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import fs from 'node:fs/promises'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'

test('self chat is owner-only, survives restarts and keeps the original separate from drafts', async t => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'bottalks-self-chat-'))
  const socket = net.createServer()
  socket.listen(0, '127.0.0.1')
  await once(socket, 'listening')
  const { port } = socket.address()
  await new Promise(resolve => socket.close(resolve))
  const origin = 'http://127.0.0.1:' + port
  let child
  const stop = async () => {
    if (child && child.exitCode === null && child.signalCode === null) {
      const exit = once(child, 'exit')
      child.kill()
      await exit
    }
  }
  t.after(async () => {
    await stop()
    await fs.rm(home, { recursive: true, force: true })
  })
  const start = async () => {
    child = spawn(process.execPath, ['server.mjs'], {
      cwd: path.join(import.meta.dirname, '..'),
      env: {
        ...process.env, AGENTTALK_HOME: home, AGENTTALK_PORT: String(port),
        AGENTTALK_NO_OFFICE: '1', AGENTTALK_NO_AUTOUPDATE: '1',
      },
      stdio: 'ignore',
    })
    for (let i = 0; i < 50; i++) {
      const response = await fetch(origin + '/api/hello').catch(() => null)
      if (response?.ok) return
      await delay(50)
    }
    assert.fail('server did not start')
  }
  await start()
  const owner = await fs.readFile(path.join(home, 'owner.token'), 'utf8')
  const plugin = await fs.readFile(path.join(home, 'plugin.token'), 'utf8')
  const request = (route = '', token = owner, data) => fetch(origin + '/api/self-chat' + route, {
    method: data ? 'POST' : 'GET',
    headers: { 'x-agenttalk': token, 'content-type': 'application/json' },
    body: data && JSON.stringify(data),
  })

  const note = { id: randomUUID(), text: '@all 좋은 아이디어\n원본 메모', at: Date.now() - 3600000 }
  for (const token of ['', plugin]) {
    assert.equal((await request('', token)).status, 403)
    assert.equal((await request('/notes', token, note)).status, 403)
    assert.equal((await request('/push', token)).status, 403)
    assert.equal((await request('/push/wake', token, {})).status, 403)
  }
  assert.deepEqual(await (await request('/push/wake', owner, {})).json(), { ok: true, count: 0 })
  const created = await request('/notes', owner, note)
  assert.equal(created.headers.get('cache-control'), 'no-store')
  const first = await created.json()
  assert.equal(first.notes[0].text, note.text)
  assert.equal(first.notes[0].at, note.at)
  assert.deepEqual(await (await request('/notes', owner, note)).json(), first)
  assert.deepEqual(await (await request('?since=' + first.version)).json(), { version: first.version })
  assert.deepEqual(await (await request('?status=1')).json(), { version: first.version })

  const draft = { id: note.id, format: 'threads', revision: 0, text: '스레드 초안' }
  assert.equal((await request('/drafts', owner, draft)).status, 200)
  assert.equal((await request('/drafts', owner, { ...draft, text: '다른 기기의 오래된 편집' })).status, 409)
  const rooms = await (await fetch(origin + '/api/rooms', { headers: { 'x-agenttalk': owner } })).json()
  assert.deepEqual(rooms.rooms, [])

  const upload = await fetch(origin + '/api/upload', {
    method: 'POST', headers: { 'x-agenttalk': owner, 'content-type': 'application/json' },
    body: JSON.stringify({ id: '0123456789abcdef', i: 0, n: 1, name: '사진.png', b64: 'iVBORw0KGgo=' }),
  })
  assert.equal(upload.status, 200)
  const { media } = await upload.json()
  const attachments = [{ name: '사진.png', media }]
  const imageNote = { id: randomUUID(), text: '', attachments }
  const withImage = await (await request('/notes', owner, imageNote)).json()
  assert.deepEqual(withImage.notes[1].attachments, attachments)
  assert.deepEqual(await (await request('/notes', owner, imageNote)).json(), withImage)
  assert.equal((await request('/notes', owner, { ...imageNote, attachments: [{ name: '다른 파일.png', media }] })).status, 409)
  assert.equal((await fetch(origin + '/api/media/' + media, { headers: { 'x-agenttalk': plugin } })).status, 403)

  await stop()
  await start()
  const persisted = await (await request()).json()
  assert.equal(persisted.notes[0].text, note.text)
  assert.equal(persisted.notes[0].at, note.at)
  assert.deepEqual(persisted.notes[0].drafts, { threads: { text: draft.text, revision: 1 } })
  assert.deepEqual(persisted.notes[1].attachments, attachments)
  assert.equal((await fs.stat(path.join(home, 'self-chat.json'))).mode & 0o777, 0o600)
})
