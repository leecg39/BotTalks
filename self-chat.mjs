import fs from 'node:fs'
import path from 'node:path'

const FORMATS = new Set(['blog', 'threads', 'instagram'])
const NOTE_ID = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/

export function openSelfChat(home, bad, validMedia = () => false) {
  const file = path.join(home, 'self-chat.json')
  let state

  function read() {
    if (state) return state
    try {
      state = JSON.parse(fs.readFileSync(file, 'utf8'))
    } catch (error) {
      if (error.code !== 'ENOENT') throw bad('메모 기록을 읽지 못했습니다', 500)
      state = { version: 0, notes: [] }
    }
    return state
  }

  function save(notes) {
    const next = { version: read().version + 1, notes }
    const temp = file + '.tmp'
    try {
      fs.writeFileSync(temp, JSON.stringify(next), { mode: 0o600 })
      fs.renameSync(temp, file)
    } catch {
      throw bad('메모를 저장하지 못했습니다', 500)
    }
    state = next
    return state
  }

  function textOf(value, allowEmpty = false) {
    const text = typeof value === 'string' ? value.trim() : ''
    if ((!allowEmpty && !text) || text.length > 12000) throw bad('내용을 1~12,000자로 적어 주세요')
    return text
  }

  function attachmentsOf(value) {
    if (value === undefined) return []
    if (!Array.isArray(value) || value.length > 10) throw bad('첨부는 10개까지입니다')
    return value.map(item => {
      const { name, media } = item ?? {}
      if (typeof name !== 'string' || !name.trim() || typeof media !== 'string' || !validMedia(media)) {
        throw bad('사진 또는 영상 첨부를 확인해 주세요')
      }
      return { name: name.slice(0, 255), media }
    })
  }

  return function handleSelfChat(method, route, query, body) {
    const { version, notes } = read()
    if (method === 'GET' && !route.length) {
      return query.has('status') || query.get('since') === String(version) ? { version } : { version, notes }
    }
    if (method !== 'POST' || route.length !== 1) throw bad('없는 동작', 404)

    const { id } = body ?? {}
    if (typeof id !== 'string' || !NOTE_ID.test(id)) throw bad('잘못된 메모 ID입니다')
    const note = notes.find(item => item.id === id)

    if (route[0] === 'notes') {
      const attachments = attachmentsOf(body.attachments)
      const text = textOf(body.text, attachments.length > 0)
      if (note) {
        if (note.text !== text || JSON.stringify(note.attachments || []) !== JSON.stringify(attachments)) throw bad('이미 저장된 메모 ID입니다', 409)
        return { version, notes }
      }
      const now = Date.now()
      const at = Number.isSafeInteger(body.at) && body.at > 0 ? Math.min(body.at, now) : now
      return save([...notes, { id, text, at, drafts: {}, ...(attachments.length ? { attachments } : {}) }].sort((a, b) => a.at - b.at))
    }

    if (route[0] === 'drafts') {
      if (!note) throw bad('메모를 찾을 수 없습니다', 404)
      const { format, revision } = body
      if (!FORMATS.has(format)) throw bad('지원하지 않는 콘텐츠 형식입니다')
      const text = textOf(body.text)
      const prev = note.drafts[format]
      if (prev?.text === text) return { version, notes }
      const currentRevision = prev?.revision ?? 0
      if (revision !== currentRevision) throw bad('다른 기기에서 초안이 바뀌었습니다. 입력 내용을 복사한 뒤 다시 열어 주세요.', 409)
      const draft = { text, revision: currentRevision + 1 }
      const next = { ...note, drafts: { ...note.drafts, [format]: draft } }
      return save(notes.map(item => item === note ? next : item))
    }

    throw bad('없는 동작', 404)
  }
}
