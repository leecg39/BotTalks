function createNoteComposer({ $, E, language, report, media, links }) {
  const copy = {
    ko: { attach: '사진·영상 첨부', remove: name => name + ' 제거', format: '지원되는 사진과 영상은 파일당 25MB까지 첨부할 수 있어요.', count: '한 메모에 사진과 영상을 최대 10개 첨부할 수 있어요.' },
    en: { attach: 'Attach photos or videos', remove: name => 'Remove ' + name, format: 'Supported photos and videos can be up to 25 MB each.', count: 'You can attach up to 10 photos and videos per note.' },
  }
  const L = () => copy[language()] || window.botLocales?.messages[language()]?.composer || copy.en
  const textarea = $('note-text')
  const fileInput = $('note-file')
  const fileList = $('note-files')
  const previews = new Map()
  let files = []

  function drawFiles() {
    fileList.hidden = !files.length
    fileList.replaceChildren(...files.map(file => {
      const item = E('span', 'chip')
      const remove = E('button', 'cx', '×')
      remove.type = 'button'
      remove.ariaLabel = L().remove(file.name)
      remove.onclick = () => { files = files.filter(item => item !== file); drawFiles() }
      item.append(E('span', 'cn', file.name), remove)
      return item
    }))
  }

  function addFiles(list) {
    let message = ''
    for (const file of list) {
      if (!selfChatMedia.accepts(file)) { message = L().format; continue }
      if (files.length >= selfChatMedia.maxFiles) { message = L().count; break }
      files = [...files, file]
    }
    report(message)
    drawFiles()
  }

  $('note-attach').onclick = () => fileInput.click()
  fileInput.onchange = () => { addFiles(fileInput.files); fileInput.value = '' }
  textarea.addEventListener('paste', event => {
    const files = [...(event.clipboardData?.files || [])]
    if (files.length) { event.preventDefault(); addFiles(files) }
  })
  if (links) {
    textarea.addEventListener('paste', () => setTimeout(() => links.draft(textarea.value), 0))
    textarea.addEventListener('input', () => links.clearIfChanged(textarea.value))
  }

  function addText(bubble, value) {
    let end = 0
    const found = findNoteLinks(value)
    for (const { url, label, start } of found) {
      const link = E('a', '', label)
      link.href = url
      link.target = '_blank'
      link.rel = 'noopener noreferrer'
      bubble.append(value.slice(end, start), link)
      end = start + label.length
    }
    bubble.append(value.slice(end))
    if (found.length) links?.insert(bubble, found[0].url)
  }

  function attachPreviews(bubble, note) {
    const items = note.attachments || note.files || []
    if (!items.length) return
    const container = E('div', 'note-media')
    items.forEach(({ name, media: remote }, index) => {
      const video = selfChatMedia.isVideo(name)
      const element = E(video ? 'video' : 'img')
      if (video) { element.controls = true; element.playsInline = true; element.preload = 'metadata'; element.ariaLabel = name }
      else { element.alt = name; element.loading = 'lazy' }
      const figure = E('figure')
      figure.append(element, E('figcaption', '', name))
      container.append(figure)
      if (remote) {
        media(remote, element)
      } else {
        const key = note.id + ':' + index
        if (!previews.has(key)) previews.set(key, URL.createObjectURL(items[index]))
        element.src = previews.get(key)
      }
    })
    bubble.append(container)
  }

  function releasePreviews(pending) {
    const keep = new Set(pending.flatMap(note => (note.files || []).map((_, index) => note.id + ':' + index)))
    for (const [key, url] of previews) {
      if (keep.has(key)) continue
      URL.revokeObjectURL(url)
      previews.delete(key)
    }
  }

  function labels() {
    const l = L()
    $('note-attach').title = $('note-attach').ariaLabel = l.attach
    drawFiles()
  }

  return {
    addText, attachPreviews, releasePreviews, labels,
    get files() { return files },
    clear: saved => { files = files.filter(file => !saved.includes(file)); drawFiles(); links?.clearIfChanged(textarea.value) },
  }
}
