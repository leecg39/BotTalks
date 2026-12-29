// The update row in Settings: what it offers, and how the page follows an update that replaces the server.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import test from 'node:test'
import {runInNewContext} from 'node:vm'

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8')
const html = read('ui-chat.html')
const between = (from, to) => {
  const start = html.indexOf(from), end = html.indexOf(to, start)
  assert.ok(start >= 0 && end > start, from)
  return html.slice(start, end)
}
const page = {window: {}}
runInNewContext(read('assets/locales.js'), page)
const {messages, names} = page.window.botLocales
const own = runInNewContext(between('const SS=', 'for (const [code, messages]') + '\nSS')
const strings = Object.fromEntries(Object.keys(names).map(code => [code, own[code] || messages[code].app]))
const source = between('async function loadUpd()', 'async function loadWeb()')

const REPORT = {manual: false, pinned: false, available: true, current: {version: '2.1.0'}, failed: null,
  latest: {version: '2.2.0', url: 'https://github.com/leecg39/BotTalks/releases/tag/v2.2.0', date: '2026-12-30T12:00:00Z'}}
const STARTED = {ok: true, from: {version: '2.1.0'}, to: {version: '2.2.0'}, pid: 7}

// `hello(ms)` answers for the time since the update was accepted. Time only moves when the page waits.
function setup({report = REPORT, answer = STARTED, hello = () => null, lang = 'ko'} = {}) {
  const S = strings[lang], state = {reports: [report].flat(), reloads: 0, opened: [], polls: [], sent: 0}
  let now = 0, timers = []
  const context = {
    S, AbortController, ui: () => messages[lang].ui, drawSet() {},
    Date: class extends Date { static now() { return now } },
    setTimeout: (run, ms) => { timers.push({run, at: now + ms}) },
    location: {reload() { state.reloads++ }},
    window: {open: (...args) => state.opened.push(args)},
    srow: (icon, name, sub, right) => ({name, sub, right}),
    cbtn: (label, pri, click) => ({label, click}),
    async api(path, body) {
      if (path === 'hello') {
        state.polls.push(now)
        const reply = hello(now)
        if (reply === 'silent') return new Promise(() => {})
        if (!reply) throw Error(S.disc)
        return reply
      }
      assert.equal(path, 'setup/update')
      if (body) { state.sent++; if (answer instanceof Error) throw answer; return answer }
      const next = state.reports.length > 1 ? state.reports.shift() : state.reports[0]
      if (next instanceof Error) throw next
      return next
    },
  }
  const app = runInNewContext(`let UPD=null,SBUSY=null,SMSG=null\n${source}
    ;({loadUpd,doUpd,row:()=>updRow(k=>SBUSY===k?'spinner':null),message:()=>SMSG,busy:()=>SBUSY})`, context)
  return {...app, S, state, time: () => now, async finish(job) {
    let done = false
    job.then(() => { done = true }, () => { done = true })
    for (let i = 0; !done; i++) {
      assert.ok(i < 500, 'the page never stops waiting')
      await new Promise(resolve => setImmediate(resolve))
      if (done || !timers.length) continue
      timers.sort((a, b) => a.at - b.at)
      const next = timers.shift()
      now = Math.max(now, next.at)
      next.run()
    }
    await job
  }}
}

test('the row offers a newer version with one button', async () => {
  const app = setup()
  assert.equal(app.row().sub, app.S.updCheck)
  await app.loadUpd()
  assert.equal(app.row().sub, '새 판 2.2.0 · 12/30')
  assert.equal(app.row().right.label, app.S.updBtn)
  app.row().right.click()
  assert.equal(app.row().right, 'spinner')
  assert.equal(app.state.sent, 1)
})

test('the row says when there is nothing newer, the check failed, or the install is pinned', async () => {
  const none = {...REPORT, available: false}
  for (const [report, sub, right] of [
    [none, 'updLatest', 'recheck'],
    [Error('offline'), 'updFail', 'recheck'],
    [{...none, pinned: true, latest: {version: null, url: null, date: null}}, 'updPinned', undefined],
  ]) {
    const app = setup({report})
    await app.loadUpd()
    assert.equal(app.row().sub, app.S[sub])
    assert.equal(app.row().right?.label, app.S[right])
  }
})

test('an install that cannot replace itself links to the release page on GitHub only', async () => {
  const manual = {...REPORT, manual: true}
  const app = setup({report: manual})
  await app.loadUpd()
  assert.equal(app.row().sub, '새 판 2.2.0 · 12/30 · ' + messages.ko.ui.manual)
  assert.equal(app.row().right.label, app.S.updOpen)
  app.row().right.click()
  assert.deepEqual(app.state.opened, [[REPORT.latest.url, '_blank', 'noopener']])
  assert.equal(app.state.sent, 0)

  for (const url of ['https://github.com.example.org/x', 'javascript:alert(1)', null]) {
    const other = setup({report: {...manual, latest: {...REPORT.latest, url, date: null}}})
    await other.loadUpd()
    assert.equal(other.row().sub, '새 판 2.2.0 · ' + messages.ko.ui.manual, 'an unknown date is left out')
    assert.equal(other.row().right, null)
  }
  // The answer of an older server has no `latest`.
  const old = setup({report: {manual: true, available: false, current: {version: '2.1.0'}}})
  await old.loadUpd()
  assert.equal(old.row().sub, messages.ko.ui.manual)
  assert.equal(old.row().right, null)
})

test('a failed update stays visible and can be tried again', async () => {
  const app = setup({report: {...REPORT, failed: {version: '2.2.0', at: 1}}})
  await app.loadUpd()
  assert.equal(app.row().sub, '새 판 2.2.0 · 12/30 · 2.2.0 설치에 실패해 이전 버전으로 되돌렸습니다')
  assert.equal(app.row().right.label, app.S.updBtn)
  app.row().right.click()
  assert.equal(app.row().sub, '새 판 2.2.0 · 12/30', 'not while it is tried again')
})

test('the page reloads only when the new version runs in the original process', async () => {
  const app = setup({hello: ms => ms < 3000 ? 'silent' : ms < 9000 ? null
    : ms < 14000 ? {version: '2.2.0', pid: 8} : {version: '2.2.0', pid: 7}})
  const job = app.doUpd()
  assert.equal(app.message().t, app.S.updDoing)
  await app.finish(job)
  assert.equal(app.state.reloads, 1)
  assert.ok(app.time() >= 14000, 'the trial of the new version is not the end')
})

test('an old server that still answers is not a rollback, but its return is', async () => {
  const back = {...REPORT, failed: {version: '2.2.0', at: 1}}
  const old = {version: '2.1.0', pid: 7}
  const app = setup({report: [REPORT, back], hello: ms => ms < 2000 ? old : ms < 20000 ? null : old})
  await app.loadUpd()
  await app.finish(app.doUpd())
  assert.ok(app.time() >= 20000)
  assert.equal(app.state.reloads, 0)
  assert.equal(app.busy(), null)
  assert.equal(app.message(), null, 'the row itself tells it')
  assert.match(app.row().sub, /2\.2\.0 설치에 실패해 이전 버전으로 되돌렸습니다$/)
  assert.equal(app.row().right.label, app.S.updBtn)

  // The hand-over itself failed: the old server never goes away.
  const stayed = setup({report: [REPORT, back], hello: () => old})
  await stayed.loadUpd()
  await stayed.finish(stayed.doUpd())
  assert.ok(stayed.time() > 5000 && stayed.time() < 10000)
  assert.equal(stayed.state.reloads, 0)
  assert.match(stayed.row().sub, /되돌렸습니다$/)

  // GitHub cannot be reached after the rollback, so the row knows nothing about it.
  const offline = setup({report: [REPORT, Error('offline')], hello: ms => ms < 9000 ? null : old})
  await offline.loadUpd()
  await offline.finish(offline.doUpd())
  assert.equal(offline.message().t, offline.S.updBack('2.2.0'))
  assert.equal(offline.message().bad, 1)
})

test('a server that never comes back is reported instead of reloading', async () => {
  for (const hello of [() => null, () => 'silent']) {
    const app = setup({hello})
    await app.finish(app.doUpd())
    assert.ok(app.time() >= 90000 && app.time() < 100000)
    assert.equal(app.state.reloads, 0)
    assert.equal(app.busy(), null)
    assert.equal(app.message().t, app.S.updGone)
    assert.equal(app.message().bad, 1)
  }
})

test('a refused update shows its reason and frees the button', async () => {
  const app = setup({answer: Error(strings.ko.e_upd_answering)})
  await app.loadUpd()
  await app.finish(app.doUpd())
  assert.equal(app.message().t, strings.ko.e_upd_answering)
  assert.equal(app.row().right.label, app.S.updBtn)
  assert.deepEqual(app.state.polls, [])
})

test('an answer without a process id, as from the Node server, waits for the version alone', async () => {
  const {pid, ...answer} = STARTED
  const app = setup({answer, hello: ms => ({version: ms < 4000 ? '2.1.0' : '2.2.0', pid: 99})})
  await app.finish(app.doUpd())
  assert.equal(app.state.reloads, 1)
  assert.ok(app.time() >= 4000 && app.time() < 10000)
})

test('every language names the refusals of the server and no longer promises automatic updates', () => {
  const server = read('crates/bottalks-server/src/update.rs')
  const codes = [...new Set([...server.matchAll(/"(upd_[a-z]+)"/g)].map(match => match[1]))]
  assert.equal(codes.length, 9)
  for (const [code, S] of Object.entries(strings)) {
    for (const key of codes) assert.ok(S['e_' + key]?.length, `${code}.e_${key}`)
    assert.ok(S.updSwap('1.2.3', '4.5.6').includes('1.2.3') && S.updSwap('1.2.3', '4.5.6').includes('4.5.6'), code)
    assert.ok(S.updBack('4.5.6').includes('4.5.6'), code)
    assert.doesNotMatch(S.updLatest, /자동|automat|自动|自動|tự động/i, code)
  }
})
