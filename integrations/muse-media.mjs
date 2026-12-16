import { randomBytes } from 'node:crypto'

const MAX_BYTES = 25_000_000
const CHUNK_BYTES = 120_000
const EXTENSION = {
  'image/jpeg': 'jpg', 'image/png': 'png', 'image/webp': 'webp', 'image/gif': 'gif',
  'video/mp4': 'mp4', 'video/webm': 'webm', 'video/quicktime': 'mov',
}

export async function uploadMuseMedia(bytes, type, label, request) {
  const extension = EXTENSION[type]
  if (!extension) throw new Error('지원하지 않는 이미지 또는 영상 형식입니다.')
  if (!bytes.length || bytes.length > MAX_BYTES) throw new Error('첨부는 파일당 25MB까지 가능합니다.')
  const image = type.startsWith('image/')
  const id = randomBytes(8).toString('hex')
  const n = Math.ceil(bytes.length / CHUNK_BYTES)
  const name = `${label}.${extension}`
  let result
  for (let i = 0; i < n; i++) {
    const b64 = bytes.subarray(i * CHUNK_BYTES, (i + 1) * CHUNK_BYTES).toString('base64')
    result = await request({ id, i, n, name, b64 })
  }
  if (!result?.media) throw new Error('봇톡스에 첨부가 저장되지 않았습니다.')
  return image ? `![${label}](media:${result.media})` : `[📎 ${name}](media:${result.media})`
}
