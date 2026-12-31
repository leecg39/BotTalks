import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { EgoBrowser } from '../integrations/ego-browser.mjs'

const CLOSED = /탭이 닫혀 있습니다|탭 하나를 남겨/

// 탭 목록을 파일에 두는 가짜 Ego Browser. redirect가 있으면 로그인 화면으로 보낸 것처럼 군다
async function fake(t, { tabs, page = 'p2', ownership = 'user', redirect = null, service = {} }) {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'bottalks-ego-reopen-'))
  t.after(() => fs.rm(home, { recursive: true, force: true }))
  const bin = path.join(home, 'ego-browser'), world = path.join(home, 'world.json'), session = path.join(home, 'muse-ego.json')
  const write = (state) => fs.writeFile(world, JSON.stringify({ next: 9, log: [], ownership, redirect, ...state }))
  await write({ tabs })
  await fs.writeFile(session, JSON.stringify({ spaceId: 3, page, resumeKeptTab: true }))
  await fs.writeFile(bin, `#!${process.execPath}
const fs = require('node:fs'), W = ${JSON.stringify(world)};
console.log = console.error;
const w = JSON.parse(fs.readFileSync(W, 'utf8')), save = () => fs.writeFileSync(W, JSON.stringify(w));
const page = label => ({ label, url: async () => w.tabs.find(t => t.label === label).url,
  goto: async url => { w.log.push('goto ' + label + ' ' + url); w.tabs.find(t => t.label === label).url = w.redirect || url; save(); },
  waitForSelector: async selector => { w.log.push('wait ' + selector); save(); if (w.redirect) throw new Error('timeout'); } });
const task = { pages: async () => w.tabs.map(t => page(t.label)), tabs: async () => w.tabs.map(t => ({ ...t, page: page(t.label) })), page,
  adopt: async p => p, newPage: async () => { const label = 'p' + w.next++; w.tabs.push({ label, url: 'about:blank' }); w.log.push('new ' + label); save(); return page(label); } };
const listTaskSpaces = async () => [{ id: 3, ownership: w.ownership }];
const taskSpace = async () => { if (w.ownership !== 'agent') throw new Error('not owned'); return task; };
const claimTaskSpace = async () => { w.ownership = 'agent'; w.log.push('claim'); save(); return task; };
(async () => { await eval('(async () => {' + fs.readFileSync(0, 'utf8') + '})()'); })()
  .catch(error => { console.error('Error: ' + error.message); process.exitCode = 1; });
`, { mode: 0o700 })
  const read = async (file) => JSON.parse(await fs.readFile(file, 'utf8'))
  return {
    browser: new EgoBrowser({ bin, home, entry: 'https://muse.ai/thread/new', composer: '#composer', ...service }),
    sessionPath: session, state: () => read(world), session: () => read(session),
    change: async (patch) => fs.writeFile(world, JSON.stringify({ ...(await read(world)), ...patch })),
  }
}
const URL_OF = 'return await mp.url()'
const other = { label: 'p1', url: 'https://github.com/' }

test('a turn reopens the chat tab when it was closed and leaves other tabs alone', async (t) => {
  const ego = await fake(t, { tabs: [other] })
  assert.equal(await ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 }), 'https://muse.ai/thread/new')
  const { tabs, log } = await ego.state()
  assert.deepEqual(tabs, [other, { label: 'p9', url: 'https://muse.ai/thread/new' }])
  assert.deepEqual(log.filter((x) => x !== 'claim'), ['new p9', 'goto p9 https://muse.ai/thread/new', 'wait #composer'])
  assert.equal((await ego.session()).page, 'p9')
  assert.equal(await ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 }), 'https://muse.ai/thread/new')
  assert.equal((await ego.state()).tabs.length, 2, '열린 탭이 있으면 또 열지 않아야 합니다')
})

test('background reads never open a tab', async (t) => {
  const ego = await fake(t, { tabs: [other], ownership: 'agent' })
  await assert.rejects(ego.browser.run(URL_OF), CLOSED)
  assert.deepEqual((await ego.state()).tabs, [other])
})

test('a turn does not open a tab while the user has delegated control', async (t) => {
  const ego = await fake(t, { tabs: [other], ownership: 'agentDelegatedToUser' })
  await assert.rejects(ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 }), /제어권을 돌려받은 후/)
  assert.deepEqual((await ego.state()).tabs, [other])
})

test('a signed-out service does not pile up tabs and recovers after sign-in', async (t) => {
  const service = { origin: 'https://claude.ai', route: '/duet', entry: 'https://claude.ai/duet' }
  const ego = await fake(t, { tabs: [other], redirect: 'https://accounts.example/login', service })
  const turn = () => ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 })
  for (let i = 0; i < 3; i++) await assert.rejects(turn(), /로그인을 완료해 주세요/)
  let { tabs, log } = await ego.state()
  assert.equal(tabs.length, 2, '로그인 화면이 떠 있으면 새 탭을 또 열지 않아야 합니다')
  assert.equal(log.filter((x) => x.startsWith('goto')).length, 1, '로그인하는 중인 화면을 옮기지 않아야 합니다')
  await ego.change({ redirect: null, tabs: [other, { label: 'p9', url: 'https://claude.ai/new' }] })
  assert.equal(await turn(), 'https://claude.ai/duet')
  assert.equal((await ego.state()).tabs.length, 2)
  // 다 쓴 뒤 사용자가 그 탭을 다른 사이트로 옮겼으면 그 탭은 두고 새로 연다
  await ego.change({ tabs: [other, { label: 'p9', url: 'https://news.example/' }] })
  assert.equal(await turn(), 'https://claude.ai/duet')
  ;({ tabs } = await ego.state())
  assert.deepEqual(tabs.map((x) => x.url), ['https://github.com/', 'https://news.example/', 'https://claude.ai/duet'])
})

test('a turn keeps using the saved tab when the user opened another one of the same service', async (t) => {
  const tabs = [{ label: 'p1', url: 'https://muse.ai/thread/mine' }, { label: 'p2', url: 'https://muse.ai/thread/room' }]
  const ego = await fake(t, { tabs })
  assert.equal(await ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 }), 'https://muse.ai/thread/room')
  const unsure = await fake(t, { tabs, page: 'p7' })
  await assert.rejects(unsure.browser.ready(URL_OF, { resume: true, timeoutMs: 3000 }), /탭 하나를 남겨/)
  assert.equal((await unsure.state()).tabs.length, 2)
})

test('a reopened tab keeps working when the startup restore opened a second one', async (t) => {
  const tabs = [{ label: 'p8', url: 'https://muse.ai/' }, { label: 'p9', url: 'https://muse.ai/thread/new' }]
  const ego = await fake(t, { tabs, page: 'p9', ownership: 'agent' })
  await fs.writeFile(ego.sessionPath, JSON.stringify({ spaceId: 3, page: 'p9', resumeKeptTab: true, opened: true }))
  assert.equal(await ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 }), 'https://muse.ai/thread/new')
  assert.deepEqual(await ego.session(), { spaceId: 3, page: 'p9', resumeKeptTab: true })
})

test('same-origin login path is not overwritten when reopening a closed tab', async (t) => {
  for (const [service, redirect] of [
    [{ origin: 'https://claude.ai', route: '/duet', entry: 'https://claude.ai/duet' }, 'https://claude.ai/login?next=%2Fduet'],
    [{ origin: 'https://muse.ai', route: '/', entry: 'https://muse.ai/thread/new' }, 'https://muse.ai/login?next=%2Fthread%2Fnew'],
  ]) {
    const ego = await fake(t, { tabs: [other], redirect, service })
    const turn = () => ego.browser.ready(URL_OF, { resume: true, timeoutMs: 10000 })
    await assert.rejects(turn(), /로그인을 완료해 주세요/)
    await assert.rejects(turn(), /로그인을 완료해 주세요/)
    const { tabs, log } = await ego.state()
    assert.equal(tabs.length, 2, '동일 출처 로그인 탭을 새로 또 열지 않아야 합니다')
    assert.equal(log.filter((x) => x.startsWith('goto')).length, 1, '동일 출처 로그인 화면을 덮어쓰지 않아야 합니다')
    assert.equal((await ego.session()).opened, true, '로그인 완료 전 opened 플래그가 지워지지 않아야 합니다')
  }
})
