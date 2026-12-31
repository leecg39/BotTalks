// Owner-only project view. Reports stay in this dialog, never in browser storage.
window.setupDevCenter = function setupDevCenter({api, region, openTask}) {
  const tr = (ko, en) => region().startsWith('ko') ? ko : en
  function el(tag, cls, ...children) {
    const node = document.createElement(tag)
    if (cls) node.className = cls
    node.append(...children)
    return node
  }
  function button(label, click, cls = '') {
    const node = el('button', cls, label)
    node.type = 'button'
    node.onclick = click
    return node
  }
  function icon(path) {
    const svg = document.createElementNS('http://www.w3.org/2000/svg','svg')
    const line = document.createElementNS(svg.namespaceURI,'path')
    svg.setAttribute('viewBox','0 0 24 24')
    svg.setAttribute('aria-hidden','true')
    svg.setAttribute('class','i')
    line.setAttribute('d',path)
    svg.append(line)
    return svg
  }
  const number = n => n == null ? '—' : n.toLocaleString(region())
  const ms = n => n == null ? '—' : number(n) + ' ms'
  const when = n => n ? new Date(n).toLocaleString(region()) : '—'
  const muted = text => el('div','dc-meta',text)
  const heading = text => el('h3','',text)
  const row = (...nodes) => el('div','dc-row',...nodes)
  const info = (title, subtitle) => el('div','dc-info',el('strong','',title),muted(subtitle))
  const group = (...nodes) => el('div','dc-group',...nodes)
  const empty = text => el('div','dc-empty',text)
  const badge = (text, tone = '') => el('span','dc-badge ' + tone,text)
  const label = task => (task.roomTitle || task.room) + ' #' + task.n
  const decision = task => task.decision || 'pending'
  const isCurrent = task => ['starting','running','needsInput','needs_input'].includes(task.status)
  const isDone = task => task.status === 'done'
  const isPending = task => isDone(task) && decision(task) === 'pending'
  const isReviewed = task => isDone(task) && decision(task) === 'reviewed'
  // The server knows which failure holds an approval up. Older ones only sent the checks.
  const isBlocked = task => task.blocked ?? task.checks.some(c => !c.recovered)
  const errorOutcomes = new Set(['network','auth','invalid','rejected','failed'])

  const dialog = el('dialog','dc')
  dialog.id = 'dev-center'
  dialog.setAttribute('aria-labelledby','dc-title')
  document.body.append(dialog)
  let session
  function close() {
    clearTimeout(session?.timer)
    session = null
    dialog.close()
    dialog.replaceChildren()
  }
  dialog.oncancel = e => { e.preventDefault(); close() }
  function open() {
    if (dialog.open) return
    const title = el('h2','',tr('개발센터','Development center'))
    title.id = 'dc-title'
    const project = muted('')
    const reload = button(tr('분석 시작','Run analysis'), () => load('analyze',{unitCost:session.unitCost}), 'dc-primary')
    const exit = button(icon('M6 6l12 12M18 6L6 18'),close,'dc-close')
    exit.setAttribute('aria-label',tr('닫기','Close'))
    const top = el('div','dc-top',el('div','dc-info',title,project),reload,exit)
    const nav = el('nav','dc-nav')
    nav.setAttribute('aria-label',title.textContent)
    const message = el('div','dc-message')
    message.setAttribute('role','status')
    const body = el('div','dc-body')
    body.tabIndex = -1
    const pages = {
      tasks:[tr('작업 관리','Tasks'), 'M9 6h11M9 12h11M9 18h11M3 5l1 1 2-2M3 11l1 1 2-2M3 17l1 1 2-2',tasks],
      performance:[tr('성능 분석','Performance'), 'M3 3v17h18M7 15l4-5 4 2 6-7',performance],
      failures:[tr('실패 기록','Failures'), 'M12 3L2 20h20L12 3ZM12 9v4M12 16v.5',() => incidents(false)],
      evaluation:[tr('자동 평가','Evaluation'), 'M3 12h4l3-8 4 16 3-8h4',() => incidents(true)],
      cost:[tr('비용 분석','Cost'), 'M3 6h18v13H3zM3 10h18M7 15h3',cost],
      audit:[tr('코드 감사','Code audit'), 'M13 4H5v16h9M9 8h4M9 12h2M19 13a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0ZM18 16l4 4',audit],
      pilot:[tr('자율 개선','Improvements'), 'M12 2v5m0 10v5M2 12h5m10 0h5M7 12a5 5 0 1 0 10 0a5 5 0 1 0-10 0',pilot],
      approvals:[tr('승인 관리','Approvals'), 'M12 2L3 6v6q1 6 9 10 8-4 9-10V6L12 2ZM8 12l3 3 5-6',approvals],
    }
    const words = {
      running:tr('진행 중','Running'), starting:tr('시작 확인 필요','Verify launch'),
      needsInput:tr('T3에서 확인 필요','Input needed in T3'), done:tr('완료','Done'),
      failed:tr('작업 실패','Task failed'), unlinked:tr('미연결','Unlinked'), unknown:tr('미확인','Unknown'),
      pending:tr('검토 대기','Awaiting review'), reviewed:tr('승인 필요','Awaiting approval'),
      approved:tr('승인됨','Approved'), rejected:tr('거절됨','Rejected'),
      refresh:tr('새로고침','Refresh'), launch:tr('작업 시작','Launch'), list:tr('목록 조회','List'),
      link:tr('연결','Link'), unlink:tr('연결 해제','Unlink'), share:tr('공유','Share'),
      clearPending:tr('대기 해제','Clear pending'), send:tr('답 보내기','Send answer'),
      clearOutgoing:tr('전송 확인','Confirm delivery'), network:tr('통신 오류','Network error'),
      auth:tr('인증 오류','Authentication error'), invalid:tr('형식 오류','Invalid data'),
      fixed:tr('해결됨','Fixed'), regressed:tr('재발','Came back'),
      unsolved:tr('해결 안 됨','Not fixed'), closed:tr('추적 종료됨','Closed'),
      read:tr('읽기 전용','Read only'), write:tr('승인형 실행','Supervised'), offline:tr('연결 안 됨','Offline'),
    }
    words.needs_input = words.needsInput
    session = {pages,words,body,nav,project,message,reload,page:'tasks',filter:'all',asked:[],misses:0,unfolded:new Set()}
    for (const [key,[name,path]] of Object.entries(pages)) {
      const item = button(name, () => navigate(key))
      item.prepend(icon(path))
      item.dataset.page = key
      nav.append(item)
    }
    dialog.append(top,el('div','dc-layout',nav,el('div','dc-main',message,body)))
    dialog.showModal()
    load()
  }
  function notice(text, error = false) {
    session.message.textContent = text
    session.message.dataset.error = String(error)
  }
  function navigate(key, filter = 'all') {
    if (session.busy) return
    clearTimeout(session.timer)
    session.page = key
    session.filter = filter
    notice('')
    render()
    session.body.scrollTop = 0
    session.body.focus()
  }
  async function load(action = 'overview', args = {}) {
    const s = session
    if (!s || s.busy) return
    clearTimeout(s.timer)
    s.busy = true
    s.reload.disabled = true
    s.body.inert = s.nav.inert = true
    notice(action === 'analyze' ? tr('T3 작업과 코드를 확인하는 중…','Checking T3 tasks and the code…') : tr('불러오는 중…','Loading…'))
    try {
      const data = await api('t3/center',{action,...args})
      if (session !== s) return
      if (action === 'github') s.preview = {revision:s.previewFor,data}
      else if (action === 'audit') { s.audit = data; s.auditError = null }
      else {
        if (s.report?.project !== data.project) s.audit = s.scan = s.auditError = null
        s.report = data
        s.misses = 0
        s.unitCost = args.unitCost
        if (action === 'analyze') {
          Object.assign(s,{scan:data.scan,audit:data.audit,auditError:data.auditError,page:'tasks',filter:'all'})
        }
      }
      render()
      if (action === 'analyze') s.body.scrollTop = 0
      notice(action === 'review' ? tr('봇톡스에 결정을 기록했습니다.','Decision saved in BotTalks.')
        : action === 'analyze' ? tr('분석을 마쳤습니다. 확인할 일 ','Analysis finished. To check: ') + number(todo().length) + tr('건','') : '')
    } catch (err) {
      s.misses++
      // The page was out of date, or the server learned more before it refused.
      const now = ['improve','close','review','applied','resume'].includes(action) && await api('t3/center',{action:'overview',unitCost:args.unitCost}).catch(() => null)
      if (session !== s) return
      if (now) {
        s.report = now
        render()
      } else s.watch?.()
      notice(err.message || tr('분석 시작을 눌러 다시 시도하세요.','Run analysis to retry.'), true)
      if (!s.report) s.body.replaceChildren(empty(tr('봇톡스 Rust 서버와 연결 상태를 확인하세요.','Check the connection to the BotTalks Rust server.')))
    } finally {
      if (session === s) {
        s.busy = false
        s.reload.disabled = s.body.inert = s.nav.inert = false
      }
    }
  }
  function render() {
    const {pages,page,body,nav,project,words,report} = session
    session.watch = null
    for (const item of nav.children) item.setAttribute('aria-current',item.dataset.page === page ? 'page' : 'false')
    if (!report) return
    project.textContent = [report.project || tr('프로젝트 미설정','No project configured'),words[report.mode]].join(' · ')
    project.title = project.textContent
    body.replaceChildren(el('h2','',pages[page][0]))
    if (report.truncated && page !== 'audit') body.append(muted(tr('최근 원글 200건으로 범위를 제한했습니다.','Only the 200 most recent source messages are included.')))
    if (!report.project && page !== 'audit') body.append(empty(tr('서버에 BOTTALKS_T3_PROJECT와 BOTTALKS_T3_PORT를 설정한 뒤 다시 분석하세요.','Configure BOTTALKS_T3_PROJECT and BOTTALKS_T3_PORT on the server, then run analysis.')))
    pages[page][2]()
  }
  function original(task, draft) {
    close()
    openTask(task.room,task.n,draft)
  }
  const jump = task => button(tr('원글 열기','Open message'),() => original(task))
  function inT3(url) {
    if (typeof url !== 'string' || !/^https:\/\/app\.t3\.codes\/threads\/[\w-]+\/[\w%-]+$/.test(url)) return null
    const link = el('a','',tr('T3에서 열기','View in T3'))
    link.href = url
    link.target = '_blank'
    link.rel = 'noopener noreferrer'
    return link
  }
  function metrics(items) {
    const grid = el('div','dc-metrics')
    for (const [name,value,select,selected] of items) {
      const tile = select ? button(name,select,'dc-tile') : el('div','dc-tile',name)
      if (select) tile.setAttribute('aria-pressed',String(selected))
      tile.append(el('b','',value))
      grid.append(tile)
    }
    return grid
  }
  // A list that the owner opened stays open when a check redraws the page.
  function fold(key, title, ...nodes) {
    const {unfolded} = session
    const more = el('details','dc-meta',el('summary','',title),...nodes)
    more.open = unfolded.has(key)
    more.ontoggle = () => more.open ? unfolded.add(key) : unfolded.delete(key)
    return more
  }
  // What only the owner can do next, the most urgent first.
  function todo() {
    const {report,audit,auditError} = session
    const review = task => button(isPending(task) ? tr('검토','Review') : tr('승인 관리','Approvals'),() => navigate('approvals',task))
    const kinds = [
      [task => task.status === 'needs_input',tr('T3가 허락이나 답을 기다립니다. T3에서 확인하세요.','T3 is waiting for your permission or answer.')],
      [task => task.status === 'failed',tr('작업이 실패했습니다. T3에서 이유를 확인하세요.','The task failed. See why in T3.')],
      [task => task.status === 'starting',tr('시작됐는지 알 수 없습니다. 원글의 개발 탭에서 확인하세요.','The launch is uncertain. Check the message’s Develop tab.')],
      [isPending,tr('작업이 끝났습니다. 결과를 검토하세요.','The task is done. Review the result.'),review],
      [isReviewed,tr('검토가 끝났습니다. 승인할지 정하세요.','Reviewed. Decide on the approval.'),review],
    ]
    const items = kinds.flatMap(([test,text,action]) => report.tasks.filter(test).map(task => {
      const ext = !action && task.url ? inT3(task.url) : null
      return row(info(label(task),text),...(action ? [action(task)] : ext ? [ext] : []),jump(task))
    }))
    const improvements = () => button(tr('자율 개선','Improvements'),() => navigate('pilot'))
    const attempts = [
      [r => r.status === 'unreadable',tr('개선 작업 기록을 읽지 못했습니다.','The improvement record cannot be read.')],
      [r => r.status === 'needs_input',tr('개선 작업이 허락이나 답을 기다립니다. T3에서 확인하세요.','An improvement is waiting for your permission or answer in T3.')],
      [r => r.status === 'failed',tr('개선 작업이 T3에서 멈췄습니다. T3에서 이유를 확인하세요.','The improvement stopped in T3. See why there.')],
      [r => r.status === 'unknown',tr('개선 작업의 상태를 알 수 없습니다. T3에서 확인하세요.','The state of the improvement is unclear. Check it in T3.')],
      [r => r.status === 'starting',tr('개선 작업이 시작됐는지 알 수 없습니다.','The launch of an improvement is uncertain.')],
      [r => r.effect === 'regressed',tr('승인한 개선 뒤에 같은 문제가 재발했습니다.','The same problem came back after an approved improvement.')],
      [r => isPending(r) && r.verified === false,tr('개선 작업이 끝났지만 동작 확인에 실패했습니다.','An improvement is done, but the check failed.')],
      [r => isPending(r) && r.verified == null,tr('개선 작업이 끝났습니다. 원글에서 동작을 확인하세요.','An improvement is done. Try the action in the message.')],
      [isPending,tr('개선 작업이 끝났습니다. 결과를 검토하세요.','An improvement is done. Review the result.'),true],
      [isReviewed,tr('개선 작업의 검토가 끝났습니다. 승인할지 정하세요.','The improvement is reviewed. Decide on the approval.'),true],
    ]
    const open = report.tasks.filter(t => t.pilot && (isDone(t.pilot) || decision(t.pilot) !== 'rejected'))
    for (const task of open) {
      const found = attempts.find(([test]) => test(task.pilot))
      if (!found) continue
      const [,text,decide] = found
      const ext = ['needs_input','failed','unknown'].includes(task.pilot.status) && inT3(task.pilot.url)
      items.push(row(info(label(task),text),...(ext ? [ext] : []),
        decide ? button(isPending(task.pilot) ? tr('검토','Review') : tr('승인 관리','Approvals'),() => navigate('approvals',{...task,improvement:true})) : improvements()))
    }
    const failing = report.tasks.flatMap(task => task.checks).filter(c => !c.recovered).length
    if (failing) items.push(row(info(tr('반복 실패 ','Repeated failures: ') + number(failing) + tr('건',''),tr('같은 실패가 이어지고 있습니다.','The same failure keeps happening.')),
      button(tr('자동 평가','Evaluation'),() => navigate('evaluation'))))
    const held = report.tasks.reduce((n,t) => n + (t.held?.length || 0),0)
    if (held) items.push(row(info(tr('멈춘 개선 문제 ','Problems given up: ') + number(held) + tr('건',''),tr('여러 번 시도해도 해결되지 않았습니다. 직접 확인하세요.','Several attempts did not solve them. Look at them yourself.')),improvements()))
    const {archived = 0, unreadable = 0} = report.hidden || {}
    if (archived) items.push(row(info(tr('보관한 방의 개선 작업 ','Improvements in archived rooms: ') + number(archived) + tr('건',''),tr('방의 보관을 해제해야 결과를 확인할 수 있습니다. T3 작업은 계속됩니다.','Unarchive the room to check the result. The task goes on in T3.'))))
    if (unreadable) items.push(row(info(tr('읽지 못한 기록 ','Unreadable records: ') + number(unreadable) + tr('건',''),tr('해당 원글은 목록과 분석에서 빠졌습니다. T3에서 직접 확인하세요.','Their messages are left out of the lists and the analysis. Look in T3.'))))
    const waiting = report.improveEnabled && report.mode === 'write' ? report.tasks.filter(t => t.proposal).length : 0
    if (waiting) items.push(row(info(tr('개선 제안 ','Proposals: ') + number(waiting) + tr('건',''),tr('승인하면 T3 작업 한 건을 시작합니다.','Approve one to start one T3 task.')),improvements()))
    const warnings = audit?.findings.filter(f => f.level === 'warn').length
    if (warnings || auditError) items.push(row(info(auditError ? tr('코드 감사를 하지 못했습니다','The code audit did not run') : tr('코드에서 확인할 점 ','Code findings: ') + number(warnings) + tr('건',''),
      auditError || audit.findings.find(f => f.level === 'warn').message),button(tr('코드 감사','Code audit'),() => navigate('audit'))))
    return items
  }
  function results() {
    const {body,scan,report,words} = session
    body.append(heading(tr('분석 결과','Analysis') + ' · ' + when(scan.at)))
    if (scan.error) {
      body.append(muted([tr('T3의 최신 상태를 모두 확인하지 못해 저장된 기록으로 분석했습니다.','T3 could not be read completely, so this uses the saved records.'),scan.error,
        report.project && report.mode === 'offline' ? tr('원글을 열고 개발 탭에서 연결할 수 있습니다.','Open a message and connect in Develop.') : ''].filter(Boolean).join(' ')))
    }
    if (!scan.error || scan.checked) {
      body.append(muted([
        tr('T3에서 확인한 작업 ','Tasks checked in T3: ') + number(scan.checked) + tr('건',''),
        tr('상태가 바뀐 작업 ','Changed: ') + number(scan.changed) + tr('건',''),
        scan.improvements ? tr('확인한 개선 작업 ','Improvements checked: ') + number(scan.improvements) + tr('건','') : '',
        scan.improvementsLeft ? tr('다음 분석에서 확인할 남은 개선 작업 ','Improvements left for the next analysis: ') + number(scan.improvementsLeft) + tr('건','') : '',
        scan.improvementsFailed ? tr('확인하지 못한 개선 작업 ','Improvements not checked: ') + number(scan.improvementsFailed) + tr('건','') : '',
        scan.found ? tr('시작을 확인해 다시 연결한 작업 ','Launches found and linked: ') + number(scan.found) + tr('건','') : '',
        scan.missing ? tr('T3 최근 목록에 없는 작업 ','Not in T3’s recent list: ') + number(scan.missing) + tr('건 (원글에서 새로고침하세요)',' (refresh in the message)') : '',
      ].filter(Boolean).join(' · ')))
    }
    const items = todo()
    body.append(items.length ? group(...items) : empty(tr('지금 확인할 일이 없습니다.','Nothing needs your attention now.')))
    if (!scan.othersTotal) return
    const rest = scan.othersTotal - scan.others.length
    body.append(el('details','dc-info',
      el('summary','',tr('봇톡스에 연결되지 않은 T3 작업 ','T3 tasks not linked here: ') + number(scan.othersTotal) + tr('건','')),
      group(...scan.others.map(o => {
        const ext = o.url ? inT3(o.url) : null
        return row(info(o.title,words[o.status] || words.unknown),...(ext ? [ext] : []))
      })),
      muted((rest ? tr('외 ','And ') + number(rest) + tr('건. ',' more. ') : '') + tr('원글의 개발 탭에서 기존 작업 찾기로 연결할 수 있습니다.','Link one from a message’s Develop tab.'))))
  }
  function tasks() {
    const {body,words,report,filter,scan} = session
    if (scan && filter === 'all') results()
    const filters = {
      current:[tr('진행 작업','In progress'),isCurrent],
      pending:[words.pending,isPending],
      reviewed:[words.reviewed,isReviewed],
    }
    body.append(metrics(Object.entries(filters).map(([key,[name,test]]) => [
      name,number(report.tasks.filter(test).length),() => navigate('tasks',filter === key ? 'all' : key),filter === key,
    ])))
    if (filter === 'all') suggestions()
    const shown = filter === 'all' ? report.tasks : report.tasks.filter(filters[filter][1])
    const title = el('div','dc-section',heading((filters[filter]?.[0] || tr('전체 작업','All tasks')) + ' · ' + number(shown.length)))
    if (filter !== 'all') title.append(button(tr('전체 보기','Show all'),() => navigate('tasks')))
    body.append(title)
    if (!shown.length) {
      body.append(empty(filter === 'all' ? tr('대화방에서 원글을 열고 개발 탭에서 T3 작업을 연결하거나 시작하세요.','Open a message in a chat room and use Develop to link or start a T3 task.') : tr('해당 작업이 없습니다.','No matching tasks.')))
      return
    }
    const list = group()
    for (const task of shown) {
      const details = [words[task.status],task.shared ? tr('공유됨','Shared') : '',when(task.checkedAt)].filter(Boolean).join(' · ')
      const item = row(info(label(task),details))
      if (isDone(task)) item.append(badge(words[decision(task)]))
      if (isDone(task) && !task.revision) item.append(muted(tr('원글에서 새로고침 필요','Refresh in original message')))
      else if (isPending(task) || isReviewed(task)) item.append(button(isPending(task) ? tr('검토','Review') : tr('승인 관리','Approvals'), () => navigate('approvals', task)))
      item.append(jump(task))
      list.append(item)
    }
    body.append(list)
  }
  function suggestions() {
    const {body,report} = session
    body.append(heading(tr('개선 후보','Suggested improvements')))
    const ideas = report.analysis.suggestions
    if (!ideas.length) {
      body.append(empty(tr('현재 기록에서 개선 후보를 찾지 못했습니다. 작업이 끝나면 분석 시작을 다시 누르세요.','No suggestions yet. Run analysis again after your next task.')))
      return
    }
    const list = group()
    for (const idea of ideas) {
      const draft = [idea.title,idea.reason,idea.action,tr('현상을 재현하고 수정 전후를 비교해 주세요.','Reproduce the issue and compare before and after the change.')].join('\n')
      const s = session
      const copy = button(tr('초안 복사','Copy draft'),async () => {
        try {
          await navigator.clipboard.writeText(draft)
          if (session === s) notice(tr('초안을 복사했습니다.','Draft copied.'))
        } catch {
          if (session !== s) return
          const field = el('textarea','dc-draft')
          field.setAttribute('aria-label',tr('복사할 초안','Draft to copy'))
          field.readOnly = true
          field.value = draft
          copy.replaceWith(field)
          field.select()
          notice(tr('선택된 초안을 직접 복사하세요.','Copy the selected text.'))
        }
      })
      const reason = [tr('미해결 실패','Open failure'),tr('느린 응답','Slow response'),tr('오류 기록','Recorded failure'),tr('반복 조회','Repeated polling')][idea.priority-1]
      const detail = info(reason + ' · ' + idea.title,idea.reason)
      detail.append(el('div','',idea.action))
      const item = row(detail,copy)
      const target = report.tasks.find(task => task.status === 'unlinked' && task.history.events.some(e => e.action === idea.operation && (!idea.cause || e.outcome === idea.cause)))
      if (target) {
        const send = button(tr('초안 열기','Open draft'),() => original(target,draft))
        send.title = label(target)
        item.append(send)
      }
      list.append(item)
    }
    body.append(list)
  }
  function compare(body,a,costs) {
    body.append(heading(tr('최근 두 구간 비교','Recent vs prior')))
    if (!a.comparison) return body.append(muted(tr('응답 묶음 10개부터 비교할 수 있습니다.','At least 10 samples are required.')))
    const {size,prior,recent} = a.comparison
    const list = group()
    for (const [label,r] of [[tr('직전','Prior'),prior],[tr('최근','Recent'),recent]]) {
      const amount = r.estimatedKrw == null ? '—' : '₩' + number(r.estimatedKrw)
      const detail = costs ? tr('시작 시도 ','Launch attempts ') + number(r.launches)
        : tr('실패 / 시도 ','Failures / attempts ') + number(r.failures) + ' / ' + number(r.attempts)
      list.append(row(info(label + ' · ' + number(size) + tr('개 묶음',' samples'),detail),
        el('strong','',costs ? amount : 'P95 ' + ms(r.p95Ms))))
    }
    body.append(list,muted(tr('구간별 작업 종류와 시도 횟수는 다를 수 있습니다.','The mix and number of attempts may differ.')))
  }
  function performance() {
    const {body,report:{analysis:a},words} = session
    body.append(metrics([
      [tr('응답 표본','Samples'),number(a.samples)],
      [tr('중앙값','Median'),ms(a.medianMs)],
      ['P95',ms(a.p95Ms)],
    ]),muted(tr('같은 새로고침이 반복되면 마지막 응답만 측정합니다. P95는 응답의 95%가 이 시간 안에 끝났다는 뜻입니다.','Each grouped refresh contributes its last response. 95% of responses finished within the P95 time.')))
    compare(body,a,false)
    body.append(heading(tr('동작별 응답 시간','Response time by action')))
    if (!a.samples) {
      body.append(empty(tr('T3 작업을 연결하거나 새로고침하면 측정값이 표시됩니다.','Link or refresh a T3 task to collect timings.')))
      return
    }
    const list = group()
    const peak = Math.max(1,...a.byAction.map(r => r.p95Ms || 0))
    for (const r of a.byAction) {
      const name = words[r.action] || r.action
      const counts = [
        tr('시도 ','Attempts ') + number(r.attempts),
        tr('실패 ','Failures ') + number(r.failures),
        tr('표본 ','Samples ') + number(r.samples),
        tr('중앙값 ','Median ') + ms(r.medianMs),
      ].join(' · ')
      const bar = el('meter')
      bar.max = peak
      bar.value = r.p95Ms || 0
      bar.setAttribute('aria-label',name + ' P95')
      bar.setAttribute('aria-valuetext',ms(r.p95Ms))
      list.append(row(info(name,counts),bar,el('strong','dc-p95','P95 ' + ms(r.p95Ms))))
    }
    body.append(list)
  }
  function incidents(evaluation) {
    const {body,report,words} = session
    const rows = []
    for (const task of report.tasks) {
      const {events} = task.history
      for (const entry of evaluation ? task.checks : events.filter(e => errorOutcomes.has(e.outcome))) {
        rows.push({task,entry})
      }
    }
    if (evaluation) {
      const active = rows.filter(r => !r.entry.recovered).length
      rows.sort((a,b) => Number(a.entry.recovered)-Number(b.entry.recovered))
      body.append(metrics([[tr('점검 필요','Needs attention'),number(active)],[tr('복구됨','Recovered'),number(rows.length-active)]]),
        muted(tr('원글별로 같은 동작에서 같은 실패가 두 번 발생하면 등록하고, 복구 후 한 번 더 발생하면 재발로 표시합니다. 미해결 항목은 승인을 차단합니다. 작업을 자동으로 다시 실행하지 않습니다.','Checks each message for repeated failures of the same action and type. Tasks are never relaunched automatically.')))
    } else {
      rows.sort((a,b) => b.entry.at-a.entry.at)
      body.append(muted(tr('최근 관측부터 표시합니다. 같은 작업 실패가 여러 번 조회돼도 분석에는 한 번만 반영합니다.','Newest observations first. Repeated observations of one failed run count once in analysis.')))
    }
    if (!rows.length) {
      body.append(empty(evaluation ? tr('현재 이력에 반복 실패가 없습니다.','No repeated failure in the current history.') : tr('현재 이력에 실패 기록이 없습니다.','No failure in the current history.')))
      return
    }
    const list = group()
    function incidentRow({task,entry:e}) {
      const detail = [words[e.action],words[e.outcome] + ' ×' + number(e.count)]
      if (evaluation && e.recurrences) detail.push(tr("재발 ","Recurrences ") + number(e.recurrences))
      if (evaluation) detail.push(when(e.at))
      if (!evaluation) detail.push(when(e.at),ms(e.durationMs))
      const item = row(info(label(task),detail.join(' · ')))
      if (evaluation) item.append(e.recovered ? badge(tr('복구됨','Recovered')) : badge(tr('점검 필요','Needs attention'),'dc-warn'))
      item.append(jump(task))
      return item
    }
    let offset = 0
    const more = button(tr('기록 더 보기','Show more'),appendBatch)
    function appendBatch() {
      const batch = rows.slice(offset,offset + 50)
      list.append(...batch.map(incidentRow))
      offset += batch.length
      more.hidden = offset >= rows.length
    }
    appendBatch()
    body.append(list,more)
  }
  function cost() {
    const {body,report:{analysis:a},unitCost} = session
    body.append(metrics([
      [tr('시작 시도','Launch attempts'),number(a.launches)],
      [tr('예상 비용','Estimated cost'),a.estimatedKrw == null ? '—' : '₩' + number(a.estimatedKrw)],
    ]))
    const input = el('input')
    input.type = 'number'
    input.min = '0'
    input.max = '100000000'
    input.step = '1'
    input.required = true
    input.value = unitCost ?? ''
    const field = el('label','dc-info',tr('시작 시도당 가정 단가 (원)','Assumed cost per launch attempt (KRW)'),input)
    const submit = el('button','dc-primary',tr('계산','Calculate'))
    submit.type = 'submit'
    const form = el('form','dc-row',field,submit)
    form.onsubmit = e => {
      e.preventDefault()
      if (form.reportValidity()) load('overview',{unitCost:input.valueAsNumber})
    }
    body.append(group(form),muted(tr('거절되거나 시작 여부를 모르는 시도도 포함합니다. 입력한 단가를 시도 횟수에 곱한 추정치이며 실제 청구액은 제공자에서 확인하세요.','Includes rejected and uncertain launches. This estimate multiplies attempts by the price you enter. Check your provider for actual charges.')))
    body.append(muted(tr('실패한 시작 시도 ','Failed launches ') + number(a.failedLaunches) + ' · ' +
      (a.failedLaunchEstimate == null ? '—' : '₩' + number(a.failedLaunchEstimate))))
    const extra = reportCount()
    if (extra) body.append(muted(tr('자율 개선 시도 (위 금액과 별도) ','Additional improvement attempts ') + number(extra) +
      (unitCost == null ? '' : ' · ₩' + number(extra * unitCost))))
    compare(body,a,true)
    function reportCount() { return session.report.tasks.reduce((n,t)=>n+(t.pilot?.attempts || 0),0) }
  }
  function audit() {
    const {body,report,audit:data} = session
    if (!report.auditEnabled) {
      body.append(empty(tr('서버의 BOTTALKS_T3_AUDIT_ROOT에 확인할 Git 저장소 경로를 지정하세요.','Set BOTTALKS_T3_AUDIT_ROOT on the server to the Git checkout to inspect.')))
      return
    }
    body.append(muted(tr('서버에 지정한 로컬 저장소에서 HEAD와 비교한 변경 통계와 점검 항목을 읽습니다. 파일은 수정하지 않습니다.','Reads tracked changes against HEAD in the configured local checkout. No files are modified.')),
      button(tr('감사 실행','Run audit'),() => load('audit'),'dc-primary'))
    if (!data) return
    body.append(heading('HEAD · ' + data.head),metrics([
      [tr('추가 줄','Added lines'),'+' + number(data.added)],
      [tr('삭제 줄','Removed lines'),'−' + number(data.removed)],
      [tr('미추적 파일','Untracked'),number(data.untracked)],
    ]))
    const findings = group()
    for (const entry of data.findings) {
      const warn = entry.level === 'warn'
      findings.append(row(badge(warn ? tr('확인 필요','Check') : tr('안내','Info'),warn ? 'dc-warn' : ''),el('div','dc-info',entry.message)))
    }
    if (data.findings.length) body.append(findings)
    body.append(heading(tr('추적 파일 변경','Tracked files')))
    if (!data.files.length) body.append(empty(tr('추적 파일에 변경 사항이 없습니다.','No tracked changes.')))
    else {
      const files = group()
      for (const file of data.files) {
        files.append(row(el('code','dc-info',file.path),el('span','','+' + number(file.added) + '  −' + number(file.removed))))
      }
      body.append(files)
    }
  }
  function pilot() {
    const {report,words,body,unitCost} = session
    const allowed = report.improveEnabled && report.mode === 'write'
    body.append(muted(allowed ? tr('제안 한 건을 승인하면 별도 T3 작업 폴더를 요청합니다. 최종 검토와 배포는 별개입니다.','Approve one proposal to request an isolated T3 workspace. Deployment is separate.')
      : tr('실행하려면 서버의 BOTTALKS_T3_IMPROVE와 BOTTALKS_T3_WRITE를 1로 설정하고 T3 실행 권한을 연결하세요.','Enable BOTTALKS_T3_IMPROVE and BOTTALKS_T3_WRITE and connect a supervised T3 session.')))
    const total = report.improvement
    if (total?.attempts) body.append(metrics([[tr('시도','Attempts'),number(total.attempts)],
      ...['fixed','regressed','unsolved'].map(key => [words[key],number(total[key])])]))
    const list = group()
    const running = []
    for (const task of report.tasks) {
      const {room,n,pilot:r,proposal:p} = task
      const inUse = e => e.decision === 'approved' && e.effect
      const apply = e => button(tr('적용함','In use'),() => {
        const scope = tr('승인한 변경을 지금 적용했나요? 이전에 나온 같은 문제는 재발로 세지 않습니다. 봇톡스가 대신 적용하지는 않습니다.','Is the approved change in use now? Earlier faults no longer count as a relapse. BotTalks does not deploy it.')
        if (confirm(label(task) + ' · ' + e.request.slice(0,8) + '\n\n' + scope)) load('applied',{room,n,request:e.request,unitCost})
      })
      if (r?.status === 'unreadable') {
        list.append(row(info(label(task),tr('개선 작업 기록을 읽지 못했습니다. T3에 진행 중인 작업이 남아 있을 수 있으니 먼저 확인하세요.','The improvement record cannot be read. A task may still be running in T3, so look there first.')),jump(task),
          button(tr('기록 지우기','Delete record'),() => {
            const scope = tr('이 원글의 개선 작업 기록을 지울까요? 지난 시도 기록도 함께 사라지며 되돌릴 수 없습니다. T3 작업은 취소되지 않습니다.','Delete the improvement record of this message? Its earlier attempts go too, and this cannot be undone. No T3 task is cancelled.')
            if (confirm(label(task) + '\n\n' + scope)) load('close',{room,n,request:r.status,unitCost})
          })))
        continue
      }
      if (r) {
        const closed = r.decision === 'rejected' && r.status !== 'done'
        const section = info(label(task) + ' · ' + r.title,(closed ? words.closed : words[r.status]) + ' · ' + when(r.checkedAt || r.started))
        const item = row(section)
        const ext = r.url ? inT3(r.url) : null
        if (ext) item.append(ext)
        section.append(muted('BotTalks · ' + r.request.slice(0,8)))
        if (r.status === 'starting' && !closed) section.append(muted(tr('실행 여부가 불확실해 다시 시작하지 않습니다. 기존 요청을 확인하세요.','Launch uncertain. Check the existing request.')))
        if (r.status === 'done') {
          const verdict = r.verified == null ? tr('원글에서 해당 동작을 확인한 뒤 결과 확인을 누르세요.','Observe this action in the source and check again.')
            : r.verified ? tr('지금은 T3가 정상으로 답합니다. 별도 폴더의 변경이 적용됐다는 뜻은 아닙니다.','T3 answers now. This does not mean that the change is in use.') : tr('동작 확인 실패','Observation failed')
          section.append(muted(verdict),muted(tr('이전 P95 ','Prior P95 ') + ms(r.beforeMs) + tr(' · 확인 ',' · Checks: ') + number(r.samples || 1) + tr('회, 가장 느린 응답 ',', slowest ') + ms(r.afterMs)))
          if (r.effect) item.append(badge(words[r.effect],r.effect === 'fixed' ? '' : 'dc-warn'))
          if (inUse(r)) {
            section.append(muted(r.applied ? tr('적용한 때 ','In use since ') + when(r.applied)
              : tr('변경을 승인한 뒤에 적용했다면 적용함을 누르세요. 그때부터 재발을 셉니다.','If the change went into use after the approval, press In use. Relapses count from then.')))
            item.append(apply(r))
          }
          item.append(badge(words[r.decision]),button(tr('승인 관리','Approvals'),()=>navigate('approvals',{room,n,improvement:true})))
        }
        const inspect = () => load('inspect',{room,n,request:r.request,unitCost})
        if (!['approved','rejected'].includes(r.decision)) {
          item.append(button(tr('결과 확인','Check result'),inspect))
          if (r.status !== 'done') item.append(button(tr('추적 종료','Stop tracking'),()=>{
            const scope = tr('이 개선 작업의 추적을 끝낼까요? T3에서 시작된 작업은 취소되지 않습니다. 필요하면 T3에서 직접 중단하세요.','Stop tracking this run? A task already started in T3 is not cancelled. Stop it in T3 if needed.')
            if (confirm(label(task) + ' · ' + r.request.slice(0,8) + '\n\n' + scope)) load('close',{room,n,request:r.request,unitCost})
          }))
        }
        if (['running','needs_input','unknown'].includes(r.status) && !closed) running.push({at:r.checkedAt,request:r.request,inspect})
        if (r.past?.length) section.append(fold('past ' + label(task),
          tr('지난 시도 ','Earlier attempts: ') + number(r.past.length) + tr('건','') + (r.attempts - 1 > r.past.length ? tr(' · 전체 ',' of ') + number(r.attempts - 1) + tr('건 중 최근','') : ''),
          ...r.past.map(e => {
            const ext = e.url ? inT3(e.url) : null
            return el('div','',[when(e.started),e.title,words[e.effect] || words[e.decision],ms(e.beforeMs) + ' → ' + ms(e.afterMs)].join(' · '),
              ...(ext ? [' · ',ext] : []),...(inUse(e) ? [' · ',apply(e)] : []))
          })))
        item.append(jump(task))
        list.append(item)
      }
      for (const h of task.held || []) {
        const item = row(info(label(task) + ' · ' + h.title,number(h.attempts) + tr('번 시도했지만 해결되지 않아 제안을 멈췄습니다. 지난 시도를 T3에서 살펴보세요.',' attempts did not solve it, so there are no more proposals. Look at the earlier attempts in T3.')),badge(tr('사람 확인 필요','Needs a person'),'dc-warn'),jump(task))
        if (allowed) item.append(button(tr('다시 시도 허용','Allow more attempts'),() => {
          const scope = tr('이 문제의 개선 제안을 다시 허용할까요? 최대 3번 더 제안하며, 시작할 때마다 따로 승인해야 합니다.','Allow proposals for this problem again? Up to 3 more, and each one needs your approval.')
          if (confirm([label(task) + ' · ' + h.title,scope].join('\n\n'))) load('resume',{room,n,problem:h.problem,unitCost})
        }))
        list.append(item)
      }
      if (!p) continue
      const detail = info(label(task),p.title)
      if (p.attempt > 1) detail.append(muted(tr('같은 문제에 대한 시도 ','Attempt at this problem: ') + number(p.attempt) + tr('번째. 지난 결과를 지시문에 함께 보냅니다.','. The request includes how the earlier ones ended.')))
      detail.append(fold('prompt ' + label(task),tr('전송할 지시문','Request preview'),el('div','dc-prompt',p.prompt)))
      const others = (task.elsewhere || []).map(label).join(', ')
      const left = r?.decision === 'rejected' && ['running','needs_input','unknown'].includes(r.status)
      const doubles = [others && tr('같은 문제를 이미 처리 중인 원글: ','Already working on this problem: ') + others + '.',
        left && tr('추적을 끝낸 이전 작업이 T3에서 계속되고 있을 수 있습니다.','The earlier job that you stopped tracking may still run in T3.')].filter(Boolean)
      const twice = doubles.length ? [...doubles,tr('함께 시작하면 비용이 또 듭니다.','Another job costs again.')].join(' ') : ''
      if (twice) detail.append(muted(twice))
      const item = row(detail,jump(task))
      if (allowed) item.append(button(tr('승인 후 실행','Approve and run'),()=>{
        const scope = tr('이 지시문으로 T3 작업 한 건을 시작할까요? AI 사용료가 발생할 수 있습니다.','Start one T3 job? Provider fees may apply.')
        if (confirm([report.project + ' · ' + label(task),p.prompt,...(twice ? [twice] : []),scope].join('\n\n'))) {
          load('improve',{room,n,proposal:p.id,confirm:true,unitCost})
        }
      },'dc-primary'))
      list.append(item)
    }
    if (running.length && report.mode !== 'offline') {
      const s = session
      // One at a time, in turn, so that one without an answer does not keep the others waiting.
      const wait = () => { s.timer = setTimeout(() => {
        if (document.hidden || !navigator.onLine) return wait()
        const next = running.sort((a,b)=>s.asked.indexOf(a.request)-s.asked.indexOf(b.request) || a.at-b.at)[0]
        s.asked = [...s.asked.filter(id => id !== next.request),next.request]
        next.inspect()
      },Math.min(7000 * 2 ** s.misses,60000)) }
      s.watch = wait
      wait()
      body.append(muted(tr('이 화면에서 진행 중이거나 T3에서 확인이 필요한 작업을 7초마다 한 건씩 확인합니다. 오류가 나면 간격을 늘려 계속 확인합니다.','One open task is checked every 7 seconds here, and less often after an error.')))
    }
    body.append(list.childElementCount ? list : empty(tr('현재 제안이나 실행 이력이 없습니다.','No suggestions or runs yet.')))
  }
  function approvals() {
    const {body,report,words,filter,unitCost} = session
    const list = group()
    const scope = tr('마지막으로 확인한 완료 작업에 대해 봇톡스 내부에만 기록합니다. GitHub 승인, 배포, T3 실행은 진행하지 않습니다.','Only records a decision in BotTalks for the last observed completed run. No GitHub approval, deployment or T3 execution occurs.')
    body.append(muted(scope))
    if (filter !== 'all') body.append(button(tr('전체 보기','Show all'),() => navigate('approvals')))
    const decisions = {
      reviewed:tr('검토 완료','Mark reviewed'), approved:tr('승인','Approve'),
      rejected:tr('거절','Reject'), reset:tr('검토 대기로 되돌리기','Reset to pending'),
    }
    const pilots = report.tasks.filter(t=>t.pilot).map(t=>({...t,...t.pilot,improvement:true}))
    for (const task of [...report.tasks,...pilots].filter(isDone)) {
      if (filter !== 'all' && !!filter.improvement !== !!task.improvement) continue
      if (filter !== 'all' && (filter.room !== task.room || filter.n !== task.n)) continue
      const {room,n,revision} = task
      const current = decision(task)
      const item = row(info(label(task) + (task.improvement ? tr(' · 개선 작업 ',' · Improvement ') + task.request.slice(0,8) : ''),when(task.decidedAt || task.checkedAt)),badge(words[current]),jump(task))
      if (!revision) {
        item.append(muted(tr('원글 열기 후 개발 탭에서 작업 상태를 새로고침해야 검토할 수 있습니다.','Open the message and refresh task status in Develop before reviewing.')))
        list.append(item)
        continue
      }
      if (task.improvement && !task.verified) item.append(muted(tr('자율 개선에서 동작 확인 필요','Check the result in Improvements first')))
      if (isBlocked(task)) item.append(muted(task.improvement ? tr('마지막 확인 뒤에 같은 문제가 나왔습니다. 자율 개선에서 결과 확인을 다시 누르세요.','The same problem was seen after the last check. Check the result again in Improvements.')
        : tr('미해결 반복 실패로 승인 보류','Resolve failing checks before approval')))
      const github = current === 'pending' && session.preview?.revision === revision ? session.preview.data : task.github
      if (report.githubRequired && current === 'pending') {
        const field = el('input')
        field.type = 'number'
        field.min = 1
        field.required = true
        field.value = github?.number || ''
        const form = el('form','dc-row',el('label','dc-info','GitHub PR #',field),el('button','',tr('GitHub 확인','Check GitHub')))
        form.onsubmit = e => {
          e.preventDefault()
          session.previewFor = revision
          load('github',{number:field.valueAsNumber})
        }
        item.append(form)
      }
      if (github) {
        const link = el('a','',github.repo + ' #' + github.number + ' · ' + github.head.slice(0,10))
        link.href = 'https://github.com/' + github.repo + '/pull/' + github.number
        link.target = '_blank'
        link.rel = 'noopener noreferrer'
        const votes = github.reviewers.map((name,i) => name + (github.votes[i] ? ' ✓' : ' —')).join(' · ')
        item.append(el('div','dc-info',link,muted(votes),muted(github.blocked ? tr('변경 요청 있음','Changes requested') : tr('확인 시점의 리뷰 · 승인 전 재확인','Snapshot · rechecked before approval'))))
      }
      const options = current === 'pending' ? ['reviewed','rejected'] : current === 'reviewed' ? ['approved','rejected','reset'] : ['reset']
      for (const next of options) {
        if (task.improvement && !task.verified && ['reviewed','approved'].includes(next)) continue
        if (report.githubRequired && next === 'reviewed' && (!github || github.blocked || !github.votes.every(Boolean))) continue
        if (next === 'approved' && isBlocked(task)) continue
        item.append(button(decisions[next],() => {
          const ref = github ? ' · ' + github.repo + ' #' + github.number + ' @ ' + github.head : ''
          if (confirm(label(task) + (task.improvement ? ' · T3 ' + task.request.slice(0,8) : '') + ref + ' · ' + decisions[next] + '?\n\n' + scope)) {
            load('review',{room,n,revision,improvement:!!task.improvement,decision:next,unitCost,github:next==='reviewed' ? github : undefined})
          }
        },next === 'approved' || next === 'reviewed' ? 'dc-primary' : ''))
      }
      list.append(item)
    }
    body.append(list.childElementCount ? list : empty(tr('완료된 작업이 없습니다. 원글의 개발 탭에서 작업 상태를 새로고침하세요.','No completed task here. Refresh task status in the original message’s Develop tab.')))
  }
  return {open,close}
}
