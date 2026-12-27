import fs from 'node:fs'
import path from 'node:path'
import { PickleClient } from './vendor/openpickle/src/index.ts'

const WHY = {
  waiting_login: '피클 로그인이 필요합니다. 연결을 눌러 패스키로 로그인하면 자동으로 이어집니다.',
  connecting: '피클 연결을 확인하고 있습니다.',
  connected: null,
  reconnecting: '피클 연결이 끊겨 자동으로 다시 연결하고 있습니다.',
  auth_required: '피클 로그인이 만료되었습니다. 패스키로 다시 로그인해 주세요.',
  app_proof_required: '피클 서버가 공식 앱 로그인만 허용하고 있습니다. 아래 「웹 연결」로 피클을 초대해 주세요.',
  stopped: '피클 브리지가 멈췄습니다.',
}

export function pickleSessionAvailable(home) {
  try { const t = JSON.parse(fs.readFileSync(path.join(home, 'pickle-session.json'), 'utf8')).login_session_token; return typeof t === 'string' && !!t.trim() } catch { return false }
}

export function readPickleConnectionStatus(home) {
  const file = path.join(home, 'pickle-bridge-status.json')
  if (!fs.existsSync(file)) return null // compatibility with older bridges
  let st
  try { st = JSON.parse(fs.readFileSync(file, 'utf8')) } catch { st = {} }
  const fresh = Number.isFinite(st.updatedAt) && Date.now() - st.updatedAt >= 0 && Date.now() - st.updatedAt < 35000
  const running = fresh && st.state !== 'stopped'
  const state = !pickleSessionAvailable(home) ? 'waiting_login' : fresh && Object.hasOwn(WHY, st.state) ? st.state : 'stopped'
  const connected = running && state === 'connected' && st.connected === true
  return { connected, ready: connected, running, state, autoConnect: running,
    // 멈춘 브리지는 need를 비운다. 설정 화면이 「연결」을 보여 주고, 누르면 브리지를 다시 등록해 띄운다
    need: state === 'app_proof_required' ? 'app_proof' : ['waiting_login', 'auth_required'].includes(state) ? 'login' : null,
    why: WHY[state],
  }
}

// Only normal login-session refresh is used. Authentication rejection waits for a
// newly authorized session; it must never be worked around by retrying forever.
export class PickleConnection {
  constructor({ home, factory, readSession, now = Date.now, retryMs = 2000, healthMs = 20000, onState = () => {} }) {
    this.home = home
    this.now = now
    this.retryMs = retryMs
    this.healthMs = healthMs
    this.onState = onState
    this.readSession = readSession
    this.factory = factory || (loginSession => new PickleClient({ loginSession, fetch: (url, init) => {
      if (new URL(url).pathname === '/api/events') return fetch(url, init)
      const timeout = AbortSignal.timeout(30000)
      return fetch(url, { ...init, signal: init.signal ? AbortSignal.any([init.signal, timeout]) : timeout })
    } }))
    this.sessionPath = path.join(home, 'pickle-session.json')
    this.statusPath = path.join(home, 'pickle-bridge-status.json')
    this.generation = 0
    this.failures = 0
    this.nextProbe = 0
    this.status = { state: 'waiting_login', connected: false }
    this.client = new Proxy({}, { get: (_, method) => method === 'events'
      ? options => this.events(options)
      : (...args) => this.call(method, args) })
  }

  publish(state, errorCode = null) {
    const changed = this.status.state !== state
    this.status = {
      state, connected: state === 'connected', need: state === 'app_proof_required' ? 'app_proof'
        : ['waiting_login', 'auth_required'].includes(state) ? 'login' : null,
      errorCode, why: WHY[state], pid: process.pid, updatedAt: this.now(),
      lastConnectedAt: state === 'connected' ? this.now() : (this.status.lastConnectedAt || null),
      nextRetryAt: state === 'reconnecting' ? this.nextProbe : null,
    }
    fs.mkdirSync(this.home, { recursive: true, mode: 0o700 })
    const tmp = `${this.statusPath}.tmp.${process.pid}`
    try {
      fs.writeFileSync(tmp, JSON.stringify(this.status), { mode: 0o600 })
      fs.renameSync(tmp, this.statusPath)
    } finally { fs.rmSync(tmp, { force: true }) }
    if (changed) this.onState(this.status)
  }

  readToken() {
    if (this.readSession) return this.readSession()
    try {
      const token = JSON.parse(fs.readFileSync(this.sessionPath, 'utf8')).login_session_token
      return typeof token === 'string' && token.trim() ? token : null
    } catch { return null }
  }

  replace(token) {
    this.eventsAbort?.abort()
    this.eventsAbort = new AbortController()
    this.generation++
    this.token = token
    this.blocked = false
    this.failures = 0
    this.nextProbe = 0
    this.syncResult = null
    const generation = this.generation
    this.current = token ? this.factory({ token, onRotate: refresh => {
      if (generation !== this.generation || this.readToken() !== this.token) return
      const token = refresh.login_session_token
      if (typeof token !== 'string' || !token.trim()) throw new Error('피클 로그인 갱신 응답에 세션이 없습니다.')
      const tmp = `${this.sessionPath}.tmp.${process.pid}`
      try {
        fs.writeFileSync(tmp, JSON.stringify({ login_session_token: token }), { mode: 0o600 })
        fs.renameSync(tmp, this.sessionPath)
        this.token = token
      } finally { fs.rmSync(tmp, { force: true }) }
    } }) : null
    this.publish(token ? 'connecting' : 'waiting_login')
  }

  failure(error, generation = this.generation) {
    if (generation !== this.generation) return
    const detail = String(error?.detail || '')
    if (detail === 'app_proof_required' || error?.status === 401 || error?.status === 403
      || /session_not_found|unauthenticated/.test(detail)) {
      this.blocked = true
      this.eventsAbort?.abort()
      this.publish(detail === 'app_proof_required' ? 'app_proof_required' : 'auth_required', detail === 'app_proof_required' ? detail : 'login_required')
    } else if (!this.blocked && !(error?.status >= 400 && error?.status < 500 && error.status !== 429)) {
      this.eventsAbort?.abort()
      this.eventsAbort = new AbortController()
      // A stream and a health probe may fail together. Count the outage once.
      if (this.status.state !== 'reconnecting' || this.now() >= this.nextProbe) {
        this.nextProbe = this.now() + Math.min(this.retryMs * 2 ** Math.min(this.failures++, 5), 30000)
      }
      this.publish('reconnecting', 'network')
    }
  }

  tick() {
    if (this.probing) return this.probing
    this.probing = this.probe().finally(() => { this.probing = null })
    return this.probing
  }

  async probe() {
    const token = this.readToken()
    if (token !== this.token) this.replace(token)
    if (!this.current || this.blocked || this.now() < this.nextProbe) {
      this.publish(this.status.state, this.status.errorCode)
      return
    }
    const generation = this.generation
    try {
      const result = await this.current.sync()
      // A disconnect/login change during the request wins over a late response.
      if (generation !== this.generation) return
      if (this.readToken() !== this.token) {
        this.replace(this.readToken())
        return
      }
      if (this.blocked) return
      if (!(result.rooms || []).some(room => room.kind === 'character')) throw new Error('피클 방을 찾지 못했습니다.')
      this.syncResult = result
      this.failures = 0
      this.nextProbe = this.now() + this.healthMs
      this.publish('connected')
    } catch (error) { this.failure(error, generation) }
  }

  async call(method, args) {
    if (!this.current || !this.status.connected || this.blocked) throw new Error(WHY[this.status.state])
    const generation = this.generation
    try { return await this.current[method](...args) }
    catch (error) { this.failure(error, generation); throw error }
  }

  async *events(options = {}) {
    if (!this.current || !this.status.connected || this.blocked) return
    const generation = this.generation
    const signal = options.signal ? AbortSignal.any([options.signal, this.eventsAbort.signal]) : this.eventsAbort.signal
    try {
      for await (const event of this.current.events({ ...options, signal })) {
        if (generation !== this.generation || !this.status.connected) return
        yield event
      }
      this.failure(new Error('피클 이벤트 연결 종료'), generation)
    } catch (error) {
      if (!signal.aborted) this.failure(error, generation)
    }
  }

  stop() {
    this.generation++
    this.eventsAbort?.abort()
    this.current = null
    this.publish('stopped')
  }
}
