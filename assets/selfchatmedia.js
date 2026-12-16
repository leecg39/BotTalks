// Private notes keep files in the outbox until the server confirms the entire note.
const selfChatMedia = (() => {
  const maxFiles = 10
  const maxSize = 25000000
  const supported = /\.(?:png|jpe?g|gif|webp|heic|mp4|mov|webm)$/i
  const accepts = file => file.size > 0 && file.size <= maxSize && supported.test(file.name)
  const isVideo = name => /\.(?:mp4|mov|webm)$/i.test(name)

  async function upload(file, post) {
    const id = Array.from(crypto.getRandomValues(new Uint8Array(8)), byte => byte.toString(16).padStart(2, '0')).join('')
    const chunkSize = 120 * 1024
    const n = Math.ceil(file.size / chunkSize)
    let result
    for (let i = 0; i < n; i++) {
      const chunk = new Uint8Array(await file.slice(i * chunkSize, (i + 1) * chunkSize).arrayBuffer())
      let binary = ''
      for (let offset = 0; offset < chunk.length; offset += 8192) {
        binary += String.fromCharCode(...chunk.subarray(offset, offset + 8192))
      }
      result = await post('upload', { id, i, n, name: file.name, b64: btoa(binary) })
    }
    if (!result?.media) throw new Error('BotTalks did not confirm the attachment')
    return { name: file.name, media: result.media }
  }

  async function submit({ files = [], ...note }, post) {
    if (!files.length) return post('self-chat/notes', note)
    const attachments = []
    for (const file of files) attachments.push(await upload(file, post))
    return post('self-chat/notes', { ...note, attachments })
  }

  return { accepts, isVideo, maxFiles, submit }
})()
