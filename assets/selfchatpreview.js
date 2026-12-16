function findNoteLinks(value) {
  const links = []
  for (const match of value.matchAll(/https?:\/\/[^\s<>"']+/gi)) {
    const label = match[0].replace(/[.,!?]+$/, '')
    try { links.push({ url: new URL(label).href, label, start: match.index }) } catch {}
  }
  return links
}

function createNoteLinkPreviews({ $, E, api, owner }) {
  const previewCache = new Map()
  const imageCache = new Map()
  const slots = new Map()
  const draftSlot = $('note-draft-preview')
  let draftURL = null

  async function preview(url) {
    if (!previewCache.has(url)) {
      if (previewCache.size >= 128) previewCache.delete(previewCache.keys().next().value)
      const pending = api('self-chat/link-preview', { url }, { signal: AbortSignal.timeout(9000) })
        .then(result => result.preview)
        .catch(() => { previewCache.delete(url); return null })
      previewCache.set(url, pending)
    }
    return previewCache.get(url)
  }

  async function image(key) {
    if (!imageCache.has(key)) {
      if (imageCache.size >= 24) {
        const oldest = imageCache.keys().next().value
        imageCache.get(oldest).then(src => { if (src) URL.revokeObjectURL(src) })
        imageCache.delete(oldest)
      }
      const pending = fetch('/api/self-chat/link-image/' + key, {
        headers: { 'x-agenttalk': owner }, signal: AbortSignal.timeout(9000),
      }).then(async response => response.ok ? URL.createObjectURL(await response.blob()) : null).catch(() => null)
      imageCache.set(key, pending)
    }
    return imageCache.get(key)
  }

  async function fill(slot, url, current) {
    const data = await preview(url)
    if (!data || !current()) return
    const card = E('a', 'note-link-preview')
    card.href = url
    card.target = '_blank'
    card.rel = 'noopener noreferrer'
    if (data.title) card.append(E('strong', '', data.title))
    if (data.description) card.append(E('span', '', data.description))
    card.append(E('span', '', data.site))
    slot.replaceChildren(card)
    slot.hidden = false
    if (data.imageKey) {
      const src = await image(data.imageKey)
      if (src && current()) {
        const thumbnail = E('img')
        thumbnail.alt = ''
        thumbnail.src = src
        card.prepend(thumbnail)
      }
    }
  }

  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (!entry.isIntersecting || !slots.has(entry.target)) continue
      const target = entry.target
      observer.unobserve(target)
      fill(target, slots.get(target), () => target.isConnected && slots.has(target))
    }
  }, { root: $('note-log') })

  function insert(bubble, url) {
    const slot = E('div')
    slots.set(slot, url)
    bubble.append(slot)
    observer.observe(slot)
  }

  function resetHistory() {
    for (const slot of slots.keys()) observer.unobserve(slot)
    slots.clear()
  }

  function draft(text) {
    const next = findNoteLinks(text)[0]?.url || null
    if (next === draftURL) return
    draftURL = next
    draftSlot.hidden = true
    draftSlot.replaceChildren()
    if (next) fill(draftSlot, next, () => draftURL === next)
  }

  function clearIfChanged(text) {
    if (!draftURL || findNoteLinks(text)[0]?.url === draftURL) return
    draftURL = null
    draftSlot.hidden = true
    draftSlot.replaceChildren()
  }

  return { insert, resetHistory, draft, clearIfChanged }
}
