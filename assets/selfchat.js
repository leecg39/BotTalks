// Owner-only notebook UI. BotTalks supplies navigation and the authenticated API.
function createSelfChat({ api, media, owner, $, E, language, enter }) {
  const formats = {
    blog: {
      ko: ['블로그', '제목\n\n도입: 독자가 공감할 상황이나 질문\n\n본문: 메모의 핵심과 실제 사례\n\n마무리: 독자가 해볼 일'],
      en: ['Blog', 'Headline\n\nOpening: a relatable situation or question\n\nBody: key idea and an example\n\nClose: an action for the reader'],
    },
    threads: {
      ko: ['스레드', '첫 문장: 멈춰 읽게 할 한 줄\n\n본문: 핵심 한 가지와 구체적인 경험\n\n마지막: 답글을 부르는 질문'],
      en: ['Threads', 'Hook: a first line worth stopping for\n\nBody: one idea with a specific example\n\nClose: a question worth replying to'],
    },
    instagram: {
      ko: ['인스타그램', '첫 장 또는 릴스 첫 컷: 한 줄 훅\n\n장면이나 슬라이드: 보여줄 포인트\n\n캡션: 핵심 메시지\n\n마무리: 저장·댓글·링크 등 하나의 행동'],
      en: ['Instagram', 'Cover or first shot: one-line hook\n\nShots or slides: what to show\n\nCaption: main message\n\nClose: one action to take'],
    },
  }
  const copy = {
    ko: {
      room: '나와의 채팅', subtitle: '나만 보는 메모', empty: '기억하고 싶은 내용을 적어 보세요.',
      write: '메모 입력', add: '저장', develop: '콘텐츠로 발전', drafts: '콘텐츠 초안',
      source: '원본 메모', writing: '초안', saved: '초안을 저장했어요.', copied: '복사했어요.',
      copyDraft: '초안 복사', copyPrompt: 'AI 요청문 복사', close: '닫기', loading: '메모를 불러오는 중…',
      waiting: '이 기기에 저장됨 · 동기화 대기', offline: '맥 연결 대기 중 · 새 메모는 이 기기에 저장돼요.',
      offlineQueued: count => '맥 연결 대기 중 · 대기 중인 메모 ' + count + '개가 연결되면 자동 전송돼요.',
      memoryError: '이 기기에도 맥에도 저장하지 못했어요. 입력한 메모는 입력창에 남겨뒀어요.',
      paste: '클립보드 복사를 완료하지 못했습니다.',
      prompt: name => name + '용 콘텐츠 초안을 써 줘. 원본 메모와 작업 중인 초안을 참고하고, 확인되지 않은 수치·사실·후기는 만들지 마. 편집할 수 있게 제목 또는 훅과 본문을 나눠 줘.',
      promptDraft: '작업 중인 초안',
    },
    en: {
      room: 'Chat with myself', subtitle: 'Private notes', empty: 'Write down something you want to remember.',
      write: 'Write a note', add: 'Save', develop: 'Develop content', drafts: 'Content draft',
      source: 'Original note', writing: 'Draft', saved: 'Draft saved.', copied: 'Copied.',
      copyDraft: 'Copy draft', copyPrompt: 'Copy AI prompt', close: 'Close', loading: 'Loading notes…',
      waiting: 'Saved to this device · Waiting to sync', offline: 'Waiting for the Mac. New notes are saved on this device.',
      offlineQueued: count => 'Waiting for the Mac · ' + count + (count === 1 ? ' queued note will sync automatically when reconnected.' : ' queued notes will sync automatically when reconnected.'),
      memoryError: 'Could not save to this device or the Mac. Your note is still in the input field.',
      paste: 'Could not copy to the clipboard.',
      prompt: name => 'Write a draft for ' + name + '. Use the original note and working draft. Do not invent facts, figures or testimonials. Separate the headline or hook from the body.',
      promptDraft: 'Working draft',
    },
  }
  const L = () => copy[language()] || window.botLocales?.messages[language()]?.notes || copy.en
  const localizedFormat = format => formats[format][language()]
    || window.botLocales?.messages[language()]?.formats[format] || formats[format].en
  const noteText = $('note-text')
  const log = $('note-log')
  const wrap = $('note-history')
  const noteStatus = $('note-status')
  const draftStatus = $('draft-status')
  const dialog = $('note-draft')
  const draftText = $('draft-text')
  const formatButtons = [...dialog.querySelectorAll('[data-format]')]
  let active = false
  let version = -1
  let notes = []
  let refreshInFlight = false
  let pendingForceRefresh = false
  const outbox = owner && typeof selfChatOutbox !== 'undefined' ? selfChatOutbox : null
  const verifiedKey = 'bottalks.notes.owner'
  const cacheKey = 'bottalks.notes.cache'
  let verified = false
  try { verified = Boolean(owner && localStorage.getItem(verifiedKey) === owner) } catch {}
  if (verified) {
    try {
      const cached = JSON.parse(localStorage.getItem(cacheKey) || 'null')
      if (cached && cached.owner === owner && Number.isInteger(cached.version) && cached.version >= -1 && Array.isArray(cached.notes)) {
        version = cached.version
        notes = cached.notes
      }
    } catch {}
  }
  $('self-row').hidden = !verified
  let pending = []
  let pendingNote
  let retryAt = 0
  let retryDelay = 2500
  let reachable
  let saveError = ''
  const links = owner && typeof createNoteLinkPreviews === 'function' ? createNoteLinkPreviews({ $, E, api, owner }) : null
  const composer = createNoteComposer({ $, E, language, media, links, report: message => { saveError = message; showStatus() } })
  let editor
  let savingDraft = false

  function render() {
    const stick = log.scrollHeight - log.scrollTop - log.clientHeight < 100
    const saved = new Set(notes.map(note => note.id))
    const historyNotes = [...notes, ...pending.filter(note => !saved.has(note.id))].sort((a, b) => a.at - b.at)
    links?.resetHistory()
    if (!historyNotes.length) {
      wrap.replaceChildren(E('p', 'notes-empty', version < 0 && reachable !== false ? L().loading : L().empty))
      return
    }
    const date = new Intl.DateTimeFormat(language(), { dateStyle: 'medium' })
    const time = new Intl.DateTimeFormat(language(), { hour: 'numeric', minute: '2-digit' })
    let lastDay
    const history = document.createDocumentFragment()
    for (const note of historyNotes) {
      const day = date.format(note.at)
      if (day !== lastDay) {
        const divider = E('div', 'day')
        divider.append(E('time', '', day))
        history.append(divider)
        lastDay = day
      }
      const row = E('article', 'memo-row')
      const bubble = E('div', 'me')
      const content = E('div', 'bb bubble')
      composer.addText(content, note.text)
      composer.attachPreviews(content, note)
      bubble.append(E('time', 'message-time', time.format(note.at)), content)
      row.append(bubble)
      if (saved.has(note.id)) {
        const name = L().develop
        const count = Object.keys(note.drafts).length
        const action = E('button', 'memo-action', count ? name + ' · ' + count : name)
        action.type = 'button'
        action.onclick = () => openDraft(note.id)
        row.append(action)
      } else {
        row.append(E('span', 'memo-pending', L().waiting))
      }
      history.append(row)
    }
    wrap.replaceChildren(history)
    if (stick) log.scrollTop = log.scrollHeight
  }

  function saveCache() {
    if (!owner) return
    try {
      localStorage.setItem(cacheKey, JSON.stringify({ owner, version, notes }))
    } catch {
      try {
        localStorage.setItem(cacheKey, JSON.stringify({ owner, version: -1, notes: notes.slice(-200) }))
      } catch {}
    }
  }

  function receive(response) {
    if (!response.notes || response.version <= version) return
    version = response.version
    notes = response.notes
    saveCache()
    if (active) render()
  }

  const request = (path, body) => api(path, body, { signal: AbortSignal.timeout(6000) })
  const push = owner && typeof createNotePushControl === 'function'
    ? createNotePushControl({ request, $, language }) : null

  const submit = note => selfChatMedia.submit(note, request)

  function showStatus() {
    const offlineText = pending.length ? L().offlineQueued(pending.length) : L().offline
    const message = saveError || (outbox && reachable === false ? offlineText : '')
    if (noteStatus.textContent !== message) noteStatus.textContent = message
  }

  function rememberOwner() {
    verified = true
    $('self-row').hidden = false
    if (owner) try { localStorage.setItem(verifiedKey, owner) } catch {}
  }

  async function loadPending() {
    if (!outbox) return
    const current = await outbox.list(owner)
    const changed = pending.length !== current.length || pending.some((note, index) => note.id !== current[index]?.id)
    pending = current
    if (changed && active) render()
    composer.releasePreviews(pending)
  }

  function scheduleBackgroundSync() {
    if (!outbox || !('serviceWorker' in navigator)) return
    navigator.serviceWorker.ready.then(registration => registration.sync?.register(outbox.syncTag)).catch(() => {})
  }

  async function refresh(force = false) {
    if (force) retryAt = 0
    if (refreshInFlight) {
      if (force) pendingForceRefresh = true
      return
    }
    if (Date.now() < retryAt) return
    refreshInFlight = true
    pendingForceRefresh = false
    try {
      if (!verified) {
        await request('self-chat?status=1')
        rememberOwner()
      }
      await loadPending().catch(() => {})
      if (pending.length) await outbox.flush(pending, submit, receive)
      if (active) receive(await request('self-chat?since=' + version))
      const reconnected = reachable === false
      reachable = true
      retryDelay = 2500
      if (reconnected && active) render()
    } catch (error) {
      const changed = reachable !== false
      reachable = false
      retryAt = Date.now() + retryDelay
      retryDelay = Math.min(retryDelay * 2, 15000)
      if (changed && active) render()
      if (error.status === 403 && owner) {
        verified = false
        try {
          localStorage.removeItem(verifiedKey)
          localStorage.removeItem(cacheKey)
        } catch {}
        if (!active) $('self-row').hidden = true
      }
    } finally {
      await loadPending().catch(() => {})
      refreshInFlight = false
      showStatus()
      if (pendingForceRefresh) {
        pendingForceRefresh = false
        refresh(true)
      }
    }
  }

  addEventListener('online', () => refresh(true))
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) refresh(true)
    else if (pending.length) scheduleBackgroundSync()
  })
  if (outbox) navigator.serviceWorker?.addEventListener('message', event => {
    if (event.data?.type === outbox.syncTag) refresh(true)
  })

  function visibility(show) {
    active = show
    $('self-row').classList.toggle('on', show)
    $('self-row').setAttribute('aria-pressed', String(show))
    log.hidden = $('note-form').hidden = !show
  }

  function open() {
    enter(L().room)
    visibility(true)
    render()
    log.scrollTop = log.scrollHeight
    if (outbox && matchMedia('(display-mode: standalone)').matches) navigator.storage?.persist?.().catch(() => {})
    loadPending().catch(() => {})
    refresh(true)
  }

  $('self-row').onclick = open
  $('note-form').onsubmit = async event => {
    event.preventDefault()
    const text = noteText.value.trim()
    const files = composer.files
    const button = $('note-save')
    if ((!text && !files.length) || button.disabled) return
    if (pendingNote?.text !== text || pendingNote?.files !== files) {
      const uuid = Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, '0')).join('')
      const id = uuid.replace(/^(........)(....)(....)(....)(............)$/, '$1-$2-$3-$4-$5')
      pendingNote = { id, text, at: Date.now(), files }
    }
    button.disabled = true
    saveError = ''
    try {
      let storedLocally = false
      if (outbox) {
        try {
          await outbox.enqueue(owner, pendingNote)
          storedLocally = true
        } catch {}
      }
      if (storedLocally) {
        scheduleBackgroundSync()
        await loadPending().catch(() => {})
        refresh(true)
      } else {
        receive(await submit(pendingNote))
      }
      pendingNote = null
      if (noteText.value.trim() === text) noteText.value = ''
      composer.clear(files)
      if (active) log.scrollTop = log.scrollHeight
    } catch (error) {
      saveError = outbox ? L().memoryError : error.message
    } finally {
      button.disabled = false
      showStatus()
    }
  }

  noteText.onkeydown = event => {
    if (event.key !== 'Enter' || event.shiftKey || event.isComposing || matchMedia('(pointer: coarse)').matches) return
    event.preventDefault()
    $('note-form').requestSubmit()
  }

  const template = format => localizedFormat(format)[1]
  const selectDraft = format => {
    editor.format = format
    if (!editor.working[format]) {
      const previous = editor.note.drafts[format]
      editor.working[format] = { text: previous?.text ?? template(format), revision: previous?.revision ?? 0 }
    }
    draftText.value = editor.working[format].text
    for (const button of formatButtons) button.setAttribute('aria-pressed', String(button.dataset.format === format))
    draftStatus.textContent = ''
  }

  function openDraft(id) {
    const note = notes.find(item => item.id === id)
    if (!note) return
    editor = { note, working: {} }
    $('draft-source').textContent = note.text
    selectDraft(Object.keys(note.drafts)[0] || 'blog')
    dialog.showModal()
  }

  draftText.oninput = () => {
    editor.working[editor.format].text = draftText.value
    draftStatus.textContent = ''
  }
  formatButtons.forEach(button => { button.onclick = () => selectDraft(button.dataset.format) })
  $('draft-close').onclick = () => dialog.close()
  $('draft-form').onsubmit = async event => {
    event.preventDefault()
    if (savingDraft) return
    const current = editor
    const { format } = current
    const entry = current.working[format]
    savingDraft = $('draft-save').disabled = true
    try {
      const result = await api('self-chat/drafts', { id: current.note.id, format, ...entry })
      receive(result)
      const saved = result.notes.find(note => note.id === current.note.id).drafts[format]
      entry.revision = saved.revision
      if (editor === current) {
        current.note = notes.find(note => note.id === current.note.id)
        if (dialog.open && current.format === format) draftStatus.textContent = L().saved
      }
    } catch (error) {
      if (editor === current && dialog.open) draftStatus.textContent = error.message
    } finally {
      savingDraft = $('draft-save').disabled = false
    }
  }

  async function copyText(value) {
    try {
      await navigator.clipboard.writeText(value)
      draftStatus.textContent = L().copied
    } catch {
      draftStatus.textContent = L().paste
    }
  }
  $('draft-copy').onclick = () => copyText(draftText.value)
  $('draft-prompt').onclick = () => copyText([
    L().prompt(localizedFormat(editor.format)[0]),
    L().source + '\n' + editor.note.text,
    L().promptDraft + '\n' + draftText.value,
  ].join('\n\n'))

  function labels() {
    const l = L()
    push?.render()
    composer.labels()
    $('self-title').textContent = l.room
    $('self-subtitle').textContent = l.subtitle
    noteText.placeholder = noteText.ariaLabel = l.write
    $('note-save').textContent = $('draft-save').textContent = l.add
    $('draft-title').textContent = l.drafts
    $('draft-label').textContent = l.writing
    $('draft-summary').textContent = l.source
    $('draft-close').title = $('draft-close').ariaLabel = l.close
    $('draft-copy').textContent = l.copyDraft
    $('draft-prompt').textContent = l.copyPrompt
    for (const button of formatButtons) button.textContent = localizedFormat(button.dataset.format)[0]
    if (active) {
      $('title').textContent = $('title').title = l.room
      render()
    }
    showStatus()
  }

  labels()
  return { labels, refresh, pushSection: push?.section, hide: () => visibility(false), get active() { return active } }
}
