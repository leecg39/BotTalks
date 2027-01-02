// A development view lives only as long as its parent thread. No prompt or result is persisted here.
window.setupT3 = function setupT3({ api, E, button, history, form, region, source, answer, refresh }) {
  const tabs = E('div', 'cf-filters t3-tabs')
  const chat = button('', '', () => select(false))
  const dev = button('', '', () => select(true))
  const pane = E('section', 't3-pane')
  pane.hidden = true
  tabs.append(chat, dev)
  history.before(tabs, pane)
  const connection = E('div', 't3-scope')
  const message = E('small', 't3-note')
  message.setAttribute('role', 'status')
  message.tabIndex = -1
  const card = E('div', 't3-card')
  const picker = E('div', 't3-actions')
  const log = E('details', 't3-history')
  log.hidden = true
  const logTitle = E('summary')
  const logBody = E('div', 't3-history-body')
  log.append(logTitle, logBody)
  log.ontoggle = showHistory
  const preview = E('label', 't3-field')
  const summary = E('textarea')
  summary.rows = 5
  const summaryCount = E('small')
  const share = button('t3-primary', '', () => {
    if (summary.value.trim() && confirm(t().publish + '\n\n' + summary.value.trim())) {
      request('share', { text:summary.value.trim() })
    }
  })
  const promptLabel = E('label', 't3-field')
  const prompt = E('textarea')
  prompt.rows = 6
  const count = E('small')
  const launch = button('t3-primary', '', () => {
    if (session?.state.mode !== 'write' || session.state.link || launch.disabled) return
    if (confirm([t().start + '?', connection.title, prompt.value.trim()].join('\n\n'))) {
      request('launch', { prompt:prompt.value.trim() })
    }
  })
  const manual = E('div', 't3-actions')
  const copy = button('', '', async () => {
    const active = session
    try {
      await navigator.clipboard.writeText(prompt.value)
      if (session === active) message.textContent = t().copied
    } catch {
      if (session === active) { prompt.select(); message.textContent = t().manual }
    }
  })
  const home = external('https://app.t3.codes/')
  const draft = button('t3-text', '', () => {
    if (!draft.disabled && confirm(t().public)) {
      const url = new URL('https://app.t3.codes/new')
      url.searchParams.set('prompt', prompt.value.trim())
      window.open(url.href, '_blank', 'noopener,noreferrer')
    }
  })
  const actions = E('div', 't3-actions')
  const note = E('small', 't3-note')
  const disconnect = button('t3-text', '', () => { if (confirm(t().disconnectAll)) request('disconnect') })
  manual.append(copy, home, draft)
  const outbox = E('section', 't3-send')
  outbox.hidden = true
  const outboxTitle = E('b')
  outboxTitle.tabIndex = -1
  const receiver = E('small')
  const caution = E('small', 't3-caution')
  const answers = E('div', 't3-answers')
  const letterLabel = E('label', 't3-field')
  const letterField = E('textarea')
  letterField.rows = 8
  const letterCount = E('small')
  letterLabel.append(letterField, letterCount)
  const exact = E('div', 't3-exact')
  exact.tabIndex = 0
  const review = button('t3-primary', '', () => {
    const {letter} = session
    letter.text = exact.textContent = letterField.value.trim()
    letter.sentAt = answer(letter.n)?.sentAt
    step('check')
  })
  const dispatch = button('t3-primary', '', event => {
    // The second click of a double click on the button before is not a yes.
    if (event?.detail > 1) return
    const {n, text, sentAt} = session.letter
    request('send', {n, text, sentAt})
  })
  const back = button('', '', () => step(session.letter.step === 'check' ? 'edit' : 'pick'))
  const cancel = button('t3-text', '', () => {
    session.texts.clear()
    session.letter = null
    render()
    schedule()
    opener?.focus()
  })
  const outboxActions = E('div', 't3-actions')
  outboxActions.append(back, cancel)
  outbox.append(outboxTitle, receiver, caution, answers, letterLabel, exact, review, dispatch, outboxActions)
  pane.append(connection, message, card, actions, outbox, picker, log, preview, share, promptLabel, launch, manual, note, disconnect)
  const pollMs = 7000
  let session = null, timer, opener, listed
  const t = () => words[region().slice(0,2)] || words.en
  function external(href) {
    const a = E('a')
    a.href = href
    a.target = '_blank'
    a.rel = 'noopener noreferrer'
    return a
  }
  function select(open) {
    if (open === !pane.hidden) return
    pane.hidden = !open
    history.hidden = form.hidden = open
    dev.setAttribute('aria-pressed', String(open))
    chat.setAttribute('aria-pressed', String(!open))
    clearTimeout(timer)
    if (!open) return
    if (!session) {
      const {room, n, text} = source()
      session = { path:'rooms/' + encodeURIComponent(room) + '/t3/' + n, n, delay:pollMs, state:{mode:'offline'}, texts:new Map() }
      prompt.value = text || ''
      message.textContent = ''
      pane.scrollTop = 0
    }
    if (!session.busy) request('status')
  }
  function close() {
    select(false)
    session = null
    log.open = false
    showHistory()
    outbox.hidden = true
    listed = null
    prompt.value = summary.value = letterField.value = message.textContent = connection.textContent = exact.textContent = ''
    answers.replaceChildren()
    card.replaceChildren()
    actions.replaceChildren()
    picker.replaceChildren()
  }
  function schedule() {
    clearTimeout(timer)
    const link = session?.state.link
    if (pane.hidden || pane.inert || session?.busy || session?.letter || document.hidden || !navigator.onLine ||
        !link?.id || link.status !== 'running' || session.state.mode === 'offline') return
    timer = setTimeout(() => request('refresh'), session.delay)
  }
  document.addEventListener('visibilitychange', schedule)
  function reconnect() { render(); schedule() }
  window.addEventListener('online', reconnect)
  window.addEventListener('offline', reconnect)
  const canSend = ({mode, link}) => mode === 'write' && !!link?.id && link.status !== 'sendUnconfirmed'
  // An answer goes to T3 in three steps: pick, edit, check. Only the last one sends, and it sends
  // exactly the text that it shows.
  async function pickAnswer() {
    const s = session
    await request('status')
    if (session !== s || !canSend(s.state)) return
    s.letter = {thread:s.state.link.id}
    step('pick')
    render()
    schedule()
  }
  function step(name) {
    session.letter.step = name
    showOutbox()
    outboxTitle.focus()
  }
  async function request(action, args = {}, reason = '') {
    const s = session
    if (!s || s.busy || pane.hidden) return
    if (['refresh','share','unlink','send'].includes(action)) {
      if (!s.state.link?.id) return
      args.threadId = s.state.link.id
    }
    clearTimeout(timer)
    s.busy = true
    let refreshFailed = false, lost = false
    message.textContent = action === 'refresh' ? '' : t().waiting
    render()
    try {
      if (action === 'disconnect') {
        await api('t3/disconnect', {})
        if (session !== s) return
        s.state = {mode:'offline'}
        s.edited = false
        summary.value = ''
        action = 'status'
      }
      const data = action === 'connect'
        ? await api('t3/connect', {})
        : await api(s.path, { action, ...args })
      if (session !== s) return
      if (action === 'connect') {
        const url = new URL(data.url)
        if (url.hash || url.protocol !== 'http:' || url.hostname !== '127.0.0.1' || url.username || url.password ||
            url.pathname !== '/oauth/mcp/authorize') throw Error()
        s.authUrl = url.href
        const pick = {full:t().pickFull,write:t().pickWrite,read:t().pickRead}[data.access]
        message.textContent = [pick, t().after].filter(Boolean).join(' ')
        return
      }
      s.authUrl = null
      if (!['read','write','offline'].includes(data?.mode)) throw Error()
      const before = s.state.link
      if (before?.id !== data.link?.id) s.delay = pollMs
      refreshFailed = !!data.error
      s.state = data
      s.answers = data.answers || s.answers
      // Status is local-only and omits private summaries. Keep this tab's preview on return.
      if (before?.id !== data.link?.id || data.mode === 'offline' || data.link?.shared || data.link?.status !== 'done') {
        summary.value = ''
        s.edited = false
      }
      if (!s.edited && data.mode !== 'offline' && !data.link?.shared && data.link?.status === 'done' &&
          (action !== 'status' || data.link.summary) && !data.error) summary.value = data.link.summary || ''
      message.textContent = t()[data.code] || data.error || reason
      if (action === 'share' && data.link?.shared) refresh()
      if (action === 'send' && !data.error) {
        s.texts.delete(args.n)
        s.letter = null
        message.textContent = t().sent
        refresh()
      }
    } catch (err) {
      if (session !== s) return
      refreshFailed = true
      if (err.history) s.state.history = err.history
      // The legacy Node server has no development endpoint. Manual drafts still work.
      const missingEndpoint = action === 'status' && err.status === 404
      message.textContent = missingEndpoint ? '' : t()[err.code] || t().error
      lost = action === 'send'
      if (err.status === 401 || err.code === 't3_auth_required') {
        s.state = {...s.state, mode:'offline', canConnect:true}
      } else if (action === 'status' && err.code !== 't3_busy') {
        s.state = {...s.state, mode:'offline', canConnect:false}
      }
    } finally {
      if (session === s) {
        if (action === 'refresh') s.delay = refreshFailed ? Math.min(s.delay * 2, 60000) : pollMs
        s.busy = false
        render()
        schedule()
        // The result can be above the visible part of the tab.
        if (action === 'send') message.focus()
        if (lost) {
          // This tab does not know what happened. The server does.
          refresh()
          request('status', {}, message.textContent)
        }
      }
    }
  }
  function validate() {
    const n = [...prompt.value].length
    count.textContent = n + ' / 8000'
    copy.disabled = !prompt.value.trim()
    draft.disabled = copy.disabled || n > 8000
    launch.disabled = draft.disabled || session?.busy || !navigator.onLine
    const length = [...summary.value].length
    summaryCount.textContent = length + ' / 3000'
    share.disabled = !summary.value.trim() || length > 3000 || session?.busy || !navigator.onLine
    const size = [...letterField.value.trim()].length
    letterCount.textContent = size + ' / 8000'
    review.disabled = !size || size > 8000
    dispatch.disabled = session?.busy || !navigator.onLine
  }
  letterField.oninput = () => { session.texts.set(session.letter.n, letterField.value); validate() }
  function showOutbox() {
    if (!session) return
    const {state, busy, texts} = session
    const {letter} = session
    outbox.hidden = !letter
    if (!letter) return
    const w = t()
    const chosen = answer(letter.n)
    // Another tab has sent it since the owner looked.
    if (letter.step === 'check' && chosen?.sentAt !== letter.sentAt) letter.step = 'edit'
    const at = letter.step
    outboxTitle.textContent = outbox.ariaLabel = w[at]
    receiver.textContent = w.to + ' · ' + state.link.title
    caution.textContent = [at !== 'pick' && chosen?.sentAt && w.sentBefore, state.link.wide && w.wide].filter(Boolean).join(' ')
    caution.hidden = !caution.textContent
    answers.hidden = at !== 'pick'
    letterLabel.hidden = review.hidden = at !== 'edit'
    exact.hidden = dispatch.hidden = at !== 'check'
    letterField.ariaLabel = w.edit
    exact.ariaLabel = w.check
    review.textContent = w.next
    dispatch.textContent = chosen?.sentAt ? w.sendAgain : w.sendNow
    back.hidden = at === 'pick'
    back.textContent = at === 'check' ? w.change : w.pick
    cancel.textContent = w.cancel
    back.disabled = cancel.disabled = busy
    validate()
    // Keep the list when nothing in it changed, so that a new message does not take the focus.
    const rows = (session.answers || []).map(n => ({...answer(n), n})).filter(row => row.text)
    const key = JSON.stringify([region(), rows])
    if (key === listed) return
    listed = key
    answers.replaceChildren(...rows.reverse().map(row => {
      const choice = button('', '', () => {
        session.letter.n = row.n
        letterField.value = texts.get(row.n) ?? row.text
        step('edit')
      })
      choice.append(E('b','',row.author + ' · #' + row.n), E('span','',row.text.replace(/\s+/g,' ').slice(0,160)))
      if (row.sentAt) choice.append(E('small','',w.sent))
      return choice
    }))
    if (!rows.length) answers.append(E('small','',w.noAnswers))
  }
  prompt.oninput = validate
  summary.oninput = () => { if (session) session.edited = true; validate() }
  function showHistory() {
    const record = session?.state.history
    log.hidden = !Array.isArray(record?.events) || !Array.isArray(record?.alerts)
    logBody.replaceChildren()
    if (log.hidden) { logTitle.textContent = ''; return }
    const w = t()
    const active = record.alerts.some(a => !a.recovered)
    logTitle.textContent = active ? w.history + ' · ' + w.repeated : w.history
    logTitle.dataset.active = String(active)
    if (!log.open) return

    const describe = row => [
      row.action === 'launch' ? w.start : w[row.action],
      (w[row.outcome] || w.unknown) + (row.count > 1 ? ' ×' + row.count : ''),
    ].join(' · ')
    const advice = {network:w.checkServer, auth:w.checkLogin, invalid:w.checkVersion, rejected:w.checkAccess}
    for (const alert of record.alerts) {
      const item = E('div', 't3-eval')
      item.dataset.active = String(!alert.recovered)
      item.append(E('b','',alert.recovered ? w.recovered : w.repeated), E('div','',describe(alert)))
      if (!alert.recovered) item.append(E('small','',advice[alert.outcome] || w.checkTask))
      logBody.append(item)
    }
    if (!record.events.length) {
      logBody.append(E('small','',w.noHistory))
      return
    }
    const date = new Intl.DateTimeFormat(region(), {dateStyle:'short',timeStyle:'medium'})
    const seconds = new Intl.NumberFormat(region(), {maximumFractionDigits:1})
    const duration = ms => ms < 1000 ? ms + ' ms' : seconds.format(ms/1000) + ' s'
    const rows = E('ol')
    for (const event of record.events) {
      const row = E('li')
      const timing = [date.format(event.at), w.request + ' ' + duration(event.durationMs)]
      if (event.elapsedMs != null) timing.push(w.elapsed + ' ' + duration(event.elapsedMs))
      row.append(E('div','',describe(event)), E('small','',timing.join(' · ')))
      rows.append(row)
    }
    logBody.append(rows)
  }
  function render() {
    if (!session) return
    const {state, n, busy} = session
    const {mode, environment, project, link, threads} = state
    const w = t()
    if (!busy) showHistory()
    const uncertain = link?.status === 'starting'
    const online = mode !== 'offline'
    const short = project?.length > 16 ? project.slice(0,8) + '…' + project.slice(-4) : project
    connection.textContent = ['T3 Code', '#' + n, w[mode]].join(' · ')
    connection.title = [environment, project].filter(Boolean).join(' · ')
    if (environment) connection.append(E('small','',environment.replace('http://','') + ' · ' + short))
    card.hidden = !link
    card.replaceChildren()
    actions.replaceChildren()
    picker.replaceChildren()
    opener = null
    if (session.letter && !(canSend(state) && session.letter.thread === link.id)) session.letter = null
    if (link) {
      const status = E('span', 't3-state', w[link.status] || w.unknown)
      status.dataset.state = link.status
      card.append(status, E('b','',link.title))
      if (link.checkedAt) card.append(E('small','',w.checked + ' ' + new Date(link.checkedAt).toLocaleString(region())))
      if (link.id && link.url?.endsWith('/' + encodeURIComponent(link.id)) && /^https:\/\/app\.t3\.codes\/threads\/[\w-]+\/[\w%-]+$/.test(link.url)) {
        const a = external(link.url)
        a.textContent = w.open + ' ↗'
        card.append(a)
      }
      if (link.shared) card.append(E('small','',w.shared))
      const unconfirmed = link.status === 'sendUnconfirmed'
      if (unconfirmed) card.append(E('small','','#' + link.n + ' · ' + w.uncertain))
      if (!uncertain && link.id && online) {
        actions.append(button('',w.refresh,()=>request('refresh')))
        if (canSend(state) && !session.letter) {
          opener = button('',w.send,pickAnswer)
          actions.append(opener)
        }
        if (!unconfirmed) actions.append(button('',w.unlink,()=>{ if (confirm(w.remove)) request('unlink') }))
      }
      if (unconfirmed) actions.append(button('',w.clearOutgoing,()=>{
        if (confirm(w.verifySent)) request('clearOutgoing',{requestId:link.requestId})
      }))
    }
    if (state.canConnect && !online) {
      if (session.authUrl) {
        const login = external(session.authUrl)
        login.textContent = w.authorize + ' ↗'
        actions.append(login)
      } else actions.append(button('',w.connect,()=>request('connect')))
    }
    if (!online) actions.append(button('',w.retry,()=>request('status')))
    disconnect.hidden = !online
    disconnect.disabled = busy || !navigator.onLine
    if (online && (!link || uncertain)) {
      actions.append(button('',w.list,()=>request('list')))
      if (threads?.length) {
        const choices = E('select')
        choices.ariaLabel = w.list
        for (const row of threads) {
          const option = E('option','',row.title || row.id)
          option.value = row.id
          choices.append(option)
        }
        picker.append(choices,button('',w.link,()=>request('link',{threadId:choices.value})))
      } else if (threads) {
        picker.append(E('small','',w.empty))
        if (uncertain && link.requestId) picker.append(button('',w.clearPending,()=>{
          if (confirm(link.title + '\n' + w.verifyMissing)) request('clearPending',{requestId:link.requestId})
        }))
      }
    }
    for (const group of [actions, picker]) {
      group.hidden = !group.childElementCount
      for (const btn of group.querySelectorAll('button')) btn.disabled = busy || !navigator.onLine
    }
    share.hidden = preview.hidden = !(online && link?.id && !link.shared && link.status === 'done')
    summary.readOnly = busy
    launch.hidden = !!link || mode !== 'write'
    validate()
    showOutbox()
  }
  function labels(thread) {
    const w = t()
    chat.textContent = thread
    dev.textContent = pane.ariaLabel = w.tab
    chat.setAttribute('aria-pressed', String(pane.hidden))
    dev.setAttribute('aria-pressed', String(!pane.hidden))
    promptLabel.replaceChildren(w.prompt, prompt, count)
    preview.replaceChildren(w.preview, summary, summaryCount)
    summary.placeholder = w.emptyPreview
    share.textContent = w.share
    launch.textContent = w.start
    copy.textContent = w.copy
    home.textContent = w.open + ' ↗'
    draft.textContent = w.draft + ' ↗'
    note.textContent = w.notice
    disconnect.textContent = w.disconnect
    render()
  }
  const words = {ko:{}, en:{}, zh:{}, es:{}, pl:{}, vi:{}, ja:{}}

  function dictionary(key, ...translations) {
    Object.values(words).forEach((lang,i) => { lang[key] = translations[i] })
  }
  dictionary('tab', '개발', 'Develop', '开发', 'Desarrollo', 'Praca', 'Phát triển', '開発')
  dictionary('prompt', '작업 초안', 'Task draft', '任务草稿', 'Borrador', 'Szkic zadania', 'Bản nháp', 'タスクの下書き')
  dictionary('copy', '복사', 'Copy', '复制', 'Copiar', 'Kopiuj', 'Sao chép', 'コピー')
  dictionary('copied', '복사했어요.', 'Copied.', '已复制。', 'Copiado.', 'Skopiowano.', 'Đã sao chép.', 'コピーしました。')
  dictionary('manual', '선택한 글을 복사하세요.', 'Copy the selection.', '请复制所选内容。', 'Copia la selección.', 'Skopiuj zaznaczenie.', 'Sao chép phần đã chọn.', '選択箇所をコピーしてください。')
  dictionary('open', 'T3에서 열기', 'Open T3', '打开 T3', 'Abrir T3', 'Otwórz T3', 'Mở T3', 'T3 を開く')
  dictionary('draft', '공개용 초안 열기', 'Open public draft', '打开公开草稿', 'Abrir borrador público', 'Otwórz publiczny szkic', 'Mở bản nháp công khai', '公開用の下書きを開く')
  dictionary('public', '초안이 T3 주소에 포함되어 방문 기록에 남을 수 있어요. 공개 가능한 내용만 여세요. 계속할까요?', 'The T3 URL will include your draft and may remain in browser history. Continue only with public text.', '草稿会出现在 T3 网址中，可能保留在浏览记录里。请仅使用公开内容。继续吗？', 'El borrador quedará en la URL de T3 y puede guardarse en el historial. Continúa solo con texto público.', 'Treść będzie w adresie T3 i może zostać w historii przeglądarki. Kontynuuj tylko z publicznym tekstem.', 'Bản nháp sẽ có trong URL T3 và có thể lưu vào lịch sử. Chỉ tiếp tục với nội dung công khai.', '下書きが T3 の URL に入り、閲覧履歴に残ることがあります。公開できる内容で続行しますか？')
  dictionary('notice', '비공개 내용은 복사한 뒤 T3에 직접 붙여 넣으세요.', 'For private text, copy and paste into T3.', '私密内容请复制后粘贴到 T3。', 'Copia y pega el texto privado en T3.', 'Prywatny tekst skopiuj i wklej w T3.', 'Hãy sao chép và dán nội dung riêng tư vào T3.', '非公開の内容はコピーして T3 に貼り付けてください。')
  dictionary('offline', '수동 연결', 'Manual', '手动', 'Manual', 'Ręcznie', 'Thủ công', '手動')
  dictionary('read', '읽기 전용', 'Read only', '只读', 'Solo lectura', 'Tylko odczyt', 'Chỉ đọc', '読み取り専用')
  dictionary('write', '승인형 실행', 'Supervised', '需批准', 'Supervisado', 'Z zatwierdzeniem', 'Cần duyệt', '承認が必要')
  dictionary('list', '기존 작업 찾기', 'Find a thread', '查找任务', 'Buscar tarea', 'Znajdź wątek', 'Tìm tác vụ', 'タスクを探す')
  dictionary('empty', '작업이 없어요.', 'No threads.', '暂无任务。', 'Sin tareas.', 'Brak wątków.', 'Chưa có tác vụ.', 'タスクがありません。')
  dictionary('link', '연결', 'Link', '关联', 'Vincular', 'Powiąż', 'Liên kết', '紐付け')
  dictionary('connect', 'T3 연결', 'Connect T3', '连接 T3', 'Conectar T3', 'Połącz z T3', 'Kết nối T3', 'T3 に接続')
  dictionary('authorize', 'T3에서 인증', 'Sign in to T3', '登录 T3', 'Entrar en T3', 'Zaloguj się do T3', 'Đăng nhập T3', 'T3 にログイン')
  dictionary('after', '같은 컴퓨터에서 T3 인증 후 이곳에서 연결 확인을 누르세요.', 'Sign in on this computer, then check the connection here.', '在本机登录，再回到此处检查连接。', 'Entra en este equipo y revisa la conexión aquí.', 'Zaloguj się na tym komputerze i sprawdź połączenie tutaj.', 'Đăng nhập trên máy này rồi kiểm tra kết nối ở đây.', 'この端末で認証後、ここで接続を確認してください。')
  // The quoted names are the ones T3 itself shows in each language. T3 has no Vietnamese.
  dictionary('pickWrite', 'T3 화면의 「허용할 작업」에서 「감독」(Supervised)을 고르세요. 다른 권한으로는 연결되지 않아요.', 'On the T3 page, under “What it may do”, choose “Supervised”. Other levels do not connect.', '请在 T3 页面的“允许它做什么”中选择“需审批”（Supervised）。其他权限无法连接。', 'En la página de T3, en «Lo que puede hacer», elige «Supervisado» (Supervised). Con otros niveles no se conecta.', 'Na stronie T3 w sekcji „Co może robić” wybierz „Nadzorowany” (Supervised). Inne poziomy nie zadziałają.', 'Trên trang T3, ở mục “What it may do”, hãy chọn “Supervised”. Các mức khác sẽ không kết nối được.', 'T3 の画面の「許可する操作」で「要承認」（Supervised）を選んでください。ほかの権限では接続できません。')
  dictionary('pickFull', 'T3 화면의 「허용할 작업」에서 「감독」(Supervised)이나 「전체 액세스」(Full access)를 고르세요. 「읽기 전용」으로는 연결되지 않아요.', 'On the T3 page, under “What it may do”, choose “Supervised” or “Full access”. “Read only” does not connect.', '请在 T3 页面的“允许它做什么”中选择“需审批”（Supervised）或“完全访问”（Full access）。选择“只读”无法连接。', 'En la página de T3, en «Lo que puede hacer», elige «Supervisado» (Supervised) o «Acceso completo» (Full access). Con «Solo lectura» no se conecta.', 'Na stronie T3 w sekcji „Co może robić” wybierz „Nadzorowany” (Supervised) lub „Pełny dostęp” (Full access). „Tylko odczyt” nie zadziała.', 'Trên trang T3, ở mục “What it may do”, hãy chọn “Supervised” hoặc “Full access”. Mức “Read only” sẽ không kết nối được.', 'T3 の画面の「許可する操作」で「要承認」（Supervised）か「フルアクセス」（Full access）を選んでください。「読み取り専用」では接続できません。')
  dictionary('pickRead', 'T3 화면의 「허용할 작업」에서 「읽기 전용」(Read only)을 고르세요. 다른 권한으로는 연결되지 않아요.', 'On the T3 page, under “What it may do”, choose “Read only”. Other levels do not connect.', '请在 T3 页面的“允许它做什么”中选择“只读”（Read only）。其他权限无法连接。', 'En la página de T3, en «Lo que puede hacer», elige «Solo lectura» (Read only). Con otros niveles no se conecta.', 'Na stronie T3 w sekcji „Co może robić” wybierz „Tylko odczyt” (Read only). Inne poziomy nie zadziałają.', 'Trên trang T3, ở mục “What it may do”, hãy chọn “Read only”. Các mức khác sẽ không kết nối được.', 'T3 の画面の「許可する操作」で「読み取り専用」（Read only）を選んでください。ほかの権限では接続できません。')
  dictionary('disconnect', 'T3 계정 연결 끊기', 'Disconnect T3 account', '断开 T3 账号', 'Desconectar cuenta T3', 'Odłącz konto T3', 'Ngắt kết nối tài khoản T3', 'T3 接続を解除')
  dictionary('disconnectAll', '봇톡스 전체에서 T3 연결을 끊을까요? 작업은 T3에서 계속됩니다.', 'Disconnect T3 for all rooms? Tasks will continue in T3.', '断开所有房间与 T3 的连接吗？任务将继续。', '¿Desconectar T3 de todas las salas? Las tareas continuarán.', 'Odłączyć T3 we wszystkich pokojach? Zadania będą kontynuowane.', 'Ngắt kết nối T3 ở mọi phòng? Tác vụ vẫn tiếp tục.', 'すべてのルームで T3 の接続を解除しますか？作業は続きます。')
  dictionary('retry', '연결 확인', 'Check connection', '检查连接', 'Ver conexión', 'Sprawdź połączenie', 'Kiểm tra kết nối', '接続を確認')
  dictionary('start', '새 작업 시작', 'Start task', '开始新任务', 'Iniciar tarea', 'Rozpocznij zadanie', 'Bắt đầu tác vụ', 'タスクを開始')
  dictionary('running', '진행 중', 'Running', '进行中', 'En curso', 'W toku', 'Đang chạy', '実行中')
  dictionary('done', '완료', 'Done', '完成', 'Completado', 'Gotowe', 'Hoàn tất', '完了')
  dictionary('failed', '실패', 'Failed', '失败', 'Falló', 'Niepowodzenie', 'Thất bại', '失敗')
  dictionary('needs_input', 'T3에서 확인 필요', 'Input needed in T3', '请在 T3 中确认', 'Revisar en T3', 'Sprawdź w T3', 'Kiểm tra trên T3', 'T3 で確認してください')
  dictionary('clearPending', '대기 기록 해제', 'Clear pending request', '清除待处理请求', 'Quitar solicitud pendiente', 'Wyczyść oczekujące żądanie', 'Xóa yêu cầu chờ', '保留を解除')
  dictionary('verifyMissing', 'T3에서 작업이 시작되지 않았는지 직접 확인하셨나요? 해제 후 새 작업을 시작하면 중복될 수 있습니다.', 'Have you checked in T3 that this did not start? A new launch could duplicate it.', '请先在 T3 确认任务尚未启动，否则可能重复。', '¿Confirmaste en T3 que no empezó? Iniciar otra tarea podría duplicarla.', 'Czy sprawdzono w T3, że zadanie nie ruszyło? Kolejne może je powielić.', 'Bạn đã kiểm tra trong T3 chưa? Tác vụ mới có thể bị trùng.', 'T3 で開始していないことを確認しましたか？ 再実行すると重複する場合があります。')
  dictionary('starting', '시작 여부 확인 필요', 'Check if started', '请确认是否已启动', 'Verifica si se inició', 'Sprawdź uruchomienie', 'Kiểm tra khởi động', '開始状況を確認')
  dictionary('history', '작업 이력', 'Task history', '任务记录', 'Historial de tareas', 'Historia zadań', 'Lịch sử tác vụ', '作業履歴')
  dictionary('noHistory', '이 글에 기록된 작업이 없어요.', 'No activity for this message yet.', '这条消息还没有任务记录。', 'Este mensaje aún no tiene actividad.', 'Ta wiadomość nie ma jeszcze historii.', 'Tin nhắn này chưa có hoạt động.', 'この投稿にはまだ履歴がありません。')
  dictionary('repeated', '반복 실패', 'Repeated failures', '重复失败', 'Fallos repetidos', 'Powtarzające się błędy', 'Lỗi lặp lại', '繰り返し失敗')
  dictionary('recovered', '복구됨', 'Recovered', '已恢复', 'Recuperado', 'Przywrócono', 'Đã khôi phục', '復旧済み')
  dictionary('request', '응답', 'Request', '请求', 'Solicitud', 'Żądanie', 'Yêu cầu', 'リクエスト')
  dictionary('elapsed', '경과', 'Elapsed', '已用时间', 'Tiempo transcurrido', 'Upłynęło', 'Đã qua', '経過')
  dictionary('ok', '성공', 'Success', '成功', 'Correcto', 'Sukces', 'Thành công', '成功')
  dictionary('network', '통신 오류', 'Network error', '网络错误', 'Error de red', 'Błąd sieci', 'Lỗi mạng', '通信エラー')
  dictionary('auth', '인증 오류', 'Authentication error', '认证错误', 'Error de autenticación', 'Błąd logowania', 'Lỗi xác thực', '認証エラー')
  dictionary('invalid', '형식 오류', 'Invalid data', '格式错误', 'Datos no válidos', 'Nieprawidłowe dane', 'Dữ liệu không hợp lệ', '形式エラー')
  dictionary('rejected', '요청 거절', 'Request denied', '请求被拒绝', 'Solicitud denegada', 'Odrzucono żądanie', 'Yêu cầu bị từ chối', 'リクエスト拒否')
  dictionary('checkServer', 'T3 서버가 실행 중인지 확인하세요.', 'Check that the T3 server is running.', '请检查 T3 服务器是否在运行。', 'Comprueba si el servidor T3 está activo.', 'Sprawdź, czy serwer T3 działa.', 'Kiểm tra xem máy chủ T3 có đang chạy không.', 'T3 サーバーが起動しているか確認してください。')
  dictionary('checkLogin', 'T3 인증을 다시 진행하세요.', 'Sign in to T3 again.', '请重新登录 T3。', 'Vuelve a iniciar sesión en T3.', 'Zaloguj się ponownie do T3.', 'Đăng nhập lại vào T3.', 'T3 に再度ログインしてください。')
  dictionary('checkVersion', 'T3 버전과 요청 형식을 확인하세요.', 'Check the T3 version and request format.', '请检查 T3 版本及请求格式。', 'Revisa la versión de T3 y el formato de la solicitud.', 'Sprawdź wersję T3 i format żądania.', 'Kiểm tra phiên bản T3 và định dạng yêu cầu.', 'T3 のバージョンとリクエスト形式を確認してください。')
  dictionary('checkAccess', '프로젝트와 접근 권한을 확인하세요.', 'Check the project and access permissions.', '请检查项目和访问权限。', 'Revisa el proyecto y los permisos.', 'Sprawdź projekt i uprawnienia.', 'Kiểm tra dự án và quyền truy cập.', 'プロジェクトと権限を確認してください。')
  dictionary('checkTask', 'T3에서 해당 작업의 실행 기록을 확인하세요.', 'Check the run history in T3.', '请在 T3 中检查运行记录。', 'Revisa el historial de ejecución en T3.', 'Sprawdź historię uruchomień w T3.', 'Kiểm tra lịch sử chạy trong T3.', 'T3 で実行履歴を確認してください。')
  dictionary('unknown', '상태 미확인', 'Unknown', '未知', 'Sin confirmar', 'Brak danych', 'Chưa rõ', '状態不明')
  dictionary('refresh', '새로고침', 'Refresh', '刷新', 'Actualizar', 'Odśwież', 'Làm mới', '更新')
  dictionary('checked', '마지막 확인', 'Last checked', '上次检查', 'Última consulta', 'Sprawdzono', 'Kiểm tra lần cuối', '最終確認')
  dictionary('unlink', '연결 해제', 'Unlink', '取消关联', 'Desvincular', 'Odłącz', 'Bỏ liên kết', '紐付け解除')
  dictionary('remove', '이 글에서 연결만 해제할까요? T3 작업은 계속됩니다.', 'Unlink from this message? Work in T3 will continue.', '取消关联吗？T3 中的任务将继续运行。', '¿Desvincular? La tarea seguirá en T3.', 'Odłączyć? Zadanie w T3 będzie kontynuowane.', 'Bỏ liên kết? Tác vụ trong T3 vẫn tiếp tục.', '紐付けを解除しますか？T3 の作業は続きます。')
  dictionary('share', '방에 공유', 'Share to room', '分享到聊天室', 'Compartir en sala', 'Udostępnij w pokoju', 'Chia sẻ vào phòng', 'ルームに共有')
  dictionary('emptyPreview', '새로고침으로 결과를 불러오거나 직접 요약하세요.', 'Refresh to load the result or write a summary.', '刷新以加载结果，或手动编写摘要。', 'Actualiza para ver el resultado o escribe un resumen.', 'Odśwież wynik lub napisz podsumowanie.', 'Làm mới kết quả hoặc tự viết tóm tắt.', '更新して結果を取得するか、要約を入力してください。')
  dictionary('preview', '공유 전 요약 편집', 'Edit before sharing', '分享前编辑摘要', 'Editar resumen', 'Edytuj podsumowanie', 'Sửa tóm tắt', '共有前に要約を編集')
  dictionary('publish', '이 내용을 방의 모든 참가자에게 공유할까요?', 'Share this with everyone in this room?', '要分享给所有成员吗？', '¿Compartir con toda la sala?', 'Udostępnić wszystkim w pokoju?', 'Chia sẻ với mọi người trong phòng?', 'ルーム全員に共有しますか？')
  dictionary('shared', '방에 공유됨', 'Shared', '已分享', 'Compartido', 'Udostępniono', 'Đã chia sẻ', '共有済み')
  dictionary('waiting', '처리 중…', 'Working…', '处理中…', 'Procesando…', 'Przetwarzanie…', 'Đang xử lý…', '処理中…')
  dictionary('error', '연결 상태와 작업을 다시 확인하세요.', 'Check the connection and task.', '请检查连接和任务。', 'Revisa la conexión y la tarea.', 'Sprawdź połączenie i zadanie.', 'Kiểm tra kết nối và tác vụ.', '接続とタスクを確認してください。')
  dictionary('send', '방의 답 보내기', 'Send an answer', '发送聊天室回答', 'Enviar una respuesta', 'Wyślij odpowiedź', 'Gửi câu trả lời', 'ルームの回答を送る')
  dictionary('noAnswers', '이 글에는 아직 보낼 답이 없어요.', 'There is no answer to this message yet.', '这条消息还没有可发送的回答。', 'Este mensaje aún no tiene respuestas.', 'Ta wiadomość nie ma jeszcze odpowiedzi.', 'Tin nhắn này chưa có câu trả lời.', 'この投稿にはまだ回答がありません。')
  dictionary('pick', '보낼 답 고르기', 'Choose an answer', '选择要发送的回答', 'Elige una respuesta', 'Wybierz odpowiedź', 'Chọn câu trả lời', '送る回答を選ぶ')
  dictionary('edit', '보내기 전에 고치기', 'Edit before sending', '发送前编辑', 'Edita antes de enviar', 'Edytuj przed wysłaniem', 'Sửa trước khi gửi', '送る前に編集')
  dictionary('check', '이 내용을 T3로 보낼까요?', 'Send this to T3?', '要将此内容发送到 T3 吗？', '¿Enviar esto a T3?', 'Wysłać to do T3?', 'Gửi nội dung này tới T3?', 'この内容を T3 に送りますか？')
  dictionary('to', '받는 작업', 'Task', '接收任务', 'Tarea', 'Zadanie', 'Tác vụ nhận', '送信先')
  dictionary('next', '보낼 내용 확인', 'Review', '检查内容', 'Revisar', 'Sprawdź treść', 'Xem lại', '内容を確認')
  dictionary('change', '수정', 'Edit', '编辑', 'Editar', 'Edytuj', 'Sửa', '編集')
  dictionary('cancel', '취소', 'Cancel', '取消', 'Cancelar', 'Anuluj', 'Hủy', 'キャンセル')
  dictionary('sendNow', 'T3로 보내기', 'Send to T3', '发送到 T3', 'Enviar a T3', 'Wyślij do T3', 'Gửi tới T3', 'T3 に送る')
  dictionary('sendAgain', '한 번 더 보내기', 'Send again', '再次发送', 'Enviar otra vez', 'Wyślij ponownie', 'Gửi lại', 'もう一度送る')
  dictionary('sent', 'T3로 보냄', 'Sent to T3', '已发送到 T3', 'Enviado a T3', 'Wysłano do T3', 'Đã gửi tới T3', 'T3 に送信済み')
  dictionary('sentBefore', '이미 T3로 보낸 답이에요. 다시 보내면 T3에 한 번 더 들어가요.', 'This answer was already sent. Sending it again adds it to T3 a second time.', '这条回答已发送过，再次发送会在 T3 中重复。', 'Esta respuesta ya se envió. Si la envías otra vez, quedará duplicada en T3.', 'Ta odpowiedź została już wysłana. Ponowne wysłanie powieli ją w T3.', 'Câu trả lời này đã được gửi. Gửi lại sẽ bị trùng trong T3.', 'この回答は送信済みです。もう一度送ると T3 で重複します。')
  dictionary('wide', '이 작업은 봇톡스보다 넓은 권한으로 실행돼서 T3가 받지 않을 수 있어요.', 'This task runs with wider permissions than BotTalks, so T3 may refuse the message.', '此任务的权限高于 BotTalks，T3 可能会拒绝接收。', 'Esta tarea tiene más permisos que BotTalks y T3 puede rechazar el mensaje.', 'To zadanie ma szersze uprawnienia niż BotTalks, więc T3 może odrzucić wiadomość.', 'Tác vụ này có quyền rộng hơn BotTalks nên T3 có thể từ chối.', 'このタスクは BotTalks より広い権限で動くため、T3 が受け付けないことがあります。')
  dictionary('sendUnconfirmed', '도착 여부 확인 필요', 'Check if it arrived', '请确认是否送达', 'Verifica si llegó', 'Sprawdź, czy dotarło', 'Kiểm tra đã đến chưa', '到着したか確認')
  dictionary('uncertain', '이 답이 T3에 도착했는지 알 수 없어요. T3에서 작업을 열어 확인하세요. 그때까지 아무것도 다시 보내지 않아요.', 'It is not known if this answer reached T3. Open the task in T3 and look. Nothing is sent until then.', '无法确定这条回答是否已到达 T3。请在 T3 中打开任务查看，在此之前不会再发送。', 'No se sabe si esta respuesta llegó a T3. Abre la tarea en T3 y compruébalo. Hasta entonces no se envía nada.', 'Nie wiadomo, czy ta odpowiedź dotarła do T3. Otwórz zadanie w T3 i sprawdź. Do tego czasu nic nie zostanie wysłane.', 'Chưa rõ câu trả lời này đã đến T3 hay chưa. Hãy mở tác vụ trong T3 để xem. Trước đó sẽ không gửi gì thêm.', 'この回答が T3 に届いたか分かりません。T3 でタスクを開いて確認してください。それまで何も送りません。')
  dictionary('clearOutgoing', 'T3에서 확인했습니다', 'I checked in T3', '我已在 T3 中查看', 'Ya lo comprobé en T3', 'Sprawdzono w T3', 'Tôi đã kiểm tra trong T3', 'T3 で確認しました')
  dictionary('verifySent', 'T3에서 이 답이 도착했는지 보셨나요? 확인을 마치면 다시 보낼 수 있어요. 이미 도착한 답을 또 보내면 중복돼요.', 'Have you looked in T3 for this answer? After this you can send again. An answer that did arrive would then be there twice.', '您已在 T3 中查看这条回答了吗？之后可以再次发送。如果它已送达，再次发送会重复。', '¿Has comprobado en T3 si llegó esta respuesta? Después podrás enviar otra vez. Si ya llegó, quedaría duplicada.', 'Czy sprawdzono w T3, czy ta odpowiedź dotarła? Potem można wysłać ponownie. Jeśli dotarła, zostanie powielona.', 'Bạn đã xem trong T3 câu trả lời này đến chưa? Sau đó bạn có thể gửi lại. Nếu đã đến, gửi lại sẽ bị trùng.', 'この回答が届いたか T3 で確認しましたか？ このあと再送できます。届いていた場合は重複します。')
  dictionary('t3_send_mode', '보내지 않았어요. 이 작업은 봇톡스보다 넓은 권한으로 실행돼요. T3에서 직접 보내세요.', 'Not sent. This task runs with wider permissions than BotTalks. Write it in T3 yourself.', '未发送。此任务的权限高于 BotTalks。请直接在 T3 中发送。', 'No se envió. Esta tarea tiene más permisos que BotTalks. Escríbelo tú en T3.', 'Nie wysłano. To zadanie ma szersze uprawnienia niż BotTalks. Napisz bezpośrednio w T3.', 'Chưa gửi. Tác vụ này có quyền rộng hơn BotTalks. Hãy gửi trực tiếp trong T3.', '送信していません。このタスクは BotTalks より広い権限で動いています。T3 で直接送ってください。')
  dictionary('t3_send_waiting', '보내지 않았어요. 이 작업은 질문에 대한 답을 기다려요. T3에서 먼저 답하세요.', 'Not sent. This task waits for an answer to its own question. Answer it in T3 first.', '未发送。此任务正在等待您回答问题。请先在 T3 中回答。', 'No se envió. Esta tarea espera respuesta a una pregunta. Respóndela antes en T3.', 'Nie wysłano. To zadanie czeka na odpowiedź na pytanie. Najpierw odpowiedz w T3.', 'Chưa gửi. Tác vụ này đang chờ trả lời một câu hỏi. Hãy trả lời trong T3 trước.', '送信していません。このタスクは質問への回答を待っています。先に T3 で回答してください。')
  dictionary('t3_send_missing', '보내지 않았어요. T3에 이 작업이 없어요.', 'Not sent. T3 does not have this task.', '未发送。T3 中没有此任务。', 'No se envió. T3 no tiene esta tarea.', 'Nie wysłano. W T3 nie ma tego zadania.', 'Chưa gửi. T3 không có tác vụ này.', '送信していません。T3 にこのタスクがありません。')
  dictionary('t3_send_closed', '보내지 않았어요. 이 작업은 메시지를 받지 않아요. T3에서 보관됐는지 확인하세요.', 'Not sent. This task takes no messages. Check in T3 if it is archived.', '未发送。此任务不接收消息。请在 T3 中检查是否已归档。', 'No se envió. Esta tarea no admite mensajes. Comprueba en T3 si está archivada.', 'Nie wysłano. To zadanie nie przyjmuje wiadomości. Sprawdź w T3, czy jest zarchiwizowane.', 'Chưa gửi. Tác vụ này không nhận tin nhắn. Hãy kiểm tra trong T3 xem đã được lưu trữ chưa.', '送信していません。このタスクはメッセージを受け付けません。T3 でアーカイブ済みか確認してください。')
  dictionary('t3_send_denied', '보내지 않았어요. T3가 받지 않았어요. 연결 권한을 확인하세요.', 'Not sent. T3 refused it. Check the access permissions.', '未发送。T3 拒绝接收。请检查访问权限。', 'No se envió. T3 lo rechazó. Revisa los permisos.', 'Nie wysłano. T3 odrzuciło wiadomość. Sprawdź uprawnienia.', 'Chưa gửi. T3 đã từ chối. Hãy kiểm tra quyền truy cập.', '送信していません。T3 が拒否しました。権限を確認してください。')
  dictionary('t3_send_offline', '보내지 않았어요. T3에 연결하지 못했어요. 연결을 확인하세요.', 'Not sent. T3 could not be reached. Check the connection.', '未发送。无法连接 T3。请检查连接。', 'No se envió. No se pudo conectar con T3. Revisa la conexión.', 'Nie wysłano. Brak połączenia z T3. Sprawdź połączenie.', 'Chưa gửi. Không kết nối được T3. Hãy kiểm tra kết nối.', '送信していません。T3 に接続できませんでした。接続を確認してください。')
  dictionary('t3_send_unconfirmed', '보낸 답이 T3에 도착했는지 확인되지 않았어요.', 'It is not confirmed that the answer reached T3.', '尚未确认回答是否已到达 T3。', 'No está confirmado que la respuesta llegara a T3.', 'Nie potwierdzono, czy odpowiedź dotarła do T3.', 'Chưa xác nhận câu trả lời đã đến T3.', '回答が T3 に届いたか確認できていません。')
  dictionary('t3_send_unsaved', 'T3로 보냈지만 기록을 저장하지 못했어요. 다시 보내지 마세요.', 'Sent to T3, but the record was not saved. Do not send it again.', '已发送到 T3，但未能保存记录。请勿再次发送。', 'Se envió a T3, pero no se guardó el registro. No lo envíes otra vez.', 'Wysłano do T3, ale nie zapisano informacji. Nie wysyłaj ponownie.', 'Đã gửi tới T3 nhưng không lưu được bản ghi. Đừng gửi lại.', 'T3 に送信しましたが、記録を保存できませんでした。再送しないでください。')
  dictionary('t3_send_repeated', '그사이 이 답을 T3로 보냈어요. 다시 보내려면 내용을 새로 확인하세요.', 'This answer was sent in the meantime. Review it again if you want to send it once more.', '这条回答刚才已发送。如需再次发送，请重新检查。', 'Esta respuesta se envió mientras tanto. Revísala de nuevo si quieres repetir el envío.', 'Ta odpowiedź została w międzyczasie wysłana. Aby wysłać ją ponownie, sprawdź ją jeszcze raz.', 'Câu trả lời này vừa được gửi. Hãy xem lại nếu muốn gửi thêm lần nữa.', 'この回答はその間に送信されました。もう一度送るには内容を再確認してください。')
  dictionary('t3_busy', '앞선 요청을 처리하고 있어요. 잠시 뒤 다시 확인하세요.', 'An earlier request is still running. Check again in a moment.', '之前的请求仍在处理。请稍后再试。', 'Una solicitud anterior sigue en curso. Vuelve a comprobarlo en un momento.', 'Poprzednie żądanie jeszcze trwa. Sprawdź ponownie za chwilę.', 'Yêu cầu trước vẫn đang chạy. Hãy kiểm tra lại sau giây lát.', '前のリクエストを処理中です。少し待って確認してください。')
  function open(suggestion) {
    select(true)
    if (suggestion && typeof suggestion === 'string') {
      const ask = region().startsWith('ko')
        ? '현재 지시문을 개선 제안으로 바꿀까요? 실행 전에 편집할 수 있습니다.'
        : 'Replace the draft with this suggestion? You can edit before starting.'
      if (!prompt.value || confirm(ask)) {
        prompt.value = suggestion
        validate()
        prompt.focus()
        return
      }
    }
    dev.focus()
  }
  return { open, close, labels, update:showOutbox, get sent() { return t().sent }, cover:open => { tabs.inert = pane.inert = open; schedule() } }
}
