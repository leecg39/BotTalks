// 다리 프로그램의 차례 끝내기: 가짜 방 서버에 무엇이 어떤 순서로 올라가는지 본다
import assert from 'node:assert/strict'
import http from 'node:http'
import test, { after } from 'node:test'
import { setTimeout as wait } from 'node:timers/promises'

const NOT_YOUR_TURN = [400, { error: '지금은 차례가 아닙니다. wait로 차례를 기다리세요' }]
const PROGRESS = '그록이 아직 작업 중입니다'

const rooms = new Map()
const server = http.createServer(async (req, res) => {
  let raw = ''
  for await (const part of req) raw += part
  const { req: id, ...body } = JSON.parse(raw), [, room, act] = /^\/api\/rooms\/(\w+)\/(\w+)$/.exec(req.url)
  assert.ok(id, '다시 보낸 요청을 알아보게 하는 번호가 있어야 합니다')
  assert.equal(req.headers['x-agenttalk'], 'seat-token')
  const { calls, answers } = rooms.get(room)
  calls.push([act, body])
  const [status, reply] = answers[act] || [200, { ok: true }]
  res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(reply))
})
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
after(() => { server.closeAllConnections(); server.close() })
process.env.AGENTTALK_PORT = String(server.address().port)
const { finishTurn } = await import('../bridge-turn.mjs')

// answers: 동작 이름 → [상태, 본문]. 적지 않은 동작은 받아 준다
function room(answers = {}) {
  const calls = [], id = 'r' + rooms.size
  rooms.set(id, { calls, answers })
  const finish = (job, replyMs = 5000) => finishTurn({ room: id, token: 'seat-token' }, { job, replyMs, progress: PROGRESS, log() {} })
  return { calls, finish }
}
const later = (ms, value) => wait(ms).then(() => value)

test('an answer in time is said once, and nothing to say passes', async () => {
  const { calls, finish } = room()
  await finish(Promise.resolve({ text: ' 답입니다 ', src: [{ id: 'm1' }] }))
  await finish(Promise.resolve({ text: '' }))
  assert.deepEqual(calls.map(([act, body]) => [act, body.text]), [['say', '답입니다'], ['pass', '']])
  assert.deepEqual(calls[0][1], { text: '답입니다', src: [{ id: 'm1' }] })
})

test('a slow answer reports progress once and keeps the same turn for the real answer', async () => {
  const { calls, finish } = room()
  const turn = finish(later(300, { text: '진짜 답' }), 50)
  await wait(150)
  assert.deepEqual(calls, [['progress', { text: PROGRESS }]])
  await turn
  assert.deepEqual(calls.slice(1), [['say', { text: '진짜 답' }]])
})

test('a server without /progress gets the old text, and the seat is free while the answer comes later', async () => {
  const { calls, finish } = room({ progress: [404, { error: '없는 동작' }] })
  await finish(later(300, { text: '진짜 답' }), 50)
  assert.deepEqual(calls.map(([act, body]) => [act, body.text]), [['progress', PROGRESS], ['say', `(${PROGRESS})`]])
  await wait(400)
  assert.deepEqual(calls.slice(2), [['aside', { text: '진짜 답' }]])
})

test('an answer whose turn is gone goes up as an aside', async () => {
  const { calls, finish } = room({ progress: NOT_YOUR_TURN, say: NOT_YOUR_TURN })
  await finish(later(150, { text: '늦은 답' }), 50)
  assert.deepEqual(calls.map(([act, body]) => [act, body.text]), [['progress', PROGRESS], ['say', '늦은 답'], ['aside', '늦은 답']])
})

test('a failure is marked as one, in the turn and after it', async () => {
  const { calls, finish } = room()
  await finish(Promise.reject(new Error('연결 끊김')))
  await finish(Promise.resolve({ text: '사용 한도에 걸렸습니다', failed: true }))
  assert.deepEqual(calls, [
    ['say', { text: '답하지 못했습니다(연결 끊김)', failed: true }],
    ['say', { text: '사용 한도에 걸렸습니다', failed: true }],
  ])
})

test('a failure after the turn is gone is still marked as one', async () => {
  const { calls, finish } = room({ say: NOT_YOUR_TURN })
  await finish(Promise.reject(new Error('연결 끊김')))
  assert.deepEqual(calls.at(-1), ['aside', { text: '답하지 못했습니다(연결 끊김)', failed: true }])
})

test('an answer over the room limit is cut so that the room accepts it', async () => {
  const { calls, finish } = room()
  await finish(Promise.resolve({ text: '가'.repeat(9000) }))
  assert.ok(calls[0][1].text.length < 6000 && calls[0][1].text.endsWith('…'))
})
