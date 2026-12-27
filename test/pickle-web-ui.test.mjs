import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'

const html = readFileSync(new URL('../ui-chat.html', import.meta.url), 'utf8')
const line = start => {
  const found = html.split('\n').filter(l => l.startsWith(start))
  assert.equal(found.length, 1, start)
  return found[0]
}
const webOn = { on: true, guests: [{ id: 'pickle', hasPass: true, loggedIn: true }] }
const blocked = { id: 'a', active: false, state: 'error', errorCode: 'app_proof_required' }

function mount({ PK = null, WEB = null, reply } = {}) {
  const calls = []
  const ctx = vm.createContext({
    PK, WEB, PKK: '', PKSEQ: 0, SMSG: null, S: {}, calls,
    api: async path => { calls.push(path); return reply },
    loadWeb: () => calls.push('loadWeb'), loadSet: async () => {}, drawSet: () => {},
    pkStop: () => {}, pkSchedule: () => {}, setOpen: () => true, setTimeout: () => {},
  })
  vm.runInContext(['const pkNoApp=', 'const pkViaWeb=', 'async function pkStart(', 'async function pkPoll('].map(line).join('\n'), ctx)
  return { ctx, calls, viaWeb: need => vm.runInContext(`pkViaWeb({need:${JSON.stringify(need)}})`, ctx) }
}

test('웹 연결이 로그인돼 있으면 휴대폰 인증 오류 대신 웹 연결 상태를 보여 준다', () => {
  for (const need of ['login', 'app_proof']) {
    assert.equal(mount({ WEB: webOn }).viaWeb(need), true, need)
    assert.equal(mount({ WEB: webOn, PK: blocked }).viaWeb(need), true, need)
    assert.equal(mount({ WEB: webOn, PK: { state: 'error', errorCode: 'bridge_unavailable' } }).viaWeb(need), true, need)
  }
})

test('웹 연결로 쓸 수 없거나 다른 오류이면 기존 휴대폰 인증 화면을 유지한다', () => {
  const guest = loggedIn => ({ on: true, guests: [{ id: 'pickle', hasPass: true, loggedIn }] })
  for (const WEB of [null, { error: 'x' }, { on: true }, guest(false), { ...webOn, on: false }, { on: true, guests: [{ id: 'keyring', loggedIn: true }] }]) {
    assert.equal(mount({ WEB, PK: blocked }).viaWeb('login'), false, JSON.stringify(WEB))
  }
  assert.equal(mount({ WEB: webOn, PK: { active: true, state: 'qr' } }).viaWeb('login'), false)
  assert.equal(mount({ WEB: webOn, PK: { state: 'error', errorCode: 'timeout' } }).viaWeb('login'), false)
  assert.equal(mount({ WEB: webOn }).viaWeb(null), false)
})

test('인증이 막히면 웹 로그인 상태를 새로 읽는다', async () => {
  const start = mount({ reply: blocked })
  await vm.runInContext('pkStart()', start.ctx)
  assert.deepEqual(start.calls, ['setup/pickle/passkey/start', 'loadWeb'])
  const poll = mount({ PK: { id: 'a', active: true, state: 'verifying' }, reply: blocked })
  await vm.runInContext('pkPoll(0)', poll.ctx)
  await vm.runInContext('pkPoll(0)', poll.ctx)
  assert.equal(poll.calls.filter(c => c === 'loadWeb').length, 1)
})

test('피클 줄과 오류 카드가 같은 판단을 쓴다', () => {
  assert.ok(html.includes("else if(k==='pickle'&&pkViaWeb(a))"))
  assert.ok(html.includes("if(k==='pickle'&&PK&&!a.connected&&!pkViaWeb(a))ag.append(pkBox())"))
})
