// Shared by the notebook and its service worker. A write is confirmed only once IndexedDB commits it.
const selfChatOutbox = (() => {
  const syncTag = 'bottalks-self-chat-notes'
  let opening

  function database() {
    if (!opening) {
      opening = new Promise((resolve, reject) => {
        const request = indexedDB.open('bottalks-private-notes', 1)
        request.onupgradeneeded = () => request.result.createObjectStore('outbox', { keyPath: 'id' })
        request.onerror = () => reject(request.error)
        request.onsuccess = () => {
          const db = request.result
          db.onversionchange = () => { db.close(); opening = undefined }
          resolve(db)
        }
      }).catch(error => { opening = undefined; throw error })
    }
    return opening
  }

  async function transaction(mode, operation) {
    const db = await database()
    return new Promise((resolve, reject) => {
      const write = mode === 'readwrite'
      const tx = write ? db.transaction('outbox', mode, { durability: 'strict' }) : db.transaction('outbox', mode)
      const request = operation(tx.objectStore('outbox'))
      tx.oncomplete = () => resolve(request.result)
      tx.onabort = () => reject(tx.error || request.error || new Error('Could not store the note'))
    })
  }

  async function list(owner) {
    const rows = await transaction('readonly', store => store.getAll())
    return (owner ? rows.filter(row => row.owner === owner) : rows).sort((a, b) => a.at - b.at)
  }

  async function flush(rows, send, received = () => {}) {
    for (const { owner, id, text, at, files } of rows) {
      const result = await send({ id, text, at, ...(files?.length ? { files } : {}) }, owner)
      if (!Array.isArray(result?.notes) || !result.notes.some(note => note.id === id && note.text === text && (note.attachments?.length || 0) === (files?.length || 0))) {
        throw new Error('BotTalks did not confirm the note')
      }
      await transaction('readwrite', store => store.delete(id))
      received(result)
    }
  }

  return {
    syncTag,
    list,
    flush,
    enqueue: (owner, note) => transaction('readwrite', store => store.put({ ...note, owner })),
  }
})()
