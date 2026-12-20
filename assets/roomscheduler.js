window.createRoomScheduler = function createRoomScheduler(api) {
  const byId = name => document.getElementById(`room-schedule-${name}`)
  const dialog = byId('dialog')
  const list = byId('list')
  const form = byId('form')
  const time = byId('time')
  const target = byId('target')
  const task = byId('task')
  const status = byId('status')
  const save = byId('save')
  const cancel = byId('cancel')
  const text = {
    ko: {
      title: '업무 예약', time: '매일 · 한국 시간', target: '담당 봇', task: '업무 내용', close: '닫기',
      add: '예약 추가', save: '변경 저장', cancel: '수정 취소', edit: '수정', pause: '일시정지', resume: '다시 켜기', remove: '삭제',
      loading: '예약을 불러오는 중…', saved: '예약을 저장했습니다.', pick: '봇을 선택하세요', noTargets: '톡방에 연결된 봇을 추가한 뒤 예약할 수 있습니다.',
      inactive: '이 톡방은 보관되었거나 닫혀 있습니다.', waiting: '담당 봇을 기다리는 중', paused: '일시정지됨', next: '다음 실행',
      last: '최근 전달', confirm: '이 예약을 삭제할까요?', noName: '연결이 끊긴 봇',
    },
    en: {
      title: 'Scheduled tasks', time: 'Daily · Seoul time', target: 'Assigned bot', task: 'Task', close: 'Close',
      add: 'Add schedule', save: 'Save changes', cancel: 'Cancel editing', edit: 'Edit', pause: 'Pause', resume: 'Resume', remove: 'Delete',
      loading: 'Loading schedules…', saved: 'Schedule saved.', pick: 'Select a bot', noTargets: 'Add a connected bot to this chat to schedule a task.',
      inactive: 'This chat is archived or closed.', waiting: 'Waiting for the assigned bot', paused: 'Paused', next: 'Next run',
      last: 'Last sent', confirm: 'Delete this schedule?', noName: 'Disconnected bot',
    },
  }
  let session
  let config
  let editing
  let pending = false
  let copy = text.ko

  const make = (tag, label, className) => {
    const element = document.createElement(tag)
    if (label) element.textContent = label
    if (className) element.className = className
    return element
  }
  function button(label, run, disabled = false) {
    const element = make('button', label, 'btn')
    element.type = 'button'
    element.disabled = pending || disabled
    element.onclick = run
    return element
  }
  function announce(message = '', error = false) {
    status.textContent = message
    status.classList.toggle('bad', error)
  }
  function refreshForm() {
    const editable = Boolean(config?.editable && config.targets.length)
    form.hidden = !editable
    save.textContent = editing ? copy.save : copy.add
    cancel.hidden = !editing
    for (const field of [time, target, task, save, cancel]) field.disabled = pending
  }
  function edit(schedule) {
    editing = schedule?.id
    time.value = schedule?.time ?? '23:00'
    task.value = schedule?.task ?? ''
    target.value = schedule?.targetId ?? (config?.targets.length === 1 ? config.targets[0].id : '')
    if (!target.value) target.selectedIndex = 0
    refreshForm()
  }
  function render() {
    list.hidden = !config.schedules.length
    const date = new Intl.DateTimeFormat(window.botLocales?.regions[session.lang] || session.lang, {
      timeZone: config.timeZone, month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
    })
    list.replaceChildren(...config.schedules.map(schedule => {
      const row = make('li', '', 'schedule-item')
      const next = schedule.enabled
        ? schedule.waiting ? copy.waiting : `${copy.next} ${date.format(schedule.nextRunAt)}`
        : copy.paused
      const details = schedule.lastDispatchedAt ? `${next} · ${copy.last} ${date.format(schedule.lastDispatchedAt)}` : next
      const actions = make('div', '', 'schedule-actions')
      const unavailable = !config.editable || !config.targets.some(item => item.id === schedule.targetId)
      actions.append(
        button(copy.edit, () => { edit(schedule); task.focus() }, !config.editable || !config.targets.length),
        button(schedule.enabled ? copy.pause : copy.resume, () => change({ action: 'toggle', id: schedule.id, enabled: !schedule.enabled }), !schedule.enabled && unavailable),
        button(copy.remove, () => { if (window.confirm(copy.confirm)) change({ action: 'remove', id: schedule.id }) }),
      )
      row.append(make('strong', `${schedule.time}  ·  ${schedule.targetName || copy.noName}`),
        make('p', schedule.task, 'schedule-task'), make('small', details), actions)
      return row
    }))
    refreshForm()
  }
  function setConfig(next) {
    config = next
    const previousTarget = target.value
    target.replaceChildren(new Option(copy.pick, ''), ...next.targets.map(item => new Option(item.name, item.id)))
    target.value = previousTarget
    render()
  }
  async function change(body) {
    const current = session
    if (!current || pending) return
    pending = true
    announce()
    render()
    try {
      const next = await api(current.route, body, { signal: AbortSignal.timeout(10000) })
      if (current !== session) return
      setConfig(next)
      if (body.action === 'save' || body.id === editing && body.action === 'remove') edit()
      announce(copy.saved)
    } catch (error) {
      if (current === session) announce(error.message, true)
    } finally {
      if (current === session) {
        pending = false
        render()
      }
    }
  }

  form.onsubmit = event => {
    event.preventDefault()
    const value = task.value.trim()
    if (value && target.value && time.value) change({ action: 'save', id: editing, time: time.value, targetId: target.value, task: value })
    else task.focus()
  }
  cancel.onclick = () => edit()
  byId('close').onclick = () => dialog.close()
  dialog.addEventListener('close', () => { if (!dialog.open) session = null })
  return {
    async open(roomId, roomName, lang) {
      if (dialog.open) return
      const current = { route: `rooms/${encodeURIComponent(roomId)}/schedules`, lang }
      session = current
      copy = text[lang] ?? window.botLocales?.messages[lang]?.schedule ?? text.en
      config = undefined
      pending = false
      byId('title').textContent = copy.title
      byId('context').textContent = roomName
      byId('time-label').textContent = copy.time
      byId('target-label').textContent = copy.target
      byId('task-label').textContent = copy.task
      byId('close').ariaLabel = copy.close
      cancel.textContent = copy.cancel
      list.hidden = true
      edit()
      announce(copy.loading)
      dialog.showModal()
      try {
        const next = await api(current.route, undefined, { signal: AbortSignal.timeout(10000) })
        if (current !== session) return
        setConfig(next)
        edit()
        announce(!next.editable ? copy.inactive : !next.targets.length ? copy.noTargets : '')
      } catch (error) {
        if (current === session) announce(error.message, true)
      }
    },
  }
}
