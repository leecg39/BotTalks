// 사용자별 설정(12-01 배포판): 저장소에는 예시(config.example.json)만 두고, 각 사용자의 설정은 ~/.agenttalk/config.json에 둔다.
// owner: 방 주인을 부르는 이름(에이전트에게 넘기는 규칙 문장에 들어감). machines: SSH로 닿는 다른 PC. office: Lean Office 연동(기본 끔)
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export const DIR = path.dirname(fileURLToPath(import.meta.url))
// A release archive carries the profile marker.
export const BOTTALKS_DISTRIBUTION = process.env.BOTTALKS_DISTRIBUTION === undefined
  ? fs.existsSync(path.join(DIR, '.bottalks-release')) : process.env.BOTTALKS_DISTRIBUTION === '1'
export const HOME = process.env.AGENTTALK_HOME || path.join(os.homedir(), BOTTALKS_DISTRIBUTION ? '.bottalks' : '.agenttalk')
export const PORT = Number(process.env.AGENTTALK_PORT || (BOTTALKS_DISTRIBUTION ? 49610 : 48610))
const DEFAULTS = {
  owner: '', machines: [], office: { enabled: false },
  servicePrefix: BOTTALKS_DISTRIBUTION ? 'com.bottalks.' : 'com.aigit.',
}
export function settings() {
  const read = (f) => { try { return JSON.parse(fs.readFileSync(f, 'utf8')) } catch { return null } }
  const s = read(path.join(HOME, 'config.json')) || read(path.join(DIR, 'config.json')) || {}
  return { ...DEFAULTS, ...s, machines: Array.isArray(s.machines) ? s.machines : [], office: s.office || DEFAULTS.office }
}
// 방 주인 이름: 설정에 없으면 언어에 맞는 일반 이름
export const ownerName = (lang = 'ko') => settings().owner || (lang === 'en' ? 'the room owner' : '방 주인')
