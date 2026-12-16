// Lean Office 「에이전트 회의」 동기화 — 이 맥의 회의방을 오피스에 비추고, 오피스 화면에서 누른 동작을 받아 이 서버에서 실행한다.
// 오피스 연결 열쇠는 ~/.claude.json의 argo-office MCP 머리글을 부를 때마다 메모리에서만 쓴다(화면·파일·로그에 적지 않는다). 없으면 조용히 쉰다.
// 부하: 화면이 보고 있으면 2.5초, 아니면 10초마다 1회. 방이 바뀌면 4초 안에 올린다. 같은 연결이 분당 120회 제한이라 그 안에 머문다.
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

export const OPS = new Set(['create', 'tell', 'close', 'end', 'begin', 'resume', 'rename', 'archive', 'delete', 'reinvite', 'peers'])
const ROOM_MAX = 1_500_000, CALL_MAX = 3_000_000 // 바이트 — DB 방 한도 2,000,000B·Vercel 본문 4.5MB보다 낮게(한글은 한 글자 3바이트)
const bytes = (j) => Buffer.byteLength(j, 'utf8')

/** 오피스에 올리는 방 모양 — 참가자 열쇠(token)·주소(appId·bridge·sessionId)·내부 줄(queue·calls)은 빼고 화면에 필요한 것만. 너무 크면(바이트) 앞 글부터 덜어 낸다 */
export function snapshot(r) {
  const s = {
    id: r.id, title: r.title || null, topic: r.topic, goal: r.goal || '', status: r.status, round: r.round || 0, rounds: r.rounds || null, mod: r.mod || null, turn: r.turn || null,
    createdAt: r.createdAt, endedAt: r.endedAt || null, resumed: r.resumed || 0, archived: !!r.archived,
    people: r.people.map((p) => ({ id: p.id, name: p.name, machine: p.machine, state: p.state, error: p.error || null })),
    messages: r.messages.map((m) => ({ n: m.n, from: m.from, by: m.by || null, text: m.text, kind: m.kind, at: m.at })),
  }
  let j = JSON.stringify(s)
  while (bytes(j) > ROOM_MAX && s.messages.length > 1) { s.messages.splice(0, Math.ceil(s.messages.length / 10)); s.cut = (s.cut || 0) + 1; j = JSON.stringify(s) }
  return { s, j }
}

/** 이번에 올릴 방 — 지난번에 올린 글과 다른 것만, 한 번에 40개·약 3MB까지(나머지는 다음 번) */
export function changed(list, sent) {
  const out = []; let size = 0
  for (const r of list) {
    const { s, j } = snapshot(r)
    if (sent.get(r.id) === j) continue
    const b = bytes(j)
    if (out.length >= 40 || (out.length && size + b > CALL_MAX)) break
    out.push({ room: r.id, data: s, j }); size += b
  }
  return out
}

/** 세션 목록 — 오피스에는 고를 때 필요한 것(키·이름·상태)만. 키는 앱 세션 id(local_…) 또는 세션 id다 — 새 회의에서 고른 세션을 이 맥이 다시 찾는 데 쓴다(열쇠·원격 주소 bridge는 올리지 않는다) */
export const peerView = (list) => list.map((m) => ({ machine: m.id, label: m.label, error: m.error || null, sessions: m.sessions.map((x) => ({ key: x.appId || x.sessionId, name: x.name, status: x.status || null })).filter((x) => x.key) }))

/** 오피스 동작 하나 → 이 서버 요청 { path, body }. 모르는 동작·모양이 틀린 인자는 throw */
export function request(c) {
  const a = c.args && typeof c.args === 'object' ? c.args : {}
  if (!OPS.has(c.op)) throw new Error('모르는 동작')
  if (c.op === 'create') return { path: '/api/rooms', body: { topic: String(a.topic || ''), goal: String(a.goal || ''), who: (Array.isArray(a.who) ? a.who : []).slice(0, 10).map((w) => ({ machine: String(w?.machine || ''), key: String(w?.key || ''), mod: !!w?.mod })) } }
  if (!/^[0-9a-f]{8}$/.test(c.room || '')) throw new Error('방이 없습니다')
  const body = c.op === 'tell' || c.op === 'resume' ? { text: String(a.text || '') } : c.op === 'rename' ? { title: String(a.title || '') } : c.op === 'archive' ? { on: !!a.on } : c.op === 'reinvite' ? { pid: String(a.pid || '') } : {}
  return { path: `/api/rooms/${c.room}/${c.op}`, body }
}

function office(home) { // 부를 때마다 읽는다 — 열쇠가 바뀌어도 서버를 다시 켤 필요가 없다
  try { const m = JSON.parse(fs.readFileSync(path.join(home, '.claude.json'), 'utf8'))?.mcpServers?.['argo-office']; const auth = m?.headers?.Authorization ?? m?.headers?.authorization; return m?.url && auth ? { url: m.url, auth } : null } catch { return null }
}
async function callSync(args, { home, fetchImpl }) {
  const o = office(home); if (!o) return { off: true }
  const res = await fetchImpl(o.url, { method: 'POST', headers: { authorization: o.auth, 'content-type': 'application/json', accept: 'application/json, text/event-stream', 'user-agent': 'agenttalk-office-sync/1' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'office_meeting_sync', arguments: args } }), signal: AbortSignal.timeout(20000) })
  if (res.status === 429) return { wait: 60000 }
  const b = await res.json().catch(() => null), text = String(b?.result?.content?.[0]?.text ?? b?.error?.message ?? `HTTP ${res.status}`)
  if (!res.ok || !b?.result || b.result.isError) throw new Error(text.slice(0, 200))
  return { data: JSON.parse(text) }
}

/** 동기화를 시작한다. rooms(): 지금 방 목록, peers(): 세션 목록(느림), desk(): 소집 담당이 있나, exec(path, body): 이 서버에 주인으로 요청 → 결과 JSON(실패는 throw) */
export function startOfficeSync({ rooms, peers, desk, exec, cfg = {}, home = os.homedir(), fetchImpl = fetch, log = console.error, timers = { setTimeout, clearTimeout } }) {
  const machine = String(cfg.machine || os.hostname().split('.')[0]).slice(0, 40), label = String(cfg.label || machine).slice(0, 80)
  const sent = new Map(), acks = []
  let peersAt = 0, peersSent = null, peersNow = null, watch = false, timer = null, busy = false, stopped = false, fails = 0, offSaid = false, lastPush = 0, holdUntil = 0
  const schedule = (ms) => { if (stopped) return; timers.clearTimeout(timer); timer = timers.setTimeout(tick, ms) }
  const hold = (ms) => { holdUntil = Date.now() + ms; return ms } // 429·실패로 쉬는 동안은 방이 바뀌어도(nudge) 앞당기지 않는다
  async function refreshPeers(force) {
    if (!force && Date.now() - peersAt < (watch ? 60000 : 300000)) return
    peersAt = Date.now(); try { peersNow = JSON.stringify(peerView(await peers())) } catch (e) { log('에이전트 회의: 세션 목록 실패', e.message) }
  }
  async function tick() {
    if (busy || stopped) return; busy = true
    let next = watch ? 2500 : 10000, give = []
    try {
      await refreshPeers(false)
      const list = rooms(), push = changed(list, sent); give = acks.splice(0, 20)
      const p = peersNow !== peersSent ? peersNow : null
      const r = await callSync({ machine, label, peers: p ? JSON.parse(p) : null, desk: !!desk(), rooms: push.map(({ room, data }) => ({ room, data })), all: list.slice(0, 500).map((x) => x.id), acks: give }, { home, fetchImpl })
      if (r.off) { acks.unshift(...give); hold(60000); if (!offSaid) log('에이전트 회의: 이 맥에 오피스 연결(argo-office MCP)이 없어 동기화를 쉽니다'); offSaid = true; next = 60000 }
      else if (r.wait) { acks.unshift(...give); next = hold(r.wait) }
      else {
        offSaid = false; fails = 0; lastPush = Date.now(); holdUntil = 0
        for (const x of push) sent.set(x.room, x.j)
        if (p) peersSent = p
        for (const id of r.data.missing || []) sent.delete(id)
        for (const id of [...sent.keys()]) if (!list.some((x) => x.id === id)) sent.delete(id)
        watch = !!r.data.watch
        const cmds = Array.isArray(r.data.cmds) ? r.data.cmds : []
        for (const c of cmds) {
          try {
            if (c.op === 'peers') { await refreshPeers(true); acks.push({ id: c.id, ok: true }); continue }
            const q = request(c), out = await exec(q.path, q.body)
            acks.push({ id: c.id, ok: true, room: c.op === 'create' && /^[0-9a-f]{8}$/.test(out?.id || '') ? out.id : null })
            if (c.op === 'create') peersAt = 0 // 고른 세션 상태가 바뀌었을 수 있다
          } catch (e) { acks.push({ id: c.id, ok: false, error: String(e.message || e).slice(0, 300) }) }
        }
        if (cmds.length || push.length === 40 || (r.data.missing || []).length) next = 300 // 결과·남은 방을 바로 올린다
        else if (watch) next = 2500
      }
    } catch (e) { acks.unshift(...give); fails++; next = hold(Math.min(60000, 3000 * 2 ** Math.min(fails, 5))); if (fails === 1 || fails % 10 === 0) log('에이전트 회의 동기화 실패', e.message) }
    finally { busy = false }
    schedule(next)
  }
  schedule(1000)
  return {
    nudge() { if (!busy && !stopped && Date.now() >= holdUntil) { const gap = Date.now() - lastPush; schedule(gap > 4000 ? 200 : 4000 - gap) } }, // 방이 바뀌었을 때 — 4초에 한 번까지
    stop() { stopped = true; timers.clearTimeout(timer) },
    state: () => ({ machine, watch, fails, sent: sent.size }),
  }
}
