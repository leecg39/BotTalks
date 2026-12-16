// Lean Office 동기화 — 올리는 모양(열쇠·주소 없음), 바뀐 방만, 동작 실행과 결과 알림, 연결 없음·429 쉬기
import test from 'node:test'; import assert from 'node:assert/strict'
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'
import { snapshot, changed, request, peerView, startOfficeSync } from '../office-sync.mjs'

const room = (id, n = 1, extra = {}) => ({ id, topic: '주제', goal: '목표', status: 'talking', createdAt: 1, round: 1, mod: 'p1', turn: 'p1', queue: ['p1'], calls: [],
  people: [{ id: 'p1', name: '카맥', machine: 'local', state: 'joined', token: 'SECRET-TOKEN', appId: 'local_x', sessionId: 's', bridge: 'b', leased: 1 }],
  messages: Array.from({ length: n }, (_, i) => ({ n: i + 1, from: '카맥', by: 'p1', text: 'x'.repeat(10), kind: 'talk', at: i })), ...extra })

test('올리는 방에는 열쇠·세션 주소·내부 줄이 없다', () => {
  const { j } = snapshot(room('aaaa0001'))
  for (const bad of ['SECRET-TOKEN', 'local_x', '"bridge"', '"queue"', '"leased"', '"sessionId"']) assert.ok(!j.includes(bad), bad)
  assert.match(j, /"goal":"목표"/)
})
test('큰 방은 앞 글부터 덜어 낸다', () => {
  const { s, j } = snapshot(room('aaaa0001', 1, { messages: Array.from({ length: 400 }, (_, i) => ({ n: i + 1, from: 'a', text: 'y'.repeat(6000), kind: 'talk', at: i })) }))
  assert.ok(j.length <= 1_800_000); assert.ok(s.cut > 0); assert.equal(s.messages.at(-1).n, 400)
})
test('지난번과 같은 방은 다시 올리지 않는다', () => {
  const sent = new Map(), a = room('aaaa0001'), b = room('aaaa0002')
  const first = changed([a, b], sent); assert.equal(first.length, 2); for (const x of first) sent.set(x.room, x.j)
  assert.equal(changed([a, b], sent).length, 0)
  a.messages.push({ n: 2, from: 'b', text: 'z', kind: 'talk', at: 9 }); assert.deepEqual(changed([a, b], sent).map((x) => x.room), ['aaaa0001'])
})
test('동작 → 서버 요청, 모르는 동작·방 없음은 거절', () => {
  assert.deepEqual(request({ op: 'tell', room: 'aaaa0001', args: { text: '안녕' } }), { path: '/api/rooms/aaaa0001/tell', body: { text: '안녕' } })
  assert.deepEqual(request({ op: 'archive', room: 'aaaa0001', args: { on: 1 } }).body, { on: true })
  assert.deepEqual(request({ op: 'create', args: { topic: 't', goal: 'g', who: [{ machine: 'local', key: 'k', mod: 1, extra: 'x' }] } }).body, { topic: 't', goal: 'g', who: [{ machine: 'local', key: 'k', mod: true }] })
  assert.throws(() => request({ op: 'drop', room: 'aaaa0001' })); assert.throws(() => request({ op: 'tell', room: '../x' }))
})
test('세션 목록은 키·이름·상태만', () => {
  assert.deepEqual(peerView([{ id: 'local', label: '이 맥', error: null, sessions: [{ appId: 'local_a', sessionId: 's', name: '카맥', status: 'idle', bridgeSessionId: 'b', last: 1 }] }]), [{ machine: 'local', label: '이 맥', error: null, sessions: [{ key: 'local_a', name: '카맥', status: 'idle' }] }])
})

function harness(reply) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'ats-')), calls = [], ran = []
  fs.writeFileSync(path.join(home, '.claude.json'), JSON.stringify({ mcpServers: { 'argo-office': { url: 'https://office.test/api/mcp', headers: { Authorization: 'Bearer K' } } } }))
  let q = []; const timers = { setTimeout: (f, ms) => { q.push({ f, ms }); return q.length }, clearTimeout: () => { q = [] } }
  const fetchImpl = async (url, o) => { const b = JSON.parse(o.body); calls.push(b.params.arguments); assert.equal(o.headers.authorization, 'Bearer K'); const r = reply(b.params.arguments, calls.length); return r.status ? { ok: false, status: r.status, json: async () => ({}) } : { ok: true, status: 200, json: async () => ({ result: { content: [{ type: 'text', text: JSON.stringify(r) }] } }) } }
  const list = [room('aaaa0001')]
  const s = startOfficeSync({ cfg: { machine: 'mac-two', label: '맥 two' }, home, fetchImpl, timers, log: () => {}, rooms: () => list, peers: async () => [{ id: 'local', label: '이 맥', sessions: [] }], desk: () => true, exec: async (p, body) => { ran.push([p, body]); if (body.topic === 'bad') throw new Error('세션을 2~10개 골라 주세요'); return p === '/api/rooms' ? { id: 'bbbb0001' } : { ok: true } } })
  const step = async () => { const t = q.shift(); q = []; await t.f(); return t }
  return { s, calls, ran, list, step, home, q: () => q }
}
test('한 바퀴: 바뀐 방을 올리고, 받은 동작을 실행해 다음 번에 결과를 알린다', async () => {
  const h = harness((a, n) => n === 1 ? { cmds: [{ id: '00000000-0000-4000-8000-000000000001', op: 'tell', room: 'aaaa0001', args: { text: '봐 줘' } }, { id: '00000000-0000-4000-8000-000000000002', op: 'create', room: null, args: { topic: 'bad', goal: 'g', who: [] } }, { id: '00000000-0000-4000-8000-000000000003', op: 'create', room: null, args: { topic: 't', goal: 'g', who: [] } }], watch: true, missing: [] } : { cmds: [], watch: true, missing: [] })
  await h.step()
  assert.equal(h.calls[0].machine, 'mac-two'); assert.equal(h.calls[0].rooms.length, 1); assert.deepEqual(h.calls[0].all, ['aaaa0001']); assert.ok(Array.isArray(h.calls[0].peers))
  assert.deepEqual(h.ran.map((x) => x[0]), ['/api/rooms/aaaa0001/tell', '/api/rooms', '/api/rooms'])
  assert.equal(h.q()[0].ms, 300, '결과를 바로 알린다')
  await h.step()
  assert.deepEqual(h.calls[1].acks, [{ id: '00000000-0000-4000-8000-000000000001', ok: true, room: null }, { id: '00000000-0000-4000-8000-000000000002', ok: false, error: '세션을 2~10개 골라 주세요' }, { id: '00000000-0000-4000-8000-000000000003', ok: true, room: 'bbbb0001' }])
  assert.equal(h.calls[1].rooms.length, 0, '안 바뀐 방은 다시 안 올린다'); assert.equal(h.calls[1].peers, null, '세션 목록도 바뀔 때만')
  assert.equal(h.q()[0].ms, 2500, '화면이 보고 있으면 2.5초')
})
test('오피스가 모르는 방(missing)은 다시 통째로', async () => {
  const h = harness((a, n) => ({ cmds: [], watch: false, missing: n === 1 ? ['aaaa0001'] : [] }))
  await h.step(); await h.step()
  assert.equal(h.calls[1].rooms.length, 1)
  await h.step(); assert.equal(h.calls[2].rooms.length, 0); assert.equal(h.q()[0].ms, 10000, '아무도 안 보면 10초')
})
test('429면 1분 쉬고 결과 알림을 잃지 않는다, 연결이 없으면 조용히 쉰다', async () => {
  const h = harness((a, n) => n === 1 ? { cmds: [{ id: '00000000-0000-4000-8000-000000000009', op: 'close', room: 'aaaa0001', args: {} }], watch: false, missing: [] } : n === 2 ? { status: 429 } : { cmds: [], watch: false, missing: [] })
  await h.step(); await h.step(); assert.equal(h.q()[0].ms, 60000)
  await h.step(); assert.equal(h.calls[2].acks.length, 1)
  fs.rmSync(path.join(h.home, '.claude.json')); await h.step(); assert.equal(h.calls.length, 3); assert.equal(h.q()[0].ms, 60000)
})
test('한글 큰 방도 바이트로 재어 DB 한도(2MB) 안으로 덜어 낸다', () => {
  const { s, j } = snapshot(room('aaaa0001', 1, { messages: Array.from({ length: 150 }, (_, i) => ({ n: i + 1, from: 'a', text: '가'.repeat(6000), kind: 'talk', at: i })) }))
  assert.ok(Buffer.byteLength(j) <= 1_500_000); assert.ok(s.cut > 0)
})
test('통신이 실패해도 실행 결과를 잃지 않고, 쉬는 동안은 방이 바뀌어도 앞당기지 않는다', async () => {
  let fail = false
  const h = harness((a, n) => { if (fail) throw new Error('망 끊김'); return n === 1 ? { cmds: [{ id: '00000000-0000-4000-8000-000000000007', op: 'end', room: 'aaaa0001', args: {} }], watch: false, missing: [] } : { cmds: [], watch: false, missing: [] } })
  await h.step(); fail = true; await h.step()
  const waitMs = h.q()[0].ms; assert.ok(waitMs >= 3000)
  h.s.nudge(); assert.equal(h.q()[0].ms, waitMs, '실패 대기를 덮어쓰지 않는다')
  fail = false; await h.step(); assert.deepEqual(h.calls.at(-1).acks.map((x) => x.id), ['00000000-0000-4000-8000-000000000007'])
})
