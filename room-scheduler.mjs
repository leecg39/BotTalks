import { randomUUID } from 'node:crypto'
import { MAX, chatTell, isChat } from './room.mjs'

const MINUTE = 60_000
const DAY = 24 * 60 * MINUTE
const SEOUL_OFFSET = 9 * 60 * MINUTE
const TIME = /^(?:[01]\d|2[0-3]):[0-5]\d$/
const MAX_SCHEDULES = 20
const MAX_TASK = 4000

const slots = (room) => room.schedules ?? []
const fail = (message, c = 400) => Object.assign(new Error(message), { c })
const usable = (person) => person && person.machine !== 'tool' && ['joined', 'invited'].includes(person.state)
const ready = (person) => usable(person) && person.state === 'joined'
const runnable = (room) => isChat(room) && !room.archived && room.status !== 'done'
const busy = (room, id) => Boolean(room.active?.[id] || room.turn === id || room.queue.includes(id))

export function latestSlot(time, now) {
  const [hour, minute] = time.split(':').map(Number)
  const localMidnight = Math.floor((now + SEOUL_OFFSET) / DAY) * DAY - SEOUL_OFFSET
  const today = localMidnight + (hour * 60 + minute) * MINUTE
  return today <= now ? today : today - DAY
}

function snapshot(room, now) {
  return {
    timeZone: 'Asia/Seoul',
    editable: runnable(room),
    targets: room.people.filter(usable).map(({ id, name }) => ({ id, name })),
    schedules: slots(room).map(schedule => ({
      ...schedule,
      targetName: room.people.find(person => person.id === schedule.targetId)?.name ?? '',
      waiting: schedule.enabled && schedule.nextRunAt <= now && (
        !runnable(room) || !room.ready || !ready(room.people.find(person => person.id === schedule.targetId)) || busy(room, schedule.targetId)
      ),
    })),
  }
}

export function roomScheduleAction(room, method, body, commit, now = Date.now()) {
  if (!isChat(room)) throw fail('톡방에서만 업무를 예약할 수 있습니다.')
  if (method === 'GET') return snapshot(room, now)
  if (method !== 'POST') throw fail('없는 예약 동작입니다.', 404)
  if (!body || typeof body !== 'object') throw fail('예약 정보를 입력해 주세요.')
  const schedules = slots(room).slice()
  const id = body.id
  const index = schedules.findIndex(schedule => schedule.id === id)
  if (id != null && index < 0) throw fail('예약을 찾을 수 없습니다.', 404)
  const previous = schedules[index]

  if (body.action === 'remove') {
    if (!previous) throw fail('예약을 찾을 수 없습니다.', 404)
    schedules.splice(index, 1)
  } else if (body.action === 'toggle') {
    if (!previous || typeof body.enabled !== 'boolean') throw fail('예약 상태를 확인해 주세요.')
    if (body.enabled && (!runnable(room) || !usable(room.people.find(person => person.id === previous.targetId)))) {
      throw fail('톡방과 담당 봇이 연결된 상태에서 예약을 다시 켜 주세요.')
    }
    if (previous.enabled === body.enabled) return snapshot(room, now)
    schedules[index] = { ...previous, enabled: body.enabled, nextRunAt: body.enabled ? latestSlot(previous.time, now) + DAY : null }
  } else if (body.action === 'save') {
    if (!runnable(room)) throw fail('진행 중인 톡방에서 업무를 예약해 주세요.')
    const { time, targetId } = body
    const task = typeof body.task === 'string' ? body.task.trim() : ''
    if (typeof time !== 'string' || !TIME.test(time)) throw fail('실행 시간을 입력해 주세요.')
    if (!usable(room.people.find(person => person.id === targetId))) throw fail('이 톡방에서 실행할 수 있는 봇을 골라 주세요.')
    if (!task || task.length > MAX_TASK) throw fail(`업무 내용을 1~${MAX_TASK}자로 입력해 주세요.`)
    if (!previous && schedules.some(schedule => schedule.time === time && schedule.targetId === targetId && schedule.task === task)) {
      return snapshot(room, now)
    }
    if (!previous && schedules.length >= MAX_SCHEDULES) throw fail(`한 톡방에 예약을 ${MAX_SCHEDULES}개까지 만들 수 있습니다.`)
    if (previous?.time === time && previous.targetId === targetId && previous.task === task) return snapshot(room, now)
    const enabled = previous?.enabled ?? true
    const schedule = {
      ...previous, id: previous?.id ?? randomUUID(), time, targetId, task, enabled,
      nextRunAt: enabled ? latestSlot(time, now) + DAY : null,
    }
    if (previous) schedules[index] = schedule
    else schedules.push(schedule)
  } else {
    throw fail('없는 예약 동작입니다.', 404)
  }
  commit(room, { ...room, schedules })
  return snapshot(room, now)
}

export function dispatchRoomSchedules(room, commit, now = Date.now()) {
  if (!runnable(room) || !room.ready || !slots(room).length) return false
  let draft
  for (const [index, schedule] of slots(room).entries()) {
    if (!schedule.enabled || schedule.nextRunAt > now) continue
    const target = room.people.find(person => person.id === schedule.targetId)
    if (!ready(target) || busy(draft ?? room, target.id)) continue
    draft ??= {
      ...room, schedules: slots(room).slice(), messages: room.messages.slice(),
      active: room.active && { ...room.active }, queue: room.queue.slice(),
    }
    const scheduledAt = latestSlot(schedule.time, now)
    const instruction = `매일 예약 업무 · ${schedule.time} (한국 시간) · ${target.name.slice(0, 120)}\n\n${schedule.task}\n\n결과나 진행하지 못한 이유를 이 톡방에 남겨 주세요.`
    chatTell(draft, instruction.slice(0, MAX), null, target.id)
    draft.schedules[index] = {
      ...schedule, nextRunAt: scheduledAt + DAY, lastScheduledAt: scheduledAt, lastDispatchedAt: now,
    }
  }
  if (!draft) return false
  // One atomic room write saves both the instruction and its next occurrence before notifying a bot.
  commit(room, draft)
  return true
}
