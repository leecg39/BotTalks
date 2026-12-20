// Lightweight Agentation-style visual UI feedback toolbar (zero dependencies).
(() => {
  if (window.__bottalksAgentationLoaded) return
  window.__bottalksAgentationLoaded = true

  const STORAGE_KEY = 'bottalks.agentation.v1'
  const ROOT_ID = 'bt-agentation-host'

  let annotations = load()
  let expanded = false
  let picking = false
  let showPins = true
  let hoveredEl = null
  let activePopover = null

  function load() {
    try {
      const raw = localStorage.getItem(STORAGE_KEY)
      const parsed = raw ? JSON.parse(raw) : []
      return Array.isArray(parsed) ? parsed : []
    } catch {
      return []
    }
  }

  function save() {
    try { localStorage.setItem(STORAGE_KEY, JSON.stringify(annotations)) } catch {}
  }

  // Browser translation can rewrite <html lang> after the app has loaded.
  const feedbackLabels = () => {
    const code = document.getElementById('language')?.value
    return (window.botLocales.messages[code] || window.botLocales.messages.en).feedback
  }

  function buildSelector(el) {
    if (!el || el.nodeType !== 1) return ''
    if (el.id) return '#' + CSS.escape(el.id)
    const parts = []
    let cur = el
    while (cur && cur.nodeType === 1 && cur !== document.body && parts.length < 4) {
      let part = cur.tagName.toLowerCase()
      if (cur.id) {
        parts.unshift('#' + CSS.escape(cur.id))
        break
      }
      const cls = [...cur.classList]
        .filter(c => c && !/^(on|active|hover|open|busy|dropping)$/.test(c))
        .slice(0, 2)
      if (cls.length) part += '.' + cls.map(c => CSS.escape(c)).join('.')
      const parent = cur.parentElement
      if (parent) {
        const sameTag = [...parent.children].filter(child => child.tagName === cur.tagName)
        if (sameTag.length > 1) {
          part += `:nth-of-type(${sameTag.indexOf(cur) + 1})`
        }
      }
      parts.unshift(part)
      cur = parent
    }
    return parts.join(' > ')
  }

  function describeElement(el) {
    const tag = el.tagName.toLowerCase()
    const id = el.id ? '#' + el.id : ''
    const cls = el.classList.length ? '.' + [...el.classList].slice(0, 2).join('.') : ''
    const label = el.getAttribute('aria-label') || el.getAttribute('title') || ''
    const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 60)
    return {
      shortName: `${tag}${id || cls}`,
      selector: buildSelector(el),
      label,
      text,
    }
  }

  function formatMarkdown() {
    const theme = document.documentElement.dataset.theme || 'white'
    const lines = [
      `## ${feedbackLabels().title} (${location.origin}${location.pathname})`,
      `- Viewport: ${window.innerWidth}×${window.innerHeight} · Theme: ${theme}`,
      '',
    ]
    annotations.forEach((item, idx) => {
      lines.push(`### ${idx + 1}. ${item.shortName}`)
      lines.push(`- **Selector**: \`${item.selector}\``)
      if (item.label) lines.push(`- **Label**: ${item.label}`)
      if (item.text) lines.push(`- **Text**: "${item.text}"`)
      lines.push(`- **Position**: (${Math.round(item.rect.left)}, ${Math.round(item.rect.top)}) ${Math.round(item.rect.width)}×${Math.round(item.rect.height)}px`)
      lines.push(`- **Feedback**: ${item.comment}`)
      lines.push('')
    })
    return lines.join('\n').trim()
  }

  // Host + Shadow DOM for total CSS isolation
  const host = document.createElement('div')
  host.id = ROOT_ID
  host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483000;'
  const shadow = host.attachShadow({ mode: 'open' })

  shadow.innerHTML = `
    <style>
      :host {
        --ag-bg: #18181b;
        --ag-fg: #fafafa;
        --ag-mut: #a1a1aa;
        --ag-line: rgba(255,255,255,0.14);
        --ag-acc: #6366f1;
        --ag-acc-soft: rgba(99,102,241,0.16);
        --ag-danger: #ef4444;
        --ag-shadow: 0 12px 32px rgba(0,0,0,0.34);
        font-family: -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", Pretendard, sans-serif;
        font-size: 13px;
        line-height: 1.45;
      }
      * { box-sizing: border-box; }
      button, textarea { font: inherit; color: inherit; }
      button { cursor: pointer; border: 0; background: none; padding: 0; }
      .highlight {
        position: fixed;
        pointer-events: none;
        border: 2px solid var(--ag-acc);
        background: var(--ag-acc-soft);
        border-radius: 6px;
        transition: all 60ms ease-out;
        display: none;
      }
      .highlight-tag {
        position: absolute;
        left: 0;
        top: -24px;
        background: var(--ag-acc);
        color: #fff;
        font-size: 11px;
        font-weight: 600;
        padding: 2px 7px;
        border-radius: 5px;
        white-space: nowrap;
        max-width: 280px;
        overflow: hidden;
        text-overflow: ellipsis;
        box-shadow: 0 4px 10px rgba(0,0,0,0.22);
      }
      .pins {
        position: fixed;
        inset: 0;
        pointer-events: none;
      }
      .pin {
        position: fixed;
        pointer-events: auto;
        width: 24px;
        height: 24px;
        margin-left: -12px;
        margin-top: -12px;
        border-radius: 999px;
        background: var(--ag-acc);
        color: #fff;
        font-size: 11px;
        font-weight: 700;
        display: grid;
        place-items: center;
        border: 2px solid #fff;
        box-shadow: 0 4px 12px rgba(0,0,0,0.3);
        transition: transform 120ms ease;
      }
      .pin:hover { transform: scale(1.14); }
      .dock {
        position: fixed;
        right: 18px;
        bottom: 18px;
        pointer-events: auto;
        display: flex;
        align-items: center;
        gap: 4px;
        padding: 5px;
        border-radius: 999px;
        background: var(--ag-bg);
        color: var(--ag-fg);
        border: 1px solid var(--ag-line);
        box-shadow: var(--ag-shadow);
      }
      .dock-btn {
        height: 34px;
        min-width: 34px;
        padding: 0 9px;
        border-radius: 999px;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        gap: 6px;
        font-size: 12px;
        font-weight: 600;
        color: var(--ag-fg);
        transition: background 120ms ease, color 120ms ease;
        white-space: nowrap;
      }
      .dock-btn:hover { background: rgba(255,255,255,0.1); }
      .dock-btn.active { background: var(--ag-acc); color: #fff; }
      .dock-btn.danger:hover { background: rgba(239,68,68,0.2); color: #fca5a5; }
      .dock-btn:disabled { opacity: 0.4; cursor: default; }
      .dock-btn svg { width: 15px; height: 15px; fill: none; stroke: currentColor; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; flex: none; }
      .badge {
        min-width: 18px;
        height: 18px;
        padding: 0 5px;
        border-radius: 999px;
        background: var(--ag-acc);
        color: #fff;
        font-size: 11px;
        font-weight: 700;
        display: inline-grid;
        place-items: center;
      }
      .sep { width: 1px; height: 18px; background: var(--ag-line); margin: 0 2px; }
      .popover {
        position: fixed;
        pointer-events: auto;
        width: min(320px, calc(100vw - 24px));
        background: var(--ag-bg);
        color: var(--ag-fg);
        border: 1px solid var(--ag-line);
        border-radius: 14px;
        padding: 12px;
        box-shadow: var(--ag-shadow);
        display: none;
        flex-direction: column;
        gap: 8px;
      }
      .popover.open { display: flex; }
      .pop-head {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }
      .pop-target {
        font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
        font-size: 11px;
        color: #a5b4fc;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
      .pop-close {
        width: 24px;
        height: 24px;
        border-radius: 6px;
        display: grid;
        place-items: center;
        color: var(--ag-mut);
      }
      .pop-close:hover { background: rgba(255,255,255,0.1); color: #fff; }
      .pop-input {
        width: 100%;
        min-height: 76px;
        resize: vertical;
        border: 1px solid var(--ag-line);
        border-radius: 9px;
        background: rgba(255,255,255,0.06);
        color: #fff;
        padding: 8px 10px;
        outline: none;
      }
      .pop-input:focus { border-color: var(--ag-acc); }
      .pop-foot {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 6px;
      }
      .pop-actions { display: flex; gap: 6px; margin-left: auto; }
      .btn-sm {
        height: 30px;
        padding: 0 11px;
        border-radius: 8px;
        font-size: 12px;
        font-weight: 600;
        background: rgba(255,255,255,0.1);
        color: #fff;
      }
      .btn-sm:hover { background: rgba(255,255,255,0.18); }
      .btn-sm.pri { background: var(--ag-acc); }
      .btn-sm.pri:hover { filter: brightness(1.08); }
      .btn-sm.del { background: transparent; color: #fca5a5; }
      .btn-sm.del:hover { background: rgba(239,68,68,0.2); }
      .toast {
        position: fixed;
        right: 18px;
        bottom: 66px;
        background: var(--ag-bg);
        color: #fff;
        border: 1px solid var(--ag-line);
        border-radius: 10px;
        padding: 7px 12px;
        font-size: 12px;
        font-weight: 600;
        box-shadow: var(--ag-shadow);
        opacity: 0;
        transform: translateY(6px);
        transition: opacity 160ms ease, transform 160ms ease;
        pointer-events: none;
      }
      .toast.show { opacity: 1; transform: translateY(0); }
    </style>
    <div class="highlight" id="hl"><span class="highlight-tag" id="hl-tag"></span></div>
    <div class="pins" id="pins"></div>
    <div class="popover" id="pop" role="dialog" aria-label="UI Feedback">
      <div class="pop-head">
        <span class="pop-target" id="pop-target"></span>
        <button class="pop-close" id="pop-close" type="button" aria-label="Close">✕</button>
      </div>
      <textarea class="pop-input" id="pop-input"></textarea>
      <div class="pop-foot">
        <button class="btn-sm del" id="pop-del" type="button" hidden></button>
        <div class="pop-actions">
          <button class="btn-sm" id="pop-cancel" type="button"></button>
          <button class="btn-sm pri" id="pop-save" type="button"></button>
        </div>
      </div>
    </div>
    <div class="toast" id="toast"></div>
    <div class="dock" id="dock"></div>
  `

  const hl = shadow.getElementById('hl')
  const hlTag = shadow.getElementById('hl-tag')
  const pinsEl = shadow.getElementById('pins')
  const pop = shadow.getElementById('pop')
  const popTarget = shadow.getElementById('pop-target')
  const popInput = shadow.getElementById('pop-input')
  const popDel = shadow.getElementById('pop-del')
  const popCancel = shadow.getElementById('pop-cancel')
  const popSave = shadow.getElementById('pop-save')
  const popClose = shadow.getElementById('pop-close')
  const toastEl = shadow.getElementById('toast')
  const dock = shadow.getElementById('dock')

  let toastTimer = null
  function notify(msg) {
    toastEl.textContent = msg
    toastEl.classList.add('show')
    clearTimeout(toastTimer)
    toastTimer = setTimeout(() => toastEl.classList.remove('show'), 1800)
  }

  function positionHighlight(el) {
    if (!el || !picking) {
      hl.style.display = 'none'
      return
    }
    const r = el.getBoundingClientRect()
    if (r.width === 0 && r.height === 0) {
      hl.style.display = 'none'
      return
    }
    hl.style.display = 'block'
    hl.style.left = r.left + 'px'
    hl.style.top = r.top + 'px'
    hl.style.width = r.width + 'px'
    hl.style.height = r.height + 'px'
    hlTag.textContent = describeElement(el).shortName
    hlTag.style.top = r.top < 28 ? `${r.height + 4}px` : '-24px'
  }

  function closePopover() {
    activePopover = null
    pop.classList.remove('open')
  }

  function openPopover({ id = null, targetEl = null, rect, info, comment = '' }) {
    activePopover = { id, targetEl, rect, info }
    popTarget.textContent = info.shortName
    popTarget.title = info.selector
    popInput.value = comment
    popInput.placeholder = feedbackLabels().placeholder
    popDel.textContent = feedbackLabels().del
    popDel.hidden = id == null
    popCancel.textContent = feedbackLabels().cancel
    popSave.textContent = id == null ? feedbackLabels().add : feedbackLabels().save

    pop.classList.add('open')
    const w = Math.min(320, window.innerWidth - 24)
    const h = 190
    const left = Math.max(12, Math.min(rect.left + rect.width / 2 - w / 2, window.innerWidth - w - 12))
    const below = rect.bottom + 12 + h <= window.innerHeight
    const top = below
      ? Math.max(12, rect.bottom + 12)
      : Math.max(12, Math.min(rect.top - h - 12, window.innerHeight - h - 12))
    pop.style.left = left + 'px'
    pop.style.top = top + 'px'
    requestAnimationFrame(() => popInput.focus())
  }

  function commitPopover() {
    if (!activePopover) return
    const comment = popInput.value.trim()
    if (!comment) {
      popInput.focus()
      return
    }
    if (activePopover.id != null) {
      const found = annotations.find(a => a.id === activePopover.id)
      if (found) found.comment = comment
    } else {
      annotations.push({
        id: Date.now().toString(36) + Math.random().toString(36).slice(2, 6),
        shortName: activePopover.info.shortName,
        selector: activePopover.info.selector,
        label: activePopover.info.label,
        text: activePopover.info.text,
        rect: {
          left: activePopover.rect.left,
          top: activePopover.rect.top,
          width: activePopover.rect.width,
          height: activePopover.rect.height,
        },
        comment,
      })
    }
    save()
    closePopover()
    renderPins()
    renderDock()
  }

  popSave.onclick = commitPopover
  popCancel.onclick = closePopover
  popClose.onclick = closePopover
  popDel.onclick = () => {
    if (!activePopover || activePopover.id == null) return
    annotations = annotations.filter(a => a.id !== activePopover.id)
    save()
    closePopover()
    renderPins()
    renderDock()
  }
  popInput.addEventListener('keydown', e => {
    if (e.key === 'Escape') { e.preventDefault(); closePopover() }
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') { e.preventDefault(); commitPopover() }
  })

  function renderPins() {
    pinsEl.innerHTML = ''
    if (!showPins) return
    annotations.forEach((item, idx) => {
      let rect = item.rect
      try {
        const live = document.querySelector(item.selector)
        if (live) {
          const r = live.getBoundingClientRect()
          if (r.width > 0 || r.height > 0) rect = r
        }
      } catch {}
      const pin = document.createElement('button')
      pin.type = 'button'
      pin.className = 'pin'
      pin.textContent = String(idx + 1)
      pin.title = `${item.shortName}: ${item.comment}`
      pin.style.left = Math.max(14, Math.min(rect.left + rect.width - 4, window.innerWidth - 14)) + 'px'
      pin.style.top = Math.max(14, Math.min(rect.top + 4, window.innerHeight - 14)) + 'px'
      pin.onclick = e => {
        e.stopPropagation()
        openPopover({
          id: item.id,
          rect,
          info: { shortName: item.shortName, selector: item.selector, label: item.label, text: item.text },
          comment: item.comment,
        })
      }
      pinsEl.appendChild(pin)
    })
  }

  function setPicking(next) {
    picking = next
    document.body.style.cursor = picking ? 'crosshair' : ''
    if (!picking) {
      hoveredEl = null
      hl.style.display = 'none'
    }
    renderDock()
  }

  async function copyFeedback() {
    if (!annotations.length) return
    const md = formatMarkdown()
    try {
      await navigator.clipboard.writeText(md)
      notify(feedbackLabels().copied(annotations.length))
    } catch {
      const ta = document.createElement('textarea')
      ta.value = md
      document.body.appendChild(ta)
      ta.select()
      document.execCommand('copy')
      ta.remove()
      notify(feedbackLabels().copied(annotations.length))
    }
  }

  function renderDock() {
    dock.innerHTML = ''
    dock.setAttribute('part', expanded ? 'toolbar' : 'launcher')
    const mk = (html, title, cls, onClick, disabled = false) => {
      const b = document.createElement('button')
      b.type = 'button'
      b.className = 'dock-btn' + (cls ? ' ' + cls : '')
      b.title = title
      b.setAttribute('aria-label', title)
      b.disabled = disabled
      b.innerHTML = html
      b.onclick = e => { e.stopPropagation(); onClick() }
      return b
    }

    if (!expanded) {
      const count = annotations.length ? `<span class="badge">${annotations.length}</span>` : ''
      dock.appendChild(mk(
        `<svg viewBox="0 0 24 24"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>${count}`,
        feedbackLabels().toolbar,
        '',
        () => { expanded = true; setPicking(true) }
      ))
      return
    }

    dock.appendChild(mk(
      `<svg viewBox="0 0 24 24"><path d="M4 4l7 17 2.5-7.5L21 11z"/></svg><span>${feedbackLabels().pick}</span>`,
      feedbackLabels().toggle,
      picking ? 'active' : '',
      () => setPicking(!picking)
    ))

    dock.appendChild(mk(
      showPins
        ? `<svg viewBox="0 0 24 24"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>`
        : `<svg viewBox="0 0 24 24"><path d="M9.9 4.2A10.9 10.9 0 0 1 12 4c6.5 0 10 8 10 8a18.5 18.5 0 0 1-2.2 3.2M6.6 6.6A18.5 18.5 0 0 0 2 12s3.5 8 10 8a10.6 10.6 0 0 0 5.4-1.6M2 2l20 20"/></svg>`,
      showPins ? feedbackLabels().hide : feedbackLabels().show,
      '',
      () => { showPins = !showPins; renderPins(); renderDock() }
    ))

    const sep = document.createElement('span')
    sep.className = 'sep'
    dock.appendChild(sep)

    const countBadge = annotations.length ? `<span class="badge">${annotations.length}</span>` : ''
    dock.appendChild(mk(
      `<svg viewBox="0 0 24 24"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg><span>${feedbackLabels().copy}</span>${countBadge}`,
      feedbackLabels().markdown,
      '',
      copyFeedback,
      !annotations.length
    ))

    if (annotations.length) {
      dock.appendChild(mk(
        `<svg viewBox="0 0 24 24"><path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14"/></svg>`,
        feedbackLabels().clear,
        'danger',
        () => {
          annotations = []
          save()
          closePopover()
          renderPins()
          renderDock()
          notify(feedbackLabels().cleared)
        }
      ))
    }

    dock.appendChild(mk(
      `<svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>`,
      feedbackLabels().collapse,
      '',
      () => { expanded = false; setPicking(false); closePopover(); renderDock() }
    ))
  }

  function isOwnEvent(e) {
    return e.composedPath().includes(host)
  }

  document.addEventListener('mousemove', e => {
    if (!picking || activePopover) return
    if (isOwnEvent(e)) {
      hl.style.display = 'none'
      return
    }
    const target = document.elementFromPoint(e.clientX, e.clientY)
    if (!target || target === host || host.contains(target)) return
    hoveredEl = target
    positionHighlight(target)
  }, true)

  document.addEventListener('click', e => {
    if (!picking) return
    if (isOwnEvent(e)) return
    e.preventDefault()
    e.stopPropagation()
    e.stopImmediatePropagation()
    const target = hoveredEl || document.elementFromPoint(e.clientX, e.clientY)
    if (!target || target === host) return
    const rect = target.getBoundingClientRect()
    const info = describeElement(target)
    positionHighlight(target)
    openPopover({ targetEl: target, rect, info })
  }, true)

  window.addEventListener('keydown', e => {
    if (e.altKey && !e.ctrlKey && !e.metaKey && e.code === 'KeyA') {
      e.preventDefault()
      if (!expanded) { expanded = true; setPicking(true) }
      else setPicking(!picking)
      return
    }
    if (e.key === 'Escape') {
      if (activePopover) { closePopover(); return }
      if (picking) setPicking(false)
    }
  })

  window.addEventListener('resize', () => {
    if (hoveredEl && picking) positionHighlight(hoveredEl)
    renderPins()
  })
  window.addEventListener('scroll', () => {
    if (hoveredEl && picking) positionHighlight(hoveredEl)
    renderPins()
  }, true)

  function mount() {
    if (!document.body || document.getElementById(ROOT_ID)) return
    const actions = document.querySelector('#sdlg .dh-actions')
    if (actions) {
      const feedback = document.createElement('button')
      feedback.className = 'cf-only ib'
      feedback.type = 'button'
      feedback.id = 'cf-feedback'
      feedback.title = feedback.ariaLabel = feedbackLabels().open
      feedback.innerHTML = '<svg viewBox="0 0 24 24" class="i" aria-hidden="true"><path d="M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>'
      feedback.onclick = () => {
        document.getElementById('sx').click()
        expanded = true
        setPicking(true)
      }
      actions.prepend(feedback)
      document.addEventListener('bottalks-language', () => {
        feedback.title = feedback.ariaLabel = feedbackLabels().open
        renderDock()
      })
    }
    document.body.appendChild(host)
    renderPins()
    renderDock()
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount)
  else mount()
})()
