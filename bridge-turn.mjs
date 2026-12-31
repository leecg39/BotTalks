// 다리 프로그램이 함께 쓰는 「차례 하나 끝내기」: 답이 늦으면 작업 중이라고 알리고, 같은 일을 끝까지 기다렸다가 답을 올린다.
import crypto from 'node:crypto'
import { PORT } from './settings.mjs'

const MAX_OUT = 5800   // 방 글 한도(6000자)보다 짧게

async function post(seat, act, body) {
  const r = await fetch(`http://127.0.0.1:${PORT}/api/rooms/${seat.room}/${act}`, {
    method: 'POST',
    headers: { 'x-agenttalk': seat.token, 'content-type': 'application/json' },
    body: JSON.stringify({ ...body, req: crypto.randomUUID() }),
    signal: AbortSignal.timeout(35000),
  })
  const j = await r.json().catch(() => ({}))
  if (!r.ok) throw Object.assign(new Error(j.error || `HTTP ${r.status}`), { status: r.status })
}

// seat: {room, token}. job: 답 약속 {text, failed, src}. 글이 없으면 넘기고, failed이거나 약속이 깨지면 실패로 알린다.
export async function finishTurn(seat, { job, replyMs, progress, log }) {
  const end = job.then(
    (r) => {
      const text = String(r?.text || '').trim()
      return {
        ...(r?.failed ? { failed: true } : {}),
        ...(r?.src !== undefined ? { src: r.src } : {}),
        text: r?.failed && !text ? '답하지 못했습니다' : text,
      }
    },
    (e) => ({ failed: true, text: `답하지 못했습니다(${e?.message ?? String(e)})` }),
  ).then((r) => (r.text.length > MAX_OUT ? { ...r, text: r.text.slice(0, MAX_OUT) + '…' } : r))
  const deliver = async (act, r) => {
    await post(seat, act, r)
    log(act === 'aside' ? '늦은 답 올림' : '차례 처리', seat.room, !r.text ? '넘김' : r.failed ? `실패 ${r.text}` : `말함 ${r.text.length}자`)
  }
  const failed = (e) => log('올리기 실패', seat.room, e.message)

  let timer
  const slow = await Promise.race([end.then(() => false), new Promise((k) => { timer = setTimeout(k, replyMs, true) })])
  clearTimeout(timer)
  if (slow) {
    log('차례 처리', seat.room, '아직 작업 중')
    try { await post(seat, 'progress', { text: progress }) } catch (e) {
      if (e.status !== 404) failed(e)
      else {   // 작업 중 알림을 모르는 옛 서버와 회의 방: 차례를 돌려주고, 끝나면 답을 따로 올린다
        await post(seat, 'say', { text: `(${progress})` }).catch(failed)
        end.then((r) => r.text && deliver('aside', r)).catch(failed)
        return
      }
    }
  }
  const r = await end
  try { await deliver(r.text ? 'say' : 'pass', r) } catch (e) {
    if (!r.text || !e.message.startsWith('지금은 차례가 아닙니다')) return failed(e)
    await deliver('aside', r).catch(failed)
  }
}
