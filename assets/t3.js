// A development view lives only as long as its parent thread. No prompt or result is persisted here.
window.setupT3 = function setupT3({ api, E, button, history, form, region, source, refresh }) {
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
  pane.append(connection, message, card, actions, picker, log, preview, share, promptLabel, launch, manual, note, disconnect)
  const pollMs = 7000
  let session = null, timer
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
      session = { path:'rooms/' + encodeURIComponent(room) + '/t3/' + n, n, delay:pollMs, state:{mode:'offline'} }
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
    prompt.value = summary.value = message.textContent = connection.textContent = ''
    card.replaceChildren()
    actions.replaceChildren()
    picker.replaceChildren()
  }
  function schedule() {
    clearTimeout(timer)
    const link = session?.state.link
    if (pane.hidden || pane.inert || session?.busy || document.hidden || !navigator.onLine ||
        !link?.id || link.status !== 'running' || session.state.mode === 'offline') return
    timer = setTimeout(() => request('refresh'), session.delay)
  }
  document.addEventListener('visibilitychange', schedule)
  function reconnect() { render(); schedule() }
  window.addEventListener('online', reconnect)
  window.addEventListener('offline', reconnect)
  async function request(action, args = {}) {
    const s = session
    if (!s || s.busy || pane.hidden) return
    if (['refresh','share','unlink'].includes(action)) {
      if (!s.state.link?.id) return
      args.threadId = s.state.link.id
    }
    clearTimeout(timer)
    s.busy = true
    let refreshFailed = false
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
        message.textContent = t().after
        return
      }
      s.authUrl = null
      if (!['read','write','offline'].includes(data?.mode)) throw Error()
      const before = s.state.link
      if (before?.id !== data.link?.id) s.delay = pollMs
      refreshFailed = !!data.error
      s.state = data
      // Status is local-only and omits private summaries. Keep this tab's preview on return.
      if (before?.id !== data.link?.id || data.mode === 'offline' || data.link?.shared || data.link?.status !== 'done') {
        summary.value = ''
        s.edited = false
      }
      if (!s.edited && data.mode !== 'offline' && !data.link?.shared && data.link?.status === 'done' &&
          (action !== 'status' || data.link.summary) && !data.error) summary.value = data.link.summary || ''
      message.textContent = data.error || ''
      if (action === 'share' && data.link?.shared) refresh()
    } catch (err) {
      if (session !== s) return
      refreshFailed = true
      if (err.history) s.state.history = err.history
      // The legacy Node server has no development endpoint. Manual drafts still work.
      const missingEndpoint = action === 'status' && err.status === 404
      message.textContent = missingEndpoint ? '' : t().error
      if (err.status === 401 || err.code === 't3_auth_required') {
        s.state = {...s.state, mode:'offline', canConnect:true}
      } else if (action === 'status' || missingEndpoint) {
        s.state = {...s.state, mode:'offline', canConnect:false}
      }
    } finally {
      if (session === s) {
        if (action === 'refresh') s.delay = refreshFailed ? Math.min(s.delay * 2, 60000) : pollMs
        s.busy = false
        render()
        schedule()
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
    if (link) {
      const status = E('span', 't3-state', w[link.status] || w.unknown)
      status.dataset.state = link.status
      card.append(status, E('b','',link.title))
      if (link.checkedAt) card.append(E('small','',w.checked + ' ' + new Date(link.checkedAt).toLocaleString(region())))
      if (link.id && link.url?.endsWith('/' + link.id) && /^https:\/\/app\.t3\.codes\/threads\/[\w-]+\/[\w-]+$/.test(link.url)) {
        const a = external(link.url)
        a.textContent = w.open + ' ↗'
        card.append(a)
      }
      if (link.shared) card.append(E('small','',w.shared))
      if (!uncertain && link.id && online) {
        actions.append(button('',w.refresh,()=>request('refresh')),
          button('',w.unlink,()=>{ if (confirm(w.remove)) request('unlink') }))
      }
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
  return { open, close, labels, cover:open => { tabs.inert = pane.inert = open; schedule() } }
}
