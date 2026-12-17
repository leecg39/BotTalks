// Grok Bot 데스크톱 앱 상태·에이전트 로스터·아바타 읽기(비-비밀 캐시 파일만 읽는다).
// - 읽는 파일: desktop-status.json, sand-client-persistence/*.roster.last-roster / *.selection.last-agent, roster-avatars/*
// - 비밀 파일(sand-secrets.json, Cookies, automation-webhook-keys 등)은 절대 읽지 않는다.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const B32 = 'abcdefghijklmnopqrstuvwxyz234567'
const SAFE_KEY = /^[A-Za-z0-9_.-]{1,80}$/

function decodeBase32(str) {
  let bits = 0, val = 0
  const out = []
  for (const ch of String(str || '').toLowerCase()) {
    const idx = B32.indexOf(ch)
    if (idx < 0) continue
    val = (val << 5) | idx
    bits += 5
    if (bits >= 8) {
      bits -= 8
      out.push((val >>> bits) & 0xff)
    }
  }
  return Buffer.from(out).toString('utf8')
}

export function grokBotDataDir() {
  if (process.env.GROK_BOT_DIR) return process.env.GROK_BOT_DIR
  if (process.platform === 'darwin') return path.join(os.homedir(), 'Library', 'Application Support', 'Grok Bot')
  if (process.platform === 'win32') return path.join(process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming'), 'Grok Bot')
  return path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'Grok Bot')
}

function pidAlive(pid) {
  const n = Number(pid)
  if (!Number.isInteger(n) || n <= 0) return false
  try { process.kill(n, 0); return true } catch (e) { return e?.code === 'EPERM' }
}

function readJsonSafe(file) {
  try { return JSON.parse(fs.readFileSync(file, 'utf8')) } catch { return null }
}

export function findGrokBotAvatar(avatarKey, dataDir = grokBotDataDir()) {
  if (!avatarKey || !SAFE_KEY.test(avatarKey)) return null
  const filePath = path.join(dataDir, 'roster-avatars', avatarKey)
  try {
    const st = fs.statSync(filePath)
    if (!st.isFile() || st.size <= 0 || st.size > 1500000) return null
    return { filePath, size: st.size, sig: `${avatarKey}:${st.size}:${Math.floor(st.mtimeMs / 1000)}` }
  } catch {
    return null
  }
}

export function readGrokBotInfo(dataDir = grokBotDataDir()) {
  const appBundle = process.platform === 'darwin' && !process.env.GROK_BOT_DIR && fs.existsSync('/Applications/Grok Bot.app')
  const hasDir = fs.existsSync(dataDir)
  const installed = appBundle || hasDir
  if (!installed) {
    return { installed: false, running: false, signedIn: false, appVersion: null, primary: null, agents: [], agentCount: 0 }
  }

  const st = readJsonSafe(path.join(dataDir, 'desktop-status.json')) || {}
  const running = pidAlive(st.pid)
  const signedIn = Boolean(st.signedIn)
  const appVersion = typeof st.appVersion === 'string' && st.appVersion.trim() ? st.appVersion.trim().slice(0, 32) : null

  const persistDir = path.join(dataDir, 'sand-client-persistence')
  const rosters = []
  const selections = new Map()
  try {
    for (const fn of fs.readdirSync(persistDir)) {
      if (!fn.endsWith('.blob')) continue
      const key = decodeBase32(fn.slice(0, -5))
      const fp = path.join(persistDir, fn)
      if (key.endsWith('.roster.last-roster')) {
        const account = key.slice(0, -'.roster.last-roster'.length)
        const mtime = fs.statSync(fp).mtimeMs
        rosters.push({ account, fp, mtime })
      } else if (key.endsWith('.selection.last-agent')) {
        const account = key.slice(0, -'.selection.last-agent'.length)
        const j = readJsonSafe(fp)
        const aid = j?.value?.agentId
        if (typeof aid === 'string' && aid.trim()) selections.set(account, aid.trim())
      }
    }
  } catch {}

  rosters.sort((a, b) => b.mtime - a.mtime)
  const latest = rosters[0]
  const agents = []
  let primary = null

  if (latest) {
    const j = readJsonSafe(latest.fp)
    const rows = Array.isArray(j?.value?.rows) ? j.value.rows : []
    for (const r of rows) {
      if (!r || typeof r !== 'object') continue
      if (r.isHiddenFromSidebar || r.isRemovedFromSidebar) continue
      const id = String(r.id || '').trim()
      const name = String(r.name || '').replace(/\s+/g, ' ').trim().slice(0, 60)
      if (!id || !name) continue
      const avKey = typeof r.avatarPhoto?.key === 'string' && SAFE_KEY.test(r.avatarPhoto.key) ? r.avatarPhoto.key : null
      const av = avKey ? findGrokBotAvatar(avKey, dataDir) : null
      agents.push({
        id,
        name,
        description: String(r.description || '').replace(/\s+/g, ' ').trim().slice(0, 140),
        avatarKey: av ? avKey : null,
        avatarSig: av ? av.sig : null,
      })
      if (agents.length >= 50) break
    }
    const selId = selections.get(latest.account)
    primary = agents.find((a) => a.id === selId) || agents[0] || null
  }

  return {
    installed,
    running,
    signedIn,
    appVersion,
    primary: primary ? { id: primary.id, name: primary.name, avatarKey: primary.avatarKey, avatarSig: primary.avatarSig } : null,
    agents,
    agentCount: agents.length,
  }
}
