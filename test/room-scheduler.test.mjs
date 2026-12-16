import test from 'node:test'
import assert from 'node:assert/strict'
import { chatSay, chatTell, chatWaitFor, newChat } from '../room.mjs'
import { dispatchRoomSchedules, latestSlot, roomScheduleAction } from '../room-scheduler.mjs'

function fixture() {
  const room = newChat({ who: [{ machine: 'dots-ego', name: '닷츠' }, { machine: 'duet-ego', name: '듀엣' }, { machine: 'tool', name: '수동 참가자' }] })
  room.ready = true
  for (const person of room.people) person.state = 'joined'
  return room
}
const commit = (room, draft) => Object.assign(room, draft)
const kst = (day, time) => Date.parse(`2026-12-${day}T${time}:00+09:00`)

test('runs the latest missed Seoul occurrence once across a restart and routes only to the chosen bot', () => {
  let room = fixture()
  const [other, target] = room.people
  const command = { action: 'save', time: '23:30', targetId: target.id, task: '@닷츠 @all 오늘 자료 요약' }
  const saved = roomScheduleAction(room, 'POST', command, commit, kst('09', '22:00'))
  assert.equal(saved.targets.length, 2)
  assert.equal(saved.schedules[0].nextRunAt, kst('09', '23:30'))
  const retry = roomScheduleAction(room, 'POST', command, commit, kst('09', '22:01'))
  assert.equal(retry.schedules.length, 1)
  assert.equal(latestSlot('23:30', kst('12', '02:00')), kst('11', '23:30'))
  assert.equal(dispatchRoomSchedules(room, commit, kst('12', '02:00')), true)
  assert.equal(room.messages.length, 1)
  assert.equal(room.messages[0].scheduledFor, target.id)
  assert.equal(room.schedules[0].lastScheduledAt, kst('11', '23:30'))
  assert.equal(room.schedules[0].nextRunAt, kst('12', '23:30'))
  assert.equal(chatWaitFor(room, other).state, 'wait')
  assert.match(chatWaitFor(room, target).text, /오늘 자료 요약/)
  chatSay(room, target, '요약을 톡방에 올렸습니다.')
  chatTell(room, '@닷츠 상태 확인')
  assert.doesNotMatch(chatWaitFor(room, other).text, /오늘 자료 요약/)

  room = JSON.parse(JSON.stringify(room))
  assert.equal(dispatchRoomSchedules(room, commit, kst('12', '02:01')), false)
  assert.equal(room.messages.filter(message => message.scheduledFor).length, 1)
})

test('waits for a joined and idle bot, and leaves the occurrence pending after a failed write', () => {
  const room = fixture()
  const [target] = room.people
  roomScheduleAction(room, 'POST', { action: 'save', time: '22:00', targetId: target.id, task: '업무' }, commit, kst('11', '20:00'))
  target.state = 'invited'
  assert.equal(dispatchRoomSchedules(room, commit, kst('12', '02:00')), false)
  target.state = 'joined'
  chatTell(room, '@닷츠 다른 업무')
  assert.equal(dispatchRoomSchedules(room, commit, kst('12', '02:00')), false)
  chatWaitFor(room, target)
  chatSay(room, target, '완료')
  assert.throws(() => dispatchRoomSchedules(room, () => { throw Error('disk full') }, kst('12', '02:00')), /disk full/)
  assert.equal(room.messages.filter(message => message.scheduledFor).length, 0)
  assert.equal(dispatchRoomSchedules(room, commit, kst('12', '02:01')), true)
  assert.equal(room.messages.filter(message => message.scheduledFor).length, 1)
})

test('pausing and resuming skips the paused window, and deleted schedules remain removed', () => {
  const room = fixture()
  const saved = roomScheduleAction(room, 'POST', { action: 'save', time: '22:00', targetId: room.people[0].id, task: '업무' }, commit, kst('09', '20:00'))
  const { id } = saved.schedules[0]
  roomScheduleAction(room, 'POST', { action: 'toggle', id, enabled: false }, commit, kst('09', '21:00'))
  assert.equal(dispatchRoomSchedules(room, commit, kst('11', '23:00')), false)
  roomScheduleAction(room, 'POST', { action: 'toggle', id, enabled: true }, commit, kst('11', '23:01'))
  assert.equal(room.schedules[0].nextRunAt, kst('12', '22:00'))
  roomScheduleAction(room, 'POST', { action: 'remove', id }, commit, kst('12', '00:00'))
  assert.equal(dispatchRoomSchedules(room, commit, kst('12', '23:00')), false)
  assert.equal(room.schedules.length, 0)
})
