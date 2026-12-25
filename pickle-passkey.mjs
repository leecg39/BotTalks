// 피클 패스키(FIDO2 CTAP2 Hybrid / caBLE v2) QR 로그인 관리(2026-12-08)
// - 일반 사용자는 터미널·Rust 설치 없이 설정 화면에서 「연결」 → QR 스캔만으로 독립 세션(pickle-session.json)을 받는다.
// - 헬퍼 바이너리(aigit-passkey)는 플랫폼별 사전 빌드(GitHub Release + SHA256SUMS 검증)를 ~/.agenttalk/bin/에 1회 자동 저장한다.
// - 토큰 평문은 헬퍼가 0600 파일로 직접 저장하며 stdout·API·로그 어디에도 내보내지 않는다.
import crypto from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { spawn, spawnSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { HOME } from './settings.mjs'

const DIR = path.dirname(fileURLToPath(import.meta.url))
export const REPO = 'beyondworks/aigit'
export const HELPER_VER = '0.1.0'
export const HELPER_TAG = `passkey-v${HELPER_VER}`

const ASSETS = {
  'darwin-arm64': 'aigit-passkey-darwin-arm64',
  'darwin-x64': 'aigit-passkey-darwin-x64',
  'win32-x64': 'aigit-passkey-win32-x64.exe',
  'linux-x64': 'aigit-passkey-linux-x64',
}

const liveProcs = new Set()

function trackProc(p) {
  if (!p) return p
  liveProcs.add(p)
  p.once('close', () => liveProcs.delete(p))
  p.once('error', () => liveProcs.delete(p))
  return p
}

function killChild(p) {
  if (!p) return
  try { p.stdin?.end() } catch {}
  try { p.kill('SIGTERM') } catch {}
  const t = setTimeout(() => { try { p.kill('SIGKILL') } catch {} }, 1500)
  t.unref?.()
}

export function assetName(platform = process.platform, arch = process.arch) {
  return ASSETS[`${platform}-${arch}`] || null
}

export function qrSvg(text) {
  const qrcode = createRequire(import.meta.url)('./vendor/qrcode-generator/qrcode.cjs')
  const q = qrcode(0, 'M')
  q.addData(text)
  q.make()
  return q.createSvgTag({ cellSize: 4, margin: 2, scalable: true })
}

export function qrTerminal(text) {
  const qrcode = createRequire(import.meta.url)('./vendor/qrcode-generator/qrcode.cjs')
  const q = qrcode(0, 'M')
  q.addData(text)
  q.make()
  const n = q.getModuleCount(), pad = 2, rows = []
  const dark = (r, c) => r >= 0 && c >= 0 && r < n && c < n && q.isDark(r, c)
  for (let r = -pad; r < n + pad; r += 2) {
    let line = ''
    for (let c = -pad; c < n + pad; c++) {
      const top = dark(r, c), bot = dark(r + 1, c)
      line += top && bot ? ' ' : top ? '▄' : bot ? '▀' : '█'
    }
    rows.push(line)
  }
  return rows.join('\n')
}

// 피클 서버가 공식 앱 증명이 없는 클라이언트를 거절한 경우(2026-12-19~). 패스키·블루투스 문제가 아니라 다시 시도해도 같으므로 따로 구분한다
export const APP_PROOF_MSG = '피클 서버가 공식 앱 로그인만 허용하고 있어 PC에서 바로 연결할 수 없습니다. 패스키 문제가 아닙니다. 설정 → 웹 연결로 피클을 초대해 주세요.'
export function loginErrorCode(code, message) {
  if (code === 'server_rejected' && /\bapp_proof_required\b/.test(String(message || ''))) return 'app_proof_required'
  return typeof code === 'string' ? code : 'unknown'
}

export function parseSha256Sums(text, file) {
  for (const raw of String(text || '').split(/\r?\n/)) {
    const m = raw.trim().match(/^([0-9a-f]{64})\s+\*?(.+)$/i)
    if (m && path.basename(m[2].trim()) === file) return m[1].toLowerCase()
  }
  return null
}

function isExecutable(p) {
  try {
    if (!p || !fs.existsSync(p) || !fs.statSync(p).isFile()) return false
    if (process.platform !== 'win32') fs.accessSync(p, fs.constants.X_OK)
    return true
  } catch { return false }
}

function matchesHelperVersion(binPath) {
  try {
    const r = spawnSync(binPath, ['--version'], { encoding: 'utf8', timeout: 3000, windowsHide: true })
    return r.status === 0 && String(r.stdout || '').trim() === `aigit-passkey ${HELPER_VER}`
  } catch { return false }
}

function findCargo() {
  const names = process.platform === 'win32' ? ['cargo.exe', 'cargo'] : ['cargo']
  const dirs = [
    ...(process.env.PATH || '').split(path.delimiter),
    path.join(os.homedir(), '.cargo', 'bin'),
    ...(process.platform === 'darwin' ? ['/opt/homebrew/opt/rustup/bin', '/opt/homebrew/bin'] : []),
  ].filter(Boolean)
  for (const d of dirs) {
    for (const n of names) {
      const p = path.join(d, n)
      if (isExecutable(p)) return p
    }
  }
  return null
}

function runCmd(cmd, args, { cwd, timeoutMs = 240000, signal, onSpawn } = {}) {
  return new Promise((resolve) => {
    if (signal?.aborted) return resolve({ status: -1, stderr: '취소됨' })
    let c
    try { c = trackProc(spawn(cmd, args, { cwd, windowsHide: true, stdio: ['ignore', 'ignore', 'pipe'] })) }
    catch (e) { return resolve({ status: -1, stderr: String(e.message || e) }) }
    onSpawn?.(c)
    let stderr = ''
    const onAbort = () => killChild(c)
    signal?.addEventListener('abort', onAbort, { once: true })
    const t = setTimeout(() => { killChild(c); resolve({ status: -1, stderr: stderr + '\n시간 초과' }) }, timeoutMs)
    c.stderr?.on('data', (d) => { if (stderr.length < 4000) stderr += d })
    c.on('error', (e) => { clearTimeout(t); signal?.removeEventListener('abort', onAbort); resolve({ status: -1, stderr: String(e.message || e) }) })
    c.on('close', (status) => { clearTimeout(t); signal?.removeEventListener('abort', onAbort); resolve({ status, stderr }) })
  })
}

function combinedSignal(ms, parentSignal) {
  const timeoutSig = AbortSignal.timeout(ms)
  return parentSignal ? AbortSignal.any([timeoutSig, parentSignal]) : timeoutSig
}

async function downloadHelper(asset, dest, fetchImpl = fetch, signal) {
  const base = `https://github.com/${REPO}/releases/download/${HELPER_TAG}`
  const sumRes = await fetchImpl(`${base}/SHA256SUMS.txt`, { signal: combinedSignal(20000, signal) })
  if (!sumRes.ok) throw new Error(`SHA256SUMS.txt HTTP ${sumRes.status}`)
  const expected = parseSha256Sums(await sumRes.text(), asset)
  if (!expected) throw new Error(`${asset} 체크섬을 찾지 못했습니다`)

  const binRes = await fetchImpl(`${base}/${asset}`, { signal: combinedSignal(120000, signal) })
  if (!binRes.ok) throw new Error(`${asset} HTTP ${binRes.status}`)
  const buf = Buffer.from(await binRes.arrayBuffer())
  const actual = crypto.createHash('sha256').update(buf).digest('hex')
  if (actual !== expected) {
    throw Object.assign(new Error('내려받은 패스키 도구 무결성(SHA-256) 검증에 실패했습니다'), {
      code: 'helper_integrity',
      integrity: true,
    })
  }

  fs.mkdirSync(path.dirname(dest), { recursive: true, mode: 0o700 })
  const tmp = `${dest}.tmp.${process.pid}.${Date.now()}`
  try {
    fs.writeFileSync(tmp, buf, { mode: 0o755 })
    if (process.platform !== 'win32') fs.chmodSync(tmp, 0o755)
    fs.renameSync(tmp, dest)
  } catch (e) {
    try { fs.unlinkSync(tmp) } catch {}
    throw e
  }
  return dest
}

export async function resolveHelper({ onStatus = () => {}, home = HOME, dir = DIR, fetchImpl = fetch, signal, onSpawn } = {}) {
  const override = process.env.AIGIT_PASSKEY_BIN
  if (override && isExecutable(override)) return override

  // 1) 버전이 일치하는 캐시된 사전 빌드 우선
  const asset = assetName()
  const cached = asset ? path.join(home, 'bin', `${HELPER_VER}-${asset}`) : null
  if (cached && isExecutable(cached)) return cached

  // 2) 개발 빌드(현재 HELPER_VER과 버전이 일치할 때만 사용 — 구버전 잔존 차단)
  const exe = process.platform === 'win32' ? 'aigit-passkey.exe' : 'aigit-passkey'
  const devBin = path.join(dir, 'passkey', 'target', 'release', exe)
  if (isExecutable(devBin) && matchesHelperVersion(devBin)) return devBin

  // 3) GitHub Release 사전 빌드 자동 내려받기 + SHA-256 무결성 검증
  let dlErr = null
  if (asset && cached) {
    onStatus('downloading')
    try { return await downloadHelper(asset, cached, fetchImpl, signal) }
    catch (e) {
      if (e?.integrity || signal?.aborted) throw e
      dlErr = e
    }
  }

  if (signal?.aborted) throw Object.assign(new Error('취소되었습니다'), { code: 'cancelled' })

  // 4) 개발 환경·미지원 아키텍처·릴리스 전 테스트용 로컬 빌드 보조 경로(--locked 고정)
  const manifest = path.join(dir, 'passkey', 'Cargo.toml')
  const cargo = fs.existsSync(manifest) ? findCargo() : null
  if (cargo) {
    onStatus('building')
    const r = await runCmd(cargo, ['build', '--release', '--locked', '--manifest-path', manifest], { signal, onSpawn })
    if (signal?.aborted) throw Object.assign(new Error('취소되었습니다'), { code: 'cancelled' })
    if (r.status === 0 && isExecutable(devBin)) return devBin
    throw Object.assign(new Error(`패스키 도구 빌드 실패: ${(r.stderr || '').trim().slice(-240)}`), { code: 'helper_unavailable' })
  }

  const why = asset
    ? `패스키 도구를 내려받지 못했습니다(${dlErr ? dlErr.message : '알 수 없는 오류'}). 네트워크 연결을 확인한 뒤 다시 시도해 주세요.`
    : `현재 PC(${process.platform}/${process.arch})용 사전 빌드 패스키 도구가 없습니다.`
  throw Object.assign(new Error(why), { code: 'helper_unavailable' })
}

// ---- 서버용 단일 진행 세션 관리 ----
let cur = null   // { id, active, state, qr, done, error, errorCode, msg, proc, abort, finalizing }

export function cancelPasskeyLogin() {
  if (!cur) return { ok: true }
  const prev = cur
  cur = null
  try { prev.abort?.abort() } catch {}
  killChild(prev.proc)
  return { ok: true }
}

export function passkeyStatus() {
  if (!cur) return { active: false, state: 'idle' }
  return {
    id: cur.id,
    active: cur.active,
    state: cur.state,
    qr: cur.qr || null,
    done: !!cur.done,
    error: cur.error || null,
    errorCode: cur.errorCode || null,
    msg: cur.msg || null,
  }
}

export function startPasskeyLogin({ home = HOME, dir = DIR, onDone, fetchImpl = fetch, timeoutSecs = 180 } = {}) {
  cancelPasskeyLogin()
  const id = crypto.randomBytes(6).toString('hex')
  const abort = new AbortController()
  const st = { id, active: true, state: 'preparing', qr: null, done: false, error: null, errorCode: null, msg: null, proc: null, abort, finalizing: false }
  cur = st
  const isMine = () => cur === st
  const sessionPath = path.join(home, 'pickle-session.json')

  ;(async () => {
    let bin
    try {
      bin = await resolveHelper({
        onStatus: (s) => { if (isMine()) st.state = s },
        onSpawn: (p) => { if (isMine()) st.proc = p },
        home,
        dir,
        fetchImpl,
        signal: abort.signal,
      })
    } catch (e) {
      if (!isMine()) return
      st.proc = null
      st.active = false
      st.state = 'error'
      st.qr = null
      st.errorCode = e.code || 'helper_unavailable'
      st.error = String(e.message || e).slice(0, 300)
      return
    }
    if (!isMine()) return

    st.state = 'initializing'
    let child
    try {
      child = trackProc(spawn(bin, ['--out', sessionPath, '--watch-stdin', '--timeout-secs', String(timeoutSecs)], {
        stdio: ['pipe', 'pipe', 'pipe'],
        windowsHide: true,
      }))
    } catch (e) {
      if (!isMine()) return
      st.active = false
      st.state = 'error'
      st.qr = null
      st.errorCode = 'helper_unavailable'
      st.error = String(e.message || e).slice(0, 300)
      return
    }
    st.proc = child

    let buf = '', stderr = ''
    child.stderr?.on('data', (d) => { if (stderr.length < 1000) stderr += d })
    child.stdout?.setEncoding('utf8')
    child.stdout?.on('data', (chunk) => {
      if (!isMine()) return
      buf += chunk
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim()
        buf = buf.slice(nl + 1)
        if (!line) continue
        let ev
        try { ev = JSON.parse(line) } catch { continue }
        if (ev.event === 'qr' && typeof ev.url === 'string' && ev.url) {
          st.qr = qrSvg(ev.url)
          st.state = 'qr'
        } else if (ev.event === 'status' && typeof ev.state === 'string') {
          st.state = ev.state
        } else if (ev.event === 'error') {
          st.active = false
          st.state = 'error'
          st.qr = null
          st.errorCode = loginErrorCode(ev.code, ev.message)
          st.error = String(ev.message || '').slice(0, 300)
        } else if (ev.event === 'done' && !st.finalizing) {
          st.finalizing = true
          st.state = 'connecting_bridge'
          Promise.resolve(onDone ? onDone(ev) : '피클을 연결했습니다.')
            .then((msg) => {
              if (!isMine()) return
              st.done = true
              st.active = false
              st.state = 'done'
              st.qr = null
              st.msg = typeof msg === 'string' ? msg : '피클을 연결했습니다.'
            })
            .catch((e) => {
              if (!isMine()) return
              st.active = false
              st.state = 'error'
              st.qr = null
              st.errorCode = 'connect_failed'
              st.error = String(e?.message || e).slice(0, 300)
            })
        }
      }
    })

    child.on('error', (e) => {
      if (!isMine() || st.finalizing || st.done || st.state === 'error') return
      st.active = false
      st.state = 'error'
      st.qr = null
      st.errorCode = 'helper_unavailable'
      st.error = String(e.message || e).slice(0, 300)
    })

    child.on('close', (code) => {
      if (!isMine()) return
      st.proc = null
      if (st.finalizing || st.done || st.state === 'error') return
      st.active = false
      st.state = 'error'
      st.qr = null
      st.errorCode = 'unknown'
      st.error = (stderr.trim() || `패스키 도구가 종료되었습니다(code ${code})`).slice(0, 300)
    })
  })()

  return passkeyStatus()
}

// 터미널(aigit connect pickle)에서도 동일하게 QR을 찍어 로그인
export async function cliPasskeyLogin({ home = HOME, dir = DIR, timeoutSecs = 180 } = {}) {
  const sessionPath = path.join(home, 'pickle-session.json')
  console.log('피클 앱에서 「나의 피클 → 계정 보호 → 패스키 추가」를 먼저 완료하고, PC와 폰 블루투스를 켜 주세요.')
  const abort = new AbortController()
  const onSig = () => abort.abort()
  process.once('SIGINT', onSig)
  process.once('SIGTERM', onSig)
  let bin
  try {
    bin = await resolveHelper({
      home,
      dir,
      signal: abort.signal,
      onStatus: (s) => {
        if (s === 'downloading') console.log('패스키 도구를 내려받는 중…')
        else if (s === 'building') console.log('패스키 도구를 빌드하는 중…')
      },
    })
  } finally {
    process.off('SIGINT', onSig)
    process.off('SIGTERM', onSig)
  }
  return await new Promise((resolve, reject) => {
    const child = trackProc(spawn(bin, ['--out', sessionPath, '--watch-stdin', '--timeout-secs', String(timeoutSecs)], {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    }))
    const stop = () => killChild(child)
    process.once('SIGINT', stop)
    process.once('SIGTERM', stop)
    let buf = '', settled = false, errMsg = ''
    child.stderr?.on('data', (d) => { if (errMsg.length < 600) errMsg += d })
    child.stdout?.setEncoding('utf8')
    child.stdout?.on('data', (chunk) => {
      buf += chunk
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim()
        buf = buf.slice(nl + 1)
        if (!line) continue
        let ev
        try { ev = JSON.parse(line) } catch { continue }
        if (ev.event === 'qr' && ev.url) {
          console.log('\n폰(iPhone / Android) 카메라로 아래 QR을 스캔해 패스키로 승인해 주세요:\n')
          console.log(qrTerminal(ev.url) + '\n')
        } else if (ev.event === 'status') {
          if (ev.state === 'connected') console.log('폰 연결됨 · 피클 서버 챌린지 확인 중…')
          else if (ev.state === 'waiting_touch' || ev.state === 'signing') console.log('폰 화면에서 Face ID / 지문으로 승인해 주세요…')
          else if (ev.state === 'verifying') console.log('피클 로그인 확인 중…')
        } else if (ev.event === 'done') {
          settled = true
          console.log('로그인 됨: 다리 전용 세션을 저장했습니다(', sessionPath, ', 0600). 값은 출력하지 않습니다.')
          resolve(ev)
        } else if (ev.event === 'error') {
          settled = true
          const code = loginErrorCode(ev.code, ev.message)
          reject(Object.assign(new Error(code === 'app_proof_required' ? APP_PROOF_MSG : ev.message || '패스키 로그인에 실패했습니다'), { code }))
        }
      }
    })
    child.on('error', (e) => { if (!settled) { settled = true; reject(e) } })
    child.on('close', (code) => {
      process.off('SIGINT', stop)
      process.off('SIGTERM', stop)
      if (!settled) reject(new Error(errMsg.trim() || `패스키 도구가 종료되었습니다(code ${code})`))
    })
  })
}

process.on('exit', () => {
  for (const p of liveProcs) {
    try { p.kill('SIGKILL') } catch {}
  }
})
