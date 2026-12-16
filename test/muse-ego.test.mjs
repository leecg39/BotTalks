import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { EgoBrowser } from '../integrations/ego-browser.mjs'

test('Muse reuses its saved Ego tab and pauses when a user holds control', async (t) => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'aigit-muse-test-'))
  t.after(() => fs.rm(home, { recursive: true, force: true }))
  const bin = path.join(home, 'ego-browser')
  const file = path.join(home, 'muse-ego.json')
  await fs.writeFile(bin, `#!${process.execPath}
const fs = require('node:fs');
console.log = console.error; // Ego Browser forwards script console output to stderr.
const ownership = JSON.parse(fs.readFileSync(${JSON.stringify(file)}, 'utf8')).ownership;
const mp = { label: 'p2', url: async () => 'https://muse.ai/thread/test' };
const listTaskSpaces = async () => [{ id: 3, ownership }];
const taskSpace = async id => {
  if (id !== 3 || ownership !== 'agent') throw new Error('unexpected task claim');
  return { pages: async () => [{ label: 'p1' }, mp, { ...mp, label: 'p3' }] };
};
const claimTaskSpace = async id => {
  if (id !== 3 || ownership !== 'user') throw new Error('unexpected kept space claim');
  return {
    pages: async () => [],
    tabs: async () => [{ url: await mp.url(), page: mp }],
    adopt: async page => ({ ...page, label: 'p3' }),
  };
};
(async () => { await eval('(async () => {' + fs.readFileSync(0, 'utf8') + '})()'); })()
  .catch(error => { console.error('Error: ' + error.message); process.exitCode = 1; });
`, { mode: 0o700 })
  const configure = ownership => fs.writeFile(file, JSON.stringify({ spaceId: 3, page: 'p2', ownership, resumeKeptTab: true }))
  const browser = new EgoBrowser({ bin, home })
  await assert.rejects(browser.run('return await mp.url()'), /먼저 지정/)
  await configure('agentDelegatedToUser')
  await assert.rejects(browser.run('return await mp.url()'), /제어권을 돌려받은 후/)
  await configure('agent')
  const read = () => browser.run('return await mp.url()')
  assert.deepEqual(await Promise.all([read(), read()]), Array(2).fill('https://muse.ai/thread/test'))
  await configure('user')
  await assert.rejects(read(), /제어권을 돌려받은 후/)
  assert.equal(await browser.run('return await mp.url()', { resume: true }), 'https://muse.ai/thread/test')
  assert.equal(JSON.parse(await fs.readFile(file, 'utf8')).page, 'p3')
})
