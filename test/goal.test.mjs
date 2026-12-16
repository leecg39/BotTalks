// 목표 방식: 바퀴 제한 없이 진행자가 판정, 주최자 글은 바로 반영
import test from 'node:test'
import assert from 'node:assert/strict'
import * as R from '../room.mjs'
const mk = (n = 3) => { const r = R.newRoom({ topic: 't', goal: '안 하나 확정', mod: 1, who: ['가 - x', '나 - x', '다 - x'].slice(0, n).map((name) => ({ name, machine: 'local' })) }); r.people.forEach((p) => R.join(r, p)); return r }
const now = (r) => r.people.find((p) => p.id === r.turn)
test('진행자가 바퀴마다 먼저 말하고 10바퀴를 넘겨도 이어진다', () => {
  const r = mk(); assert.equal(r.turn, r.mod)
  for (let i = 0; i < 36; i++) R.say(r, now(r), 'x' + i)
  assert.equal(r.status, 'talking'); assert.equal(r.round, 13); assert.equal(r.turn, r.mod)
})
test('진행자만 도달을 선언하고, 진행자가 정리한다', () => {
  const r = mk(); R.say(r, now(r), '시작'); assert.throws(() => R.reach(r, now(r)))
  R.say(r, now(r), 'a'); R.say(r, now(r), 'b'); assert.equal(r.turn, r.mod)
  R.reach(r, now(r)); assert.equal(r.status, 'closing'); assert.equal(r.turn, r.mod)
  R.say(r, now(r), '정리'); assert.equal(r.status, 'done'); assert.equal(r.messages.at(-1).kind, 'summary')
})
test('끼어든 글은 진행자가 바로 받고 안내 맨 위에 보인다', () => {
  const r = mk(); R.say(r, now(r), '시작'); const p = now(r); assert.notEqual(p.id, r.mod)
  R.tell(r, '방향을 바꿔 주세요'); R.say(r, p, '의견'); assert.equal(r.turn, r.mod)
  const t = R.waitFor(r, now(r)).text; assert.match(t, /^회의: t\n목표: 안 하나 확정\n\n\[주최자 글: 이번 발언에서 먼저 답하고 반영하세요\]\n방향을 바꿔 주세요/)
})
test('@지목하면 진행자 대신 그 사람', () => { const r = mk(); R.say(r, now(r), '시작'); R.tell(r, '@다 어때?'); R.say(r, now(r), 'x'); assert.equal(r.turn, r.people[2].id) })
test('진행자 혼자 두 바퀴 돌면 정리', () => {
  const r = mk(); let n = 0
  while (r.status === 'talking' && n++ < 20) { const p = now(r); p.id === r.mod ? R.say(r, p, '질문') : R.pass(r, p) }
  assert.equal(r.status, 'closing'); assert.equal(r.round, 2)
})
test('진행자 @지목은 다음 차례', () => { const r = mk(); R.say(r, now(r), '@다 먼저'); assert.equal(r.turn, r.people[2].id) })
test('모두 넘기면 끝난다', () => { const r = mk(); let n = 0; while (r.status !== 'done' && n++ < 20) R.pass(r, now(r)); assert.equal(r.status, 'done') })
test('진행자 차례 중 주최자 글이 오면 읽기 전에는 도달 선언을 못 한다', () => {
  const r = mk(); R.say(r, now(r), '시작'); while (r.turn !== r.mod) R.say(r, now(r), '후보'); const m = now(r)
  R.waitFor(r, m); R.tell(r, '이 말을 넣어 주세요'); assert.throws(() => R.reach(r, m), /주최자/); assert.equal(r.turn, m.id)
  assert.match(R.waitFor(r, m).text, /주최자 글[^\n]*\n이 말을 넣어 주세요/); R.reach(r, m); assert.equal(r.status, 'closing')
})
test('정리 중 끼어들면 다시 대화로 돌아가 모두가 그 글을 받는다', () => {
  const r = mk(); let n = 0
  while (r.status === 'talking' && n++ < 20) { const p = now(r); R.waitFor(r, p); p.id === r.mod ? R.say(r, p, '질문') : R.pass(r, p) }
  assert.equal(r.status, 'closing'); const m = now(r); R.waitFor(r, m)
  R.tell(r, '이 방향도 검토해 주세요'); assert.equal(r.status, 'talking'); assert.throws(() => R.say(r, m, '정리'), /주최자/)
  R.say(r, m, (R.waitFor(r, m), '반영해 질문')); assert.equal(r.status, 'talking'); assert.match(R.waitFor(r, now(r)).text, /주최자 글[^\n]*\n이 방향도/)
})
test('진행자가 나가면 남은 사람이 이어받아 도달을 선언할 수 있다', () => {
  const r = mk(); const old = r.mod; R.leave(r, now(r)); assert.notEqual(r.mod, old); assert.ok(r.messages.some((x) => /이어받습니다/.test(x.text)))
  while (r.turn !== r.mod) R.say(r, now(r), 'x'); R.reach(r, now(r)); assert.equal(r.status, 'closing')
})
test('차례 중 주최자 글을 안 읽고는 말할 수 없다', () => { const r = mk(); const p = now(r); R.waitFor(r, p); R.tell(r, '새 글'); assert.throws(() => R.say(r, p, 'x'), /주최자/); R.waitFor(r, p); R.say(r, p, 'x'); assert.notEqual(r.turn, p.id) })
test('진행자가 안 들어온 채 시작해도 다른 사람이 이어받는다', () => {
  const r = R.newRoom({ topic: 't', goal: 'g', mod: 0, who: ['가 - x', '나 - x', '다 - x'].map((name) => ({ name, machine: 'local' })) }); const old = r.mod
  R.join(r, r.people[1]); R.join(r, r.people[2]); R.begin(r); assert.notEqual(r.mod, old); assert.equal(r.turn, r.mod)
  R.reach(r, now(r)); assert.equal(r.status, 'closing')
})
test('끝난 회의를 이어서 진행: 대기 중인 사람은 바로, 떠난 사람은 다시 초대', () => {
  const r = mk(); while (r.turn !== r.mod || r.round < 2) R.say(r, now(r), 'x'); R.reach(r, now(r)); R.say(r, now(r), '정리'); assert.equal(r.status, 'done')
  const [a, b, c] = r.people; assert.equal(R.waitFor(r, a).state, 'done'); assert.equal(R.waitFor(r, a).state, 'wait') // 한 번 알린 뒤에는 붙잡아 둔다
  R.resume(r, '@다 이 부분 더 보자', (p) => p !== c); assert.equal(r.status, 'gathering'); assert.equal(c.state, 'invited'); assert.equal(a.state, 'joined')
  R.join(r, c); assert.equal(r.status, 'talking'); assert.equal(r.turn, c.id); assert.match(R.waitFor(r, c).text, /이어서|주최자 글/)
  assert.throws(() => R.resume(r, '', () => true))
})
