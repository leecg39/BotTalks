import { execFileSync } from 'node:child_process'
import fs from 'node:fs/promises'
import path from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { HOME } from '../settings.mjs'
import { BROWSER_AGENTS } from './browser-agents.mjs'
import { egoResult, runEgoScript } from './ego-browser.mjs'

const APP = '/Applications/ego lite.app'
const bin = process.env.EGO_BROWSER_BIN || 'ego-browser'
const planFile = path.join(HOME, 'ego-workspace.json')
const origins = { muse: { origin: 'https://muse.ai', route: '/' }, ...BROWSER_AGENTS }

async function readPlan() {
  const plan = JSON.parse(await fs.readFile(planFile, 'utf8'))
  if (!plan.name?.trim()) throw new Error('AIGIT 작업 공간 이름을 지정해 주세요.')
  const tabs = []
  for (const [service, { origin, route }] of Object.entries(origins)) {
    const file = path.join(HOME, service + '-ego.json')
    try { await fs.access(file) } catch { continue }
    tabs.push({ service, origin, route, file })
  }
  return { name: plan.name, tabs }
}

async function restore(plan) {
  return runEgoScript(bin, `
const plan = ${JSON.stringify(plan)};
const existing = (await listTaskSpaces()).find(({ name }) => name === plan.name);
let result;
if (existing?.ownership === 'agentDelegatedToUser') {
  result = { paused: true };
} else {
  const task = !existing ? await taskSpace(plan.name)
    : existing.ownership === 'user' ? await claimTaskSpace(existing.id)
    : await taskSpace(existing.id);
  const fs = await import('node:fs/promises');
  const tabs = await task.tabs();
  const out = [];
  for (const tab of plan.tabs) {
    const match = tabs.find(({ url }) => {
      try {
        const u = new URL(url);
        return u.origin === tab.origin
          && (tab.route === '/' || u.pathname === tab.route || u.pathname.startsWith(tab.route + '/'));
      } catch { return false; }
    });
    let page;
    if (match) {
      page = match.label ? task.page(match.label) : await task.adopt(match.page);
    } else {
      page = await task.newPage();
      await page.goto(new URL(tab.route, tab.origin).href);
    }
    const config = { spaceId: task.spaceId, page: page.label, resumeKeptTab: true };
    await fs.writeFile(tab.file + '.restore', JSON.stringify(config) + '\\n', { mode: 0o600 });
    await fs.rename(tab.file + '.restore', tab.file);
    out.push({ service: tab.service, page: page.label });
  }
  result = { spaceId: task.spaceId, tabs: out };
}
${egoResult('result')}
`, { timeoutMs: 60000 })
}

function browserProcess() {
  const executable = APP + '/Contents/MacOS/ego lite'
  try {
    const processes = execFileSync('/bin/ps', ['-axo', 'pid=,command='], { encoding: 'utf8' })
    for (const line of processes.split('\n')) {
      const row = /^\s*(\d+)\s+(.+)$/.exec(line)
      if (!row) continue
      const [, pid, command] = row
      if (command === executable || (command.startsWith(executable + ' ') && !/\s--ego-server-name(?:[=\s]|$)/.test(command))) {
        return pid
      }
    }
    return null
  } catch { return null }
}

async function watch() {
  const plan = await readPlan()
  await fs.writeFile(path.join(HOME, 'ego-workspace-bridge.pid'), String(process.pid), { mode: 0o600 })
  if (process.platform === 'darwin' && !browserProcess()) {
    execFileSync('/usr/bin/open', ['-gn', '-a', APP])
  }
  let restored = null, lastError = ''
  for (;;) {
    const pid = browserProcess()
    if (!pid) restored = null
    else if (pid !== restored) {
      try {
        const result = await restore(plan)
        if (!result.paused) {
          restored = pid
          console.log(`Ego Browser ${pid}: 작업 공간 ${result.spaceId}, 채팅 탭 ${result.tabs.length}개 복원`)
        }
        lastError = ''
      } catch (error) {
        if (error.message !== lastError) console.error('Ego Browser 복원 대기:', error.message)
        lastError = error.message
      }
    }
    await wait(5000)
  }
}

if (process.argv[2] === 'watch') await watch()
else if (process.argv[2] === 'restore') console.log(await restore(await readPlan()))
else if (process.argv[2] === 'pid') console.log(browserProcess() || '')
else throw new Error('사용법: ego-workspace.mjs watch | restore')
