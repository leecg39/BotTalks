import test from 'node:test'
import assert from 'node:assert/strict'
import * as R from '../room.mjs'
const mk = (n = 3, rounds = 2) => { const r = R.newRoom({ topic: 't', rounds, who: ['가 - x', '나 - x', '다 - x'].slice(0, n).map((name) => ({ name, machine: 'local', sessionId: name })) }); return r }
const all = (r) => r.people.forEach((p) => R.join(r, p))
test('차례대로 돌고 서기 정리로 끝난다', () => { const r = mk(); all(r); let n = 0; while (r.status !== 'done' && n++ < 50) R.say(r, r.people.find((p) => p.id === r.turn), 'hi'); assert.equal(r.messages.filter((m) => m.kind === 'talk').length, 6); assert.equal(r.messages.at(-1).kind, 'summary') })
test('차례가 아니면 말할 수 없다', () => { const r = mk(); all(r); assert.throws(() => R.say(r, r.people[1], 'x')) })
test('모두 넘기면 끝난다', () => { const r = mk(3, 9); all(r); let n = 0; while (r.status !== 'done' && n++ < 50) R.pass(r, r.people.find((p) => p.id === r.turn)); assert.equal(n, 3) })
test('@이름은 다음 차례', () => { const r = mk(); all(r); R.tell(r, '@다 어때?'); R.say(r, r.people[0], 'x'); assert.equal(r.turn, r.people[2].id) })
test('답이 없으면 건너뛴다', () => { const r = mk(); all(r); R.tick(r, Date.now() + R.TURN_MS + 1); assert.equal(r.turn, r.people[1].id); assert.equal(r.people[0].state, 'joined') })
test('안 온 사람은 빼고 시작', () => { const r = mk(); r.handedAt = r.createdAt; R.join(r, r.people[0]); R.join(r, r.people[2]); R.tick(r, Date.now() + R.JOIN_MS + 1); assert.equal(r.status, 'talking'); R.join(r, r.people[1]); assert.ok(r.queue.includes(r.people[1].id)) })
test('차례인 사람이 나가면 다음으로', () => { const r = mk(); all(r); R.leave(r, r.people[0]); assert.equal(r.turn, r.people[1].id) })
test('정리 중 진행자 글이면 한 바퀴 더', () => { const r = mk(2, 1); all(r); R.say(r, r.people[0], 'a'); R.say(r, r.people[1], 'b'); assert.equal(r.status, 'closing'); R.tell(r, '더'); assert.equal(r.status, 'talking'); assert.ok(r.turn); assert.equal(r.round, 1) })
test('한 명뿐이면 시작하지 않는다', () => { const r = mk(); r.handedAt = r.createdAt; R.join(r, r.people[0]); R.tick(r, Date.now() + R.JOIN_MS + 1); assert.equal(r.status, 'done'); assert.equal(r.round, 0) })
test('소집 담당이 없어도 끝난다', () => { const r = mk(); R.tick(r, Date.now() + R.JOIN_MS + 1); assert.equal(r.status, 'done') })
test('wait 응답을 잃어도 같은 글을 다시 준다', () => { const r = mk(); all(r); R.waitFor(r, r.people[0]); R.say(r, r.people[0], '중요'); const a = R.waitFor(r, r.people[1]).text; assert.equal(R.waitFor(r, r.people[1]).text, a); assert.match(a, /중요/); R.say(r, r.people[1], '답'); assert.doesNotMatch(R.waitFor(r, r.people[2]).text, /없음/) })
test('서기가 답이 없으면 다음 사람이 정리', () => { const r = mk(3, 1); all(r); for (const p of r.people) R.say(r, p, 'x'); assert.equal(r.status, 'closing'); R.tick(r, Date.now() + R.TURN_MS + 1); assert.equal(r.status, 'closing'); assert.equal(r.turn, r.people[1].id); R.say(r, r.people[1], '정리'); assert.equal(r.messages.at(-1).kind, 'summary') })
test('답 없이 되돌아와도 끝난다', () => { const r = mk(3, 1); all(r); let n = 0, t = Date.now(); while (r.status !== 'done' && n++ < 30) { t += R.TURN_MS + 1; R.tick(r, Date.now() + R.TURN_MS + 1); for (const p of r.people) R.join(r, p) } assert.equal(r.status, 'done') })
test('긴 글은 거절하고 차례를 지킨다', () => { const r = mk(); all(r); assert.throws(() => R.say(r, r.people[0], 'x'.repeat(6001))); assert.equal(r.turn, r.people[0].id) })
test('@이름은 정확히', () => { const r = R.newRoom({ topic: 't', rounds: 1, who: ['페퍼 - 모더레이터', '페퍼 M1 - 모더레이터', '카맥 - 코어'].map((name) => ({ name, machine: 'local' })) }); r.people.forEach((p) => (p.state = 'joined')); assert.deepEqual(R.called(r, '@페퍼 M1 어때'), [r.people[1].id]); assert.deepEqual(R.called(r, '@페퍼님, @카맥은?'), [r.people[0].id, r.people[2].id]); assert.deepEqual(R.called(r, '@페퍼제로'), []) })
test('두 명 회의에서 한 번 늦어도 이어진다', () => { const r = mk(2, 3); all(r); R.tick(r, Date.now() + R.TURN_MS + 1); assert.equal(r.turn, r.people[1].id); R.say(r, r.people[1], 'x'); assert.equal(r.status, 'talking'); assert.equal(r.turn, r.people[0].id) })
