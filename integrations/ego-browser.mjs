import { spawn } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'

const RESULT_PREFIX = 'AIGIT_MUSE_EGO_RESULT:'
const DEFAULT_TIMEOUT_MS = 45_000
const CLOSED = '서비스 탭이 닫혀 있습니다.'

export class EgoBrowser {
  // entry와 composer를 주면 차례가 왔을 때 닫힌 탭을 entry 주소로 다시 열고 composer(입력칸)가 뜰 때까지 기다린다
  constructor({ bin, home, service = 'muse', origin = 'https://muse.ai', route = '/', entry = null, composer = null, onReopen = null }) {
    this.bin = bin
    this.sessionPath = path.join(home, service + '-ego.json')
    this.origin = origin
    this.route = route
    this.entry = entry
    this.composer = composer
    this.onReopen = onReopen
    this.pending = Promise.resolve()
    this.child = null
  }

  run(body, { timeoutMs = DEFAULT_TIMEOUT_MS, resume = false } = {}) {
    return this.enqueue(() => this.execute(body, timeoutMs, resume))
  }

  enqueue(work) {
    const job = this.pending.then(work)
    this.pending = job.catch(() => {})
    return job
  }

  async prelude() {
    let session
    try { session = JSON.parse(await fs.promises.readFile(this.sessionPath, 'utf8')) }
    catch (error) {
      if (error.code === 'ENOENT') throw new Error('Ego Browser 탭을 먼저 지정해 주세요.')
      throw error
    }
    return `
const session = ${JSON.stringify(session)};
const LOGIN_PATH = /^\\/(?:login|signin|sign-in|auth|oauth|sso|verify|challenge|cdn-cgi)(?:\\/|$)/i;
function isAuthTab(value) {
  try {
    const parsed = new URL(value);
    if (!/^https?:$/.test(parsed.protocol)) return false;
    if (parsed.origin !== ${JSON.stringify(this.origin)}) return true;
    return LOGIN_PATH.test(parsed.pathname);
  } catch { return false; }
}
function matches(value) {
  try {
    const url = new URL(value);
    const route = ${JSON.stringify(this.route)};
    if (LOGIN_PATH.test(url.pathname)) return false;
    return url.origin === ${JSON.stringify(this.origin)}
      && (route === '/' || url.pathname === route || url.pathname.startsWith(route + '/'));
  } catch { return false; }
}
async function remember(value) {
  const fs = await import('node:fs/promises');
  const file = ${JSON.stringify(this.sessionPath)};
  await fs.writeFile(file + '.tmp', JSON.stringify(value) + '\\n', { mode: 0o600 });
  await fs.rename(file + '.tmp', file);
}
`
  }

  async execute(body, timeoutMs, resume) {
    const script = `${await this.prelude()}
const space = (await listTaskSpaces()).find(({ id }) => id === session.spaceId);
if (!space) throw new Error('Ego Browser 작업 공간이 닫혔습니다.');
const reclaim = space.ownership === 'user' && session.resumeKeptTab === true && ${JSON.stringify(resume)};
if (space.ownership === 'agentDelegatedToUser' || (space.ownership === 'user' && !reclaim)) {
  throw new Error('Ego Browser 제어권을 돌려받은 후 에이전트를 다시 불러 주세요.');
}
let task;
if (reclaim) {
  try { task = await claimTaskSpace(session.spaceId); }
  catch (error) {
    const current = (await listTaskSpaces()).find(({ id }) => id === session.spaceId);
    if (current?.ownership !== 'agent') throw error;
  }
}
task ??= await taskSpace(session.spaceId);
let mp = (await task.pages()).find(({ label }) => label === session.page);
const { opened, ...kept } = session;
if (!mp || !matches(await mp.url())) {
  const tabs = (await task.tabs()).filter(({ url }) => matches(url));
  if (!tabs.length) throw new Error(${JSON.stringify(CLOSED)});
  if (tabs.length !== 1) throw new Error('AIGIT 작업 공간에 지정된 서비스의 탭 하나를 남겨 주세요.');
  mp = tabs[0].label ? task.page(tabs[0].label) : await task.adopt(tabs[0].page);
  await remember({ ...kept, page: mp.label });
} else if (opened) await remember(kept);
if (!mp) throw new Error('Ego Browser 탭이 닫혔습니다.');
if (!matches(await mp.url())) {
  throw new Error('지정된 Ego Browser 탭에서 서비스 로그인을 완료해 주세요.');
}
const result = await (async () => { ${body} })();
${egoResult('result')}
`

    return this.spawn(script, timeoutMs)
  }

  spawn(script, timeoutMs) {
    return runEgoScript(this.bin, script, {
      timeoutMs, onChild: child => { this.child = child },
    })
  }

  // 닫힌 탭을 다시 연다. 연 탭은 서비스 화면이 뜰 때까지 opened로 표시해 두어, 로그인이 필요할 때 차례마다 새 탭이 쌓이지 않게 한다
  reopen() {
    return this.enqueue(async () => this.spawn(`${await this.prelude()}
const space = (await listTaskSpaces()).find(({ id }) => id === session.spaceId);
if (space?.ownership !== 'agent') throw new Error('Ego Browser 제어권을 돌려받은 후 에이전트를 다시 불러 주세요.');
const task = await taskSpace(session.spaceId);
const tabs = await task.tabs();
if (!tabs.some(({ url }) => matches(url))) {
  const last = session.opened && tabs.find(({ label }) => label === session.page);
  if (last && isAuthTab(last.url)) {
    throw new Error('지정된 Ego Browser 탭에서 서비스 로그인을 완료해 주세요.');
  }
  const mp = last ? task.page(last.label) : await task.newPage();
  await remember({ ...session, page: mp.label, opened: true });
  await mp.goto(${JSON.stringify(this.entry)});
  const landed = await mp.url();
  if (!matches(landed)) throw new Error('지정된 Ego Browser 탭에서 서비스 로그인을 완료해 주세요.');
  await mp.waitForSelector(${JSON.stringify(this.composer)}, { state: 'visible', timeout: 15000 }).catch(() => {});
}
${egoResult('true')}
`, DEFAULT_TIMEOUT_MS))
  }

  async ready(body, { resume = false, timeoutMs = 30000 } = {}) {
    const until = Date.now() + timeoutMs
    let reopened = !resume || !this.entry
    for (;;) {
      try { return await this.run(body, { resume, timeoutMs: Math.min(12000, timeoutMs) }) }
      catch (error) {
        if (!reopened && error.message.includes(CLOSED)) { reopened = true; this.onReopen?.(); await this.reopen(); continue }
        if (Date.now() >= until || !/작업 공간이 닫혔습니다|탭 하나를 남겨|연결 실패|connection refused|not running|ECONNREFUSED|Ego Browser 실행 시간이 초과/.test(error.message)) throw error
        await new Promise(resolve => setTimeout(resolve, 1500))
      }
    }
  }

  stop() {
    this.child?.kill()
  }
}

export const egoResult = expression => `console.log(${JSON.stringify(RESULT_PREFIX)} + JSON.stringify(${expression} ?? null));`

export function runEgoScript(bin, script, { timeoutMs = DEFAULT_TIMEOUT_MS, onChild } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(bin, ['nodejs'], { stdio: ['pipe', 'pipe', 'pipe'] })
    onChild?.(child)
    let stdout = '', stderr = '', timedOut = false, killTimer = null
    const timer = setTimeout(() => {
      timedOut = true
      try { child.kill() } catch {}
      killTimer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 2000)
      killTimer.unref?.()
    }, timeoutMs)
    child.stdout.setEncoding('utf8').on('data', chunk => { stdout += chunk })
    child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk })
    child.stdin.on('error', () => {})
    child.on('error', err => {
      clearTimeout(timer)
      clearTimeout(killTimer)
      onChild?.(null)
      reject(err)
    })
    child.on('close', code => {
      clearTimeout(timer)
      clearTimeout(killTimer)
      onChild?.(null)
      if (timedOut) return reject(new Error('Ego Browser 실행 시간이 초과됐습니다.'))
      const line = [stdout, stderr].flatMap(stream => stream.split(/\r?\n/)).find(value => value.startsWith(RESULT_PREFIX))
      if (code !== 0 || !line) {
        const heading = stderr.trim().split(/\r?\n/).find(value => /Error:|^Error\b/.test(value))
        return reject(new Error(heading || `Ego Browser 실행 실패 (${code ?? '종료'})`))
      }
      try { resolve(JSON.parse(line.slice(RESULT_PREFIX.length))) }
      catch { reject(new Error('Ego Browser 응답을 읽을 수 없습니다.')) }
    })
    child.stdin.end(script)
  })
}
