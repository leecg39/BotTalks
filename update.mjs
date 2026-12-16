// 업데이트(12-02): 설정 화면의 버튼 한 번으로 GitHub 공개 저장소(beyondworks/aigit)의 최신 판을 받아 고정 자리(~/.agenttalk/app)에 넣고 다시 띄운다.
// - 받기: GitHub가 주는 그 커밋의 묶음(tar.gz)을 내려받아 풀고, server.mjs·package.json이 있는지 확인한 뒤에만 넣는다.
// - 넣기: 폴더를 통째로 바꾸지 않고 파일을 제자리에 덮어쓴다(윈도우는 돌고 있는 폴더 이름을 못 바꿈). 넣기 전에 지금 판을 .prev로 남겨, 실패하면 되돌린다.
// - 개발 폴더(설정 "app"으로 직접 정한 자리)는 git으로 관리하므로 손대지 않는다.
// - 판 비교는 커밋(.aigit-commit)으로 하고, 커밋 기록이 없는 설치(플러그인으로 깐 판)는 판 번호로 비교한다.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawn } from 'node:child_process'
import { appDir, version, newer } from './app.mjs'
import { settings, HOME } from './settings.mjs'

export const REPO = 'beyondworks/aigit'
const SKIP = new Set(['.git', 'test', 'node_modules', '.uploads', '.DS_Store', 'target'])
const stampOf = (d) => { try { return fs.readFileSync(path.join(d, '.aigit-commit'), 'utf8').trim() } catch { return null } }
// 오래 걸리는 명령은 서버를 멈추지 않게 따로 돌린다(검수 낮음: spawnSync가 서버 전체를 멈춤)
const run = (cmd, args, ms = 120000) => new Promise((ok) => { let c; try { c = spawn(cmd, args, { windowsHide: true, shell: process.platform === 'win32' && !/\.exe$/i.test(cmd) }) } catch (e) { return ok({ status: -1, error: e }) } let err = ''; const t = setTimeout(() => { try { c.kill() } catch {} ok({ status: -1, stderr: err + ' 시간 초과' }) }, ms); c.stderr?.on('data', (d) => (err += d)); c.stdout?.on('data', () => {}); c.on('error', (e) => { clearTimeout(t); ok({ status: -1, error: e }) }); c.on('close', (status) => { clearTimeout(t); ok({ status, stderr: err }) }) })
const gh = (u) => fetch(u, { headers: { accept: 'application/vnd.github+json', 'user-agent': 'aigit-updater' }, signal: AbortSignal.timeout(15000) })

export async function check() {
  const dir = appDir(), cur = { version: version(dir), commit: stampOf(dir) }, pinned = !!settings().app
  const r = await gh(`https://api.github.com/repos/${REPO}/commits/main`); if (!r.ok) throw new Error(`GitHub에서 최신 판을 확인하지 못했습니다(HTTP ${r.status})`)
  const j = await r.json(), sha = String(j.sha || '')
  let ver = null; try { ver = (await (await gh(`https://raw.githubusercontent.com/${REPO}/${sha}/package.json`)).json()).version || null } catch {}
  const latest = { commit: sha, version: ver, date: j.commit?.committer?.date || null, message: String(j.commit?.message || '').split('\n')[0].slice(0, 160) }
  const available = cur.commit ? cur.commit !== sha : newer(ver, cur.version)
  return { current: cur, latest, available, pinned }
}

export async function apply() {
  if (settings().app) throw new Error('개발 폴더(설정 "app")로 지정된 PC라 버튼 업데이트를 하지 않습니다. 그 폴더는 git으로 받아 주세요')
  const info = await check(), sha = info.latest.commit; if (!/^[0-9a-f]{40}$/.test(sha)) throw new Error('최신 커밋을 알 수 없습니다')
  if (!info.available) throw new Error('이미 최신 판입니다')
  if (newer(info.current.version, info.latest.version)) throw new Error(`지금 판(${info.current.version})이 GitHub 판(${info.latest.version})보다 새것이라 내리지 않습니다`)
  const target = appDir(), work = path.join(HOME, `.update-${process.pid}`)
  fs.rmSync(work, { recursive: true, force: true }); fs.mkdirSync(work, { recursive: true, mode: 0o700 })
  try {
    const res = await fetch(`https://codeload.github.com/${REPO}/tar.gz/${sha}`, { signal: AbortSignal.timeout(120000) }); if (!res.ok) throw new Error(`내려받기 실패(HTTP ${res.status})`)
    const tgz = path.join(work, 'aigit.tar.gz'); fs.writeFileSync(tgz, Buffer.from(await res.arrayBuffer()))
    const x = await run('tar', ['-xzf', tgz, '-C', work]); if (x.status !== 0) throw new Error(`압축 풀기 실패: ${(x.stderr || '').trim().slice(0, 200)}`)
    const src = fs.readdirSync(work).map((n) => path.join(work, n)).find((p) => fs.statSync(p).isDirectory())
    if (!src || !fs.existsSync(path.join(src, 'server.mjs')) || !version(src)) throw new Error('받은 묶음에 에이지트 파일이 없습니다')
    const prev = target + '.prev'
    fs.rmSync(prev, { recursive: true, force: true })
    if (fs.existsSync(target)) fs.cpSync(target, prev, { recursive: true, filter: (s) => !SKIP.has(path.basename(s)) })   // 되돌리기용
    try {
      fs.mkdirSync(target, { recursive: true }); fs.cpSync(src, target, { recursive: true, force: true, filter: (s) => !SKIP.has(path.basename(s)) })
      for (const f of ['aigit', 'agenttalk']) try { fs.chmodSync(path.join(target, f), 0o755) } catch {}
      fs.writeFileSync(path.join(target, '.aigit-commit'), sha)
      fs.rmSync(path.join(HOME, 'update-failed.json'), { force: true })   // 새로 받은 판으로 다시 시도
    } catch (e) { if (fs.existsSync(prev)) fs.cpSync(prev, target, { recursive: true, force: true }); throw new Error(`새 판을 넣지 못해 되돌렸습니다: ${e.message}`) }
    const caches = syncPluginCaches(target)   // 이미 떠 있는 옛 플러그인이 새 판을 옛 판으로 되덮지 못하게(검수 높음)
    return { from: info.current, to: { version: version(target), commit: sha }, prev, caches, plugin: await pluginUpdate() }
  } finally { fs.rmSync(work, { recursive: true, force: true }) }
}

// Claude Code 플러그인(에이지트 MCP 도구)도 같은 판으로. claude 명령이 없거나 실패해도 업데이트 자체는 끝난 것으로 본다
async function pluginUpdate() {
  const bins = process.platform === 'win32' ? ['claude.cmd', 'claude.exe', 'claude'] : ['claude', path.join(os.homedir(), '.local/bin/claude'), '/opt/homebrew/bin/claude', '/usr/local/bin/claude']
  for (const b of bins) {
    const m = await run(b, ['plugin', 'marketplace', 'update', 'aigit'])
    if (m.error) continue
    const u = await run(b, ['plugin', 'update', 'aigit@aigit'])
    return u.status === 0 ? 'ok' : 'failed'
  }
  return 'no-claude'
}

// Claude가 남겨 둔 옛 플러그인 폴더(~/.claude/plugins/cache/aigit/aigit/<판>)도 새 파일로 맞춘다.
// 업데이트 전에 열린 Claude 세션은 그 옛 폴더의 코드로 aigit 명령을 다시 실행하는데, 옛 ensureApp은 판 번호가 다르기만 하면 고정 자리를 덮어쓴다(검수 높음)
function syncPluginCaches(target) {
  const root = path.join(os.homedir(), '.claude', 'plugins', 'cache', 'aigit', 'aigit'); let n = 0
  let dirs = []; try { dirs = fs.readdirSync(root).map((d) => path.join(root, d)) } catch { return 0 }
  for (const d of dirs) {
    try { if (JSON.parse(fs.readFileSync(path.join(d, 'package.json'), 'utf8')).name !== 'aigit') continue } catch { continue }
    try { fs.cpSync(target, d, { recursive: true, force: true, filter: (s) => !SKIP.has(path.basename(s)) }); n++ } catch {}
  }
  return n
}

// 다시 띄운 뒤 새 판이 실제로 떴는지 따로 된 프로세스가 지켜보고, 45초 안에 안 뜨면 .prev로 되돌려 다시 띄운다(검수 중간)
export function watch({ target, prev, ver, port, restart }) {
  if (!restart) return   // 자동 실행이 없는 PC는 서버가 나중에(도구가 부를 때) 뜨므로 실패를 판단하지 않는다(재검수 중간)
  const code = `const [t,p,v,port,cmd,home]=process.argv.slice(1);const fs=require('fs'),cp=require('child_process');const end=Date.now()+45000;(async function loop(){try{const r=await fetch('http://127.0.0.1:'+port+'/api/hello');const j=await r.json();if(j.version===v)return}catch{}if(Date.now()<end)return setTimeout(loop,1500);try{fs.cpSync(p,t,{recursive:true,force:true});fs.rmSync(require('path').join(t,'.aigit-commit'),{force:true});fs.writeFileSync(require('path').join(home,'update-failed.json'),JSON.stringify({version:v,at:Date.now()}))}catch{}const c=JSON.parse(cmd||'null');if(c)cp.spawnSync(c[0],c.slice(1),{stdio:'ignore',windowsHide:true})})()`
  spawn(process.execPath, ['-e', code, target, prev, String(ver), String(port), JSON.stringify(restart || null), HOME], { detached: true, stdio: 'ignore', windowsHide: true }).unref()
}
