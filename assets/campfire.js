// Default channel layout. The ordinary message stream stays authoritative.
// A reply starts with a visible ↳ #N reference, also readable by older clients.
window.setupCampfire = function setupCampfire({ $, E, api, pn, tm, short, ko, current, toggleSet, closeSet, icon, refresh }) {
  const root = document.documentElement
  const active = () => root.classList.contains('campfire')
  const tr = (kr, en) => ko() ? kr : en
  const side = document.querySelector('.side')
  const main = document.querySelector('main')
  const toggle = $('campfire-toggle')
  const paths = {
    search: 'M17 17l4 4M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0',
    thread: 'M5 16a8 8 0 1 1 4 3L3 21Z',
    chevron: 'm6 9 6 6 6-6',
    close: 'M5 5l14 14M19 5 5 19',
    settings: 'M3 7h3m4 0h11M3 17h11m4 0h3M6 5h4v4H6zM14 15h4v4h-4z',
    send: 'M12 20V4M5 11l7-7 7 7',
    smile: 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M8 14q4 5 8 0M9 9h.1m5.8 0h.1'
  }
  function svg(key) {
    const element = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
    element.setAttribute('viewBox', '0 0 24 24')
    element.setAttribute('class', 'i')
    element.setAttribute('aria-hidden', 'true')
    const path = document.createElementNS(element.namespaceURI, 'path')
    path.setAttribute('d', paths[key])
    element.append(path)
    return element
  }
  function button(cls, content, action) {
    const b = E('button', cls)
    b.type = 'button'
    b.append(content)
    b.onclick = action
    return b
  }
  function label(el, text) { el.title = el.ariaLabel = text }
  const search = E('label', 'cf-only cf-search')
  const filter = E('input')
  filter.type = 'search'
  search.append(svg('search'), filter, E('kbd', '', '⌘K'))
  $('rooms-heading').before(search)
  const roster = E('div', 'cf-only cf-roster')
  const accountTitle = E('b')
  const settings = button('cf-only cf-account', E('span', 'cf-mark', 'B'), toggleSet)
  settings.append(accountTitle, svg('settings'))
  side.append(roster, settings)

  const input = $('text')
  const mention = button('cf-only ib cf-at', '@', () => {
    const space = input.selectionStart && !/\s$/.test(input.value.slice(0, input.selectionStart))
    insert(space ? ' @' : '@')
  })
  const faces = E('div', 'cf-only cf-emojis')
  faces.hidden = true
  const emoji = button('cf-only ib cf-face', svg('smile'), () => {
    faces.hidden = !faces.hidden
    emoji.setAttribute('aria-expanded', String(!faces.hidden))
  })
  for (const item of ['👍','✅','👀','👏','💡','🎉','🙂','❤️']) {
    faces.append(button('ib', item, () => { hideEmoji(); insert(item) }))
  }
  function insert(text) {
    input.setRangeText(text, input.selectionStart, input.selectionEnd, 'end')
    input.focus()
    input.dispatchEvent(new Event('input', { bubbles: true }))
  }
  function hideEmoji() { faces.hidden = true; emoji.setAttribute('aria-expanded', 'false') }
  $('attb').before(mention)
  $('attb').after(emoji)
  const shortcut = E('span','cf-only cf-enter')
  shortcut.setAttribute('aria-hidden','true')
  $('go').before(shortcut)
  $('say').append(faces)
  const pendingThreads = new Set()
  let previousLast = 0
  const threadButton = button('cf-only ib cf-thread-button', svg('thread'), () => {
    if (pendingThreads.size) pickThread([...pendingThreads].at(-1))
    else if (selected) closeThread()
    else if (latest) showThread(rows.has(lastViewed) ? lastViewed : latest, threadButton)
  })
  function activity() {
    threadButton.classList.toggle('cf-unseen', pendingThreads.size > 0)
    label(threadButton, pendingThreads.size
      ? tr('새 답글이 있는 스레드 열기', 'Open thread with new replies')
      : tr('스레드 열기 또는 닫기','Toggle thread'))
  }
  threadButton.hidden = true
  $('head').append(threadButton)
  const panel = E('aside', 'cf-only cf-thread')
  const panelHead = E('div', 'cf-panel-head')
  const threadTitle = E('b')
  const choose = button('cf-choose', threadTitle, () => setPicker(picker.hidden))
  choose.append(svg('chevron'))
  choose.setAttribute('aria-expanded', 'false')
  choose.setAttribute('aria-controls', 'cf-picker')
  const channel = E('small')
  const close = button('ib', svg('close'), () => closeThread(true))
  panelHead.append(choose, channel, close)
  const body = E('div', 'cf-thread-body')
  const picker = E('section', 'cf-picker')
  picker.id = 'cf-picker'
  picker.hidden = true
  const findThread = E('input')
  findThread.type = 'search'
  const searchThread = E('label', 'cf-find')
  searchThread.append(svg('search'), findThread)
  const filters = E('div', 'cf-filters')
  const all = button('', '', () => filterThreads(false))
  const answered = button('', '', () => filterThreads(true))
  filters.append(all, answered)
  const list = E('div', 'cf-choices')
  picker.append(searchThread, filters, list)
  const history = E('div', 'cf-history')
  history.tabIndex = 0
  const form = E('form', 'cf-reply')
  const notice = E('small')
  const draft = E('textarea')
  draft.setAttribute('aria-describedby','cf-reply-hint')
  notice.id = 'cf-reply-hint'
  const send = E('button', 'cf-post')
  send.type = 'submit'
  send.append(svg('send'))
  draft.rows = 2
  draft.maxLength = 10000
  form.append(notice, draft, send)
  body.append(history, form, picker)
  panel.append(panelHead, body)
  panel.hidden = true
  main.after(panel)
  const drafts = new Map()
  const sending = new Set()
  let selected = 0, latest = 0, lastViewed = 0, roomId = '', origin = null
  let repliesOnly = false
  let rows = new Map(), responses = new Map()
  const key = () => roomId + ':' + selected
  const mobile = matchMedia('(max-width: 999px)')
  function setPicker(open, focus = true) {
    picker.hidden = !open
    history.inert = form.inert = open
    choose.setAttribute('aria-expanded', String(open))
    if (open) {
      filterThreads(false)
      if (focus && !mobile.matches) findThread.focus()
    } else {
      findThread.value = ''
      list.replaceChildren()
      if (focus) choose.focus({ preventScroll:true })
    }
  }
  function filterThreads(only) {
    repliesOnly = only
    list.scrollTop = 0
    renderChoices()
  }
  function pickThread(n) {
    if (!rows.has(n) || current() !== roomId) return
    if (n !== selected) showThread(n, threadButton, false)
    else setPicker(false, false)
    choose.focus({ preventScroll:true })
    rows.get(n).node.scrollIntoView({ block:'nearest' })
  }
  function renderChoices() {
    if (picker.hidden) return
    const query = findThread.value.trim().toLowerCase()
    const matches = row => row.author.toLowerCase().includes(query) || row.m.text.toLowerCase().includes(query)
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset.n : null
    const choices = []
    const position = list.scrollTop
    let withReplies = 0
    for (const [n, row] of rows) {
      const replies = responses.get(n)
      if (replies.length) withReplies++
      else if (repliesOnly) continue
      if (query && !('#' + n).includes(query) && !matches(row) && !replies.some(matches)) continue
      choices.push({ n, row, count:replies.length, last:replies.at(-1)?.m || row.m })
    }
    all.textContent = tr('전체 ', 'All ') + rows.size
    answered.textContent = tr('답글 있음 ', 'With replies ') + withReplies
    all.setAttribute('aria-pressed', String(!repliesOnly))
    answered.setAttribute('aria-pressed', String(repliesOnly))
    choices.sort((a, b) => b.last.n - a.last.n)
    const items = document.createDocumentFragment()
    const today = new Date().toDateString()
    const shortDate = new Intl.DateTimeFormat(ko() ? 'ko-KR' : 'en-US', { month:'short', day:'numeric' })
    let restore
    for (const { n, row, count, last } of choices) {
      const item = button('cf-choice', avatar(row.person, row.author), () => pickThread(n))
      item.dataset.n = String(n)
      if (item.dataset.n === focused) restore = item
      if (n === selected) item.setAttribute('aria-current', 'true')
      const meta = E('span', 'cf-choice-meta')
      meta.append(E('b','',row.author))
      const date = new Date(last.at)
      if (last.at && Number.isFinite(date.getTime())) {
        const time = E('time','',date.toDateString() === today ? tm(last.at) : shortDate.format(date))
        time.dateTime = date.toISOString()
        time.title = date.toLocaleString(ko() ? 'ko-KR' : 'en-US')
        meta.append(time)
      }
      const preview = row.m.text.slice(0, 240).replace(/\*\*/g,'').replace(/\s+/g,' ').trim()
      const info = E('span','cf-choice-info')
      info.append(E('span','', '#' + n))
      if (count) info.append(E('span','cf-count', tr('답글 ' + count + '개', 'Replies · ' + count)))
      if (pendingThreads.has(n)) info.append(E('span','cf-count',tr('새 답글','New')))
      if ((n === selected ? draft.value : drafts.get(roomId + ':' + n))?.trim()) {
        info.append(E('span','cf-drafting',tr('작성 중','Draft')))
      }
      if (n === selected) info.append(E('span','cf-viewing',tr('보는 중','Current')))
      item.append(meta, E('span','cf-preview',preview), info)
      items.append(item)
    }
    if (!choices.length) {
      const empty = query ? tr('검색 결과가 없습니다.', 'No matching threads.') : tr('아직 답글이 있는 글이 없습니다.', 'No replies yet.')
      items.append(E('p','cf-no-results',empty))
    }
    list.replaceChildren(items)
    list.scrollTop = position
    if (focused) (restore || findThread).focus()
  }
  findThread.oninput = () => filterThreads(repliesOnly)
  picker.onkeydown = e => {
    if (e.isComposing) return
    if (e.key === 'Enter' && e.target === findThread) {
      e.preventDefault()
      list.querySelector('button')?.click()
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    e.preventDefault()
    const item = e.target.closest('.cf-choice')
    if (e.key === 'ArrowDown') (item ? item.nextElementSibling : list.querySelector('button'))?.focus()
    else (item?.previousElementSibling || findThread).focus()
  }
  function setOverlay() {
    const covered = mobile.matches && !!selected
    main.inert = side.inert = covered
    if (covered) {
      panel.setAttribute('role', 'dialog')
      panel.setAttribute('aria-modal', 'true')
    } else {
      panel.removeAttribute('role')
      panel.removeAttribute('aria-modal')
    }
  }
  mobile.addEventListener('change', setOverlay)
  function closeThread(restore = false) {
    if (!selected) return
    if (!picker.hidden) setPicker(false, false)
    if (draft.value) drafts.set(key(), draft.value)
    else drafts.delete(key())
    rows.get(selected)?.node.classList.remove('cf-selected')
    selected = 0
    panel.hidden = true
    threadButton.setAttribute('aria-expanded', 'false')
    $('app').classList.remove('cf-open')
    setOverlay()
    if (restore) (origin?.isConnected ? origin : threadButton).focus()
    origin = null
    history.replaceChildren()
    draft.value = ''
  }
  function showThread(n, opener, focus = true) {
    if (!active() || !rows.has(n) || current() !== roomId) return
    closeSet()
    closeThread()
    selected = lastViewed = n
    pendingThreads.delete(n)
    rows.get(n).node.querySelector('.cf-link')?.classList.remove('cf-unseen')
    activity()
    origin = opener
    panel.hidden = false
    $('app').classList.add('cf-open')
    threadButton.setAttribute('aria-expanded','true')
    draft.value = drafts.get(key()) || ''
    renderThread(true)
    setOverlay()
    if (focus) choose.focus()
  }
  function leave() {
    closeThread()
    hideEmoji()
    rows.clear()
    responses.clear()
    roster.replaceChildren()
    roomId = ''
    latest = lastViewed = 0
    previousLast = 0
    pendingThreads.clear()
    activity()
    threadButton.hidden = true
  }
  function renderThread(first = false) {
    const entry = rows.get(selected)
    if (!entry) { closeThread(); return }
    entry.node.classList.add('cf-selected')
    channel.textContent = '# ' + $('title').textContent
    history.ariaLabel = tr(entry.author+'님의 스레드', 'Thread by '+entry.author)
    form.ariaLabel = tr('원글 #'+selected+'에 답글 쓰기', 'Reply to message #'+selected)
    const replies = responses.get(selected) || []
    const showEnd = history.scrollHeight - history.scrollTop - history.clientHeight < 50
    const pos = history.scrollTop
    function line(row) {
      const item = E('article', 'cf-item')
      const h = E('div', 'msg-name', row.author)
      if (row.m.at) h.append(E('time', '', tm(row.m.at)))
      const body = E('div', 'cf-copy')
      const content = row.m.text.replace(/^↳ #\d+\s/u, '')
      const parts = content.split(/\*\*([^*]+)\*\*/g)
      body.append(...parts.map((v,i) => i%2 ? E('strong','',v) : v))
      highlight(body)
      item.append(avatar(row.person, row.author), h, body)
      return item
    }
    history.replaceChildren(line(entry), E('small','cf-divider', tr('답글 ' + replies.length + '개', 'Replies · ' + replies.length)), ...replies.map(line))
    history.scrollTop = first ? 0 : showEnd ? history.scrollHeight : pos
    notice.textContent = '↳ #' + selected + tr(' · 방 전체에 전송됩니다. @로 지목하세요.', ' · Sent to the channel. Use @ to mention.')
    send.disabled = sending.has(key()) || !draft.value.trim()
    renderChoices()
  }
  draft.oninput = () => { send.disabled = sending.has(key()) || !draft.value.trim() }
  draft.onkeydown = e => {
    if (e.key === 'Enter' && !e.isComposing && !e.shiftKey) {
      e.preventDefault()
      form.requestSubmit()
    }
  }
  form.onsubmit = async e => {
    e.preventDefault()
    const id = roomId, n = selected, pending = key(), value = draft.value
    if (!n || !id || current() !== id || !value.trim() || sending.has(pending)) return
    sending.add(pending)
    send.disabled = true
    try {
      await api('rooms/' + id + '/tell', {text:'↳ #' + n + ' ' + value.trim()})
      if (drafts.get(pending) === value) drafts.delete(pending)
      if (pending === key() && draft.value === value) {
        draft.value = ''
        history.scrollTop = history.scrollHeight
      }
      if (current() === id) refresh()
    } catch (err) {
      if (pending === key()) notice.textContent = err.message
      else alert(err.message)
    } finally {
      sending.delete(pending)
      if (pending === key()) draft.oninput()
    }
  }
  function filterRooms() {
    const q = active() ? filter.value.trim().toLowerCase() : ''
    for (const row of $('rooms').querySelectorAll('.rw')) {
      row.hidden = !!q && !row.querySelector('b')?.textContent.toLowerCase().includes(q)
    }
  }
  filter.oninput = filterRooms
  function labels() {
    $('campfire-label').textContent = tr('Campfire · 채널형 화면', 'Campfire · Channel layout')
    filter.placeholder = filter.ariaLabel = tr('채널 검색','Search channels')
    accountTitle.textContent = tr('방 주인', 'Room owner')
    label(settings,tr('설정','Settings'))
    label(emoji,tr('이모지 입력','Insert emoji'))
    label(mention,tr('멘션','Mention'))
    panel.ariaLabel = tr('스레드','Thread')
    threadTitle.textContent = picker.ariaLabel = tr('스레드 선택','Select thread')
    findThread.placeholder = findThread.ariaLabel = tr('작성자, 원글, 답글 검색','Search authors, messages, replies')
    activity()
    label(close,tr('스레드 닫기','Close thread'))
    label(send,tr('답글 전송','Send reply'))
    draft.placeholder = draft.ariaLabel = tr('스레드에 답글 달기','Reply in thread')
    shortcut.replaceChildren(E('kbd','','↵'),tr('전송','Send'))
    if (active()) {
      $('go').replaceChildren(svg('send'))
      $('go').title = tr('전송 (Enter) · 줄바꿈 (Shift+Enter)', 'Send (Enter) · New line (Shift+Enter)')
      $('rooms-heading').textContent = tr('채널','Channels')
      $('brand-name').textContent = 'BotTalkS'
    } else {
      $('go').textContent = tr('전송','Send')
      $('go').removeAttribute('title')
    }
  }
  function highlight(node) {
    const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT)
    const textNodes = []
    while (walker.nextNode()) {
      const child = walker.currentNode
      if (child.data.includes('@') && !child.parentElement.closest('a,code,pre,button')) textNodes.push(child)
    }
    for (const child of textNodes) {
      const parts = child.data.split(/(?<![\p{L}\p{N}_.])(@[\p{L}\p{N}_.()\-]+)/gu)
      child.replaceWith(...parts.map((v,i)=>i%2 ? E('span','cf-mention',v) : v))
    }
  }
  function avatar(p, author) {
    if (p) {
      const pic = icon(p, author)
      if (pic.classList.contains('av')) return pic
    }
    const a = E('span','cf-mark',p ? [...author][0] || '?' : tr('주','M'))
    if (p) {
      const palette = ['#555dcf','#bf467f','#20825f','#b06313','#2c6dc0','#7953ba','#1a798b','#a45147']
      const known = ['grok','muse','pickle','dots','codex','claude'].indexOf(p.harness)
      const hash = Array.from(author).reduce((n,c)=>(n * 31 + c.codePointAt(0)) >>> 0,0)
      a.style.backgroundColor = palette[known < 0 ? hash % palette.length : known]
    }
    return a
  }
  function replySummary(launch, row, replies) {
    const last = replies.at(-1).m
    const authors = new Map()
    for (const reply of replies) authors.set(reply.m.by || reply.author, reply)
    const faces = E('span','cf-participants')
    faces.setAttribute('aria-hidden','true')
    for (const reply of [...authors.values()].slice(0,3)) faces.append(avatar(reply.person, reply.author))
    const count = tr('답글 '+replies.length+'개', 'Replies · '+replies.length)
    const names = [...authors.values()].map(item=>item.author)
    const participants = names.slice(0,2).join(', ') + (names.length > 2 ? tr(' 외',' and others') : '')
    const when = E('time','',last.at ? tm(last.at) : '')
    launch.classList.add('has-replies')
    launch.replaceChildren(faces, E('b','',count), E('span','cf-by',participants), when, svg('chevron'))
    if (pendingThreads.has(row.m.n)) launch.classList.add('cf-unseen')
    label(launch, [row.author, '#'+row.m.n, count, names.join(', '), when.textContent].join(' · '))
  }
  function timeline(r) {
    const entering = roomId !== r.id
    if (entering) leave()
    roomId = r.id
    rows = new Map()
    responses = new Map()
    latest = 0
    mention.hidden = r.kind !== 'chat'
    function decorate(node, m, p) {
      const mine = m.kind === 'owner'
      const author = mine ? tr('나','Me') : pn(p.name || m.from, p.machine)
      const av = !mine && node.firstElementChild?.classList.contains('av') ? node.firstElementChild : avatar(p,author)
      const time = node.querySelector('.message-time')
      const name = mine ? E('div','msg-name',author) : node.querySelector('.msg-name')
      name.append(E('small',mine?'cf-owner':'cf-role',mine?tr('방 주인','Owner'):tr('에이전트','Agent')))
      if (time) name.append(time)
      const bubble = node.querySelector('.bubble')
      if (mine) {
        node.className = 'msg cf-mine'
        const body = E('div','msg-content')
        body.append(name,bubble)
        node.replaceChildren(av, body)
      } else if (!node.querySelector('.profile-link')) node.firstElementChild.replaceWith(av)
      if (!bubble || !m.text) return
      highlight(bubble)
      if (r.kind !== 'chat' || !Number.isSafeInteger(m.n) || m.n <= 0) return
      const entry = {node, author, person:p, m}
      const n = Number(/^↳ #(\d+)\s/u.exec(m.text)?.[1])
      if (rows.has(n)) {
        responses.get(n).push(entry)
        // Keep rich replies in the timeline so embeds, links and actions still work.
        node.hidden = !bubble.querySelector('a,button,img,video,audio,pre,code,input')
        if (!entering && m.n > previousLast && selected !== n && !mine) pendingThreads.add(n)
        return
      }
      rows.set(m.n, entry)
      responses.set(m.n, [])
      latest = m.n
    }
    function update() {
      previousLast = r.messages.findLast(m => Number.isSafeInteger(m.n))?.n || 0
      for (const n of pendingThreads) if (!rows.has(n)) pendingThreads.delete(n)
      activity()
      // A day containing only folded replies must not leave an empty date separator.
      for (const day of $('log').querySelectorAll('.day')) {
        let next = day.nextElementSibling
        while (next?.hidden) next = next.nextElementSibling
        day.hidden = !next || next.matches('.day,.typing')
      }
      const roomName = $('title').textContent
      const destination = tr('# '+roomName+'에 메시지 보내기', 'Message # '+roomName)
      $('say').ariaLabel = input.ariaLabel = destination
      input.placeholder = destination
      const ppl = r.people.filter(p=>p.state!=='left')
      $('stack').replaceChildren(...ppl.slice(0,5).map(p=>avatar(p,pn(p.name,p.machine))))
      const typing = $('log').querySelector('.tstack')
      if (typing) {
        const ids = r.typing || (r.turn ? [r.turn] : [])
        const activePeople = ids.map(id=>ppl.find(p=>p.id===id)).filter(Boolean)
        typing.replaceChildren(...activePeople.slice(0,3).map(p=>avatar(p,pn(p.name,p.machine))))
      }
      roster.replaceChildren()
      const title=E('div','cf-roster-title',tr('에이전트','Agents'))
      title.append(E('span','',ppl.filter(p=>p.state==='joined').length+' / '+ppl.length))
      if (ppl.length) roster.append(title)
      for (const p of ppl) {
        const name = pn(p.name,p.machine)
        const b = button('cf-agent',avatar(p,name),()=>{
          if (!active() || current() !== r.id || r.kind !== 'chat') return
          insert((input.selectionStart && !/\s$/.test(input.value.slice(0,input.selectionStart)) ? ' ' : '') + '@'+short(p.name)+' ')
        })
        b.disabled = r.kind !== 'chat' || !['joined','invited'].includes(p.state)
        const status = p.error ? tr('오류','Error') : p.state === 'joined' ? tr('참여 중','Joined') : tr('대기','Waiting')
        b.append(E('span','cf-agent-name',name),E('small','',status))
        b.classList.toggle('joined',p.state==='joined'&&!p.error)
        label(b,name+' · '+status)
        roster.append(b)
      }
      let lastReply = 0
      for (const [n,row] of rows) {
        const replies = responses.get(n)
        const launch = button('cf-link', svg('thread'),()=>showThread(n,launch))
        if (replies.length) {
          replySummary(launch, row, replies)
          if (replies.at(-1).m.n > lastReply) {
            lastReply = replies.at(-1).m.n
            latest = n
          }
        } else label(launch,tr('스레드에 답글 달기','Reply in thread'))
        row.node.querySelector('.msg-content').append(launch)
      }
      threadButton.hidden = !rows.size
      if (selected) renderThread()
      else if (entering && latest && !mobile.matches && !$('app').classList.contains('set-open')) {
        // Open once per channel. Polling must not reopen a dismissed thread or take focus.
        showThread(latest, threadButton, false)
      }
    }
    return { decorate, update }
  }
  toggle.parentElement.hidden = false
  toggle.checked = active()
  toggle.onchange = () => {
    leave()
    root.classList.toggle('campfire', toggle.checked)
    try { localStorage.setItem('bottalks.layout', toggle.checked?'campfire':'classic') } catch {}
    filter.value = ''
    filterRooms()
    if (!toggle.checked) {
      input.ariaLabel = tr('메시지','Message')
      $('say').removeAttribute('aria-label')
      $('brand-name').textContent = '봇톡스(BotTalkS)'
      $('rooms-heading').textContent = tr('대화','Chats')
    }
    labels()
    refresh()
  }
  document.addEventListener('keydown',e=>{
    if (!active() || e.isComposing || document.querySelector('dialog[open]')) return
    if (e.key==='Escape') {
      if (!picker.hidden) { e.preventDefault(); setPicker(false) }
      else if (!faces.hidden) hideEmoji()
      else if (selected) closeThread(true)
      else if (e.target===filter) {filter.value='';filterRooms()}
    }
    if ((e.metaKey||e.ctrlKey) && e.key.toLowerCase()==='k' && !e.altKey && !side.inert && filter.getClientRects().length) {
      e.preventDefault()
      filter.focus()
      filter.select()
    }
  })
  document.addEventListener('click',e=>{if(!faces.hidden && !emoji.contains(e.target) && !faces.contains(e.target))hideEmoji()})
  labels()
  return {get active(){return active()}, labels, leave, filterRooms, timeline, closeThread}
}
