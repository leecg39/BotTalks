import { spawn } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'

const RESULT_PREFIX = 'AIGIT_MUSE_EGO_RESULT:'
const DEFAULT_TIMEOUT_MS = 45_000

export class EgoBrowser {
  constructor({ bin, home, service = 'muse', origin = 'https://muse.ai', route = '/' }) {
    this.bin = bin
    this.sessionPath = path.join(home, service + '-ego.json')
    this.origin = origin
    this.route = route
    this.pending = Promise.resolve()
    this.child = null
  }

  run(body, { timeoutMs = DEFAULT_TIMEOUT_MS, resume = false } = {}) {
    const job = this.pending.then(() => this.execute(body, timeoutMs, resume))
    this.pending = job.catch(() => {})
    return job
  }

  async execute(body, timeoutMs, resume) {
    let session
    try { session = JSON.parse(await fs.promises.readFile(this.sessionPath, 'utf8')) }
    catch (error) {
      if (error.code === 'ENOENT') throw new Error('Ego Browser 탭을 먼저 지정해 주세요.')
      throw error
    }

    const script = `
const session = ${JSON.stringify(session)};
function matches(value) {
  try {
    const url = new URL(value);
    const route = ${JSON.stringify(this.route)};
    return url.origin === ${JSON.stringify(this.origin)}
      && (route === '/' || url.pathname === route || url.pathname.startsWith(route + '/'));
  } catch { return false; }
}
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
if (reclaim || !mp || !matches(await mp.url())) {
  const tabs = (await task.tabs()).filter(({ url }) => matches(url));
  if (tabs.length !== 1) throw new Error('AIGIT 작업 공간에 지정된 서비스의 탭 하나를 남겨 주세요.');
  mp = tabs[0].label ? task.page(tabs[0].label) : await task.adopt(tabs[0].page);
  const fs = await import('node:fs/promises');
  const file = ${JSON.stringify(this.sessionPath)};
  await fs.writeFile(file + '.tmp', JSON.stringify({ ...session, page: mp.label }) + '\\n', { mode: 0o600 });
  await fs.rename(file + '.tmp', file);
}
if (!mp) throw new Error('Ego Browser 탭이 닫혔습니다.');
if (!matches(await mp.url())) {
  throw new Error('지정된 Ego Browser 탭에서 서비스 로그인을 완료해 주세요.');
}
const result = await (async () => { ${body} })();
${egoResult('result')}
`

    return runEgoScript(this.bin, script, {
      timeoutMs, onChild: child => { this.child = child },
    })
  }

  async ready(body, { resume = false, timeoutMs = 30000 } = {}) {
    const until = Date.now() + timeoutMs
    for (;;) {
      try { return await this.run(body, { resume, timeoutMs: Math.min(12000, timeoutMs) }) }
      catch (error) {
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
    let stdout = '', stderr = '', timedOut = false
    const timer = setTimeout(() => { timedOut = true; child.kill() }, timeoutMs)
    child.stdout.setEncoding('utf8').on('data', chunk => { stdout += chunk })
    child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk })
    child.stdin.on('error', () => {})
    child.on('error', reject)
    child.on('close', code => {
      clearTimeout(timer)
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
