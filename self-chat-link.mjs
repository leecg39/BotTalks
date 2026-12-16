import { createHash } from 'node:crypto'
import { lookup } from 'node:dns'
import http from 'node:http'
import https from 'node:https'
import { BlockList, isIP } from 'node:net'

const privateIPv4 = new BlockList()
for (const [address, prefix] of [
  ['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8],
  ['169.254.0.0', 16], ['172.16.0.0', 12], ['192.0.0.0', 24], ['192.0.2.0', 24],
  ['192.88.99.0', 24], ['192.168.0.0', 16], ['198.18.0.0', 15],
  ['198.51.100.0', 24], ['203.0.113.0', 24], ['224.0.0.0', 3],
]) privateIPv4.addSubnet(address, prefix)

const htmlTypes = new Set(['text/html', 'application/xhtml+xml'])
const imageTypes = new Set(['image/jpeg', 'image/png', 'image/gif', 'image/webp', 'image/avif'])
const htmlLimit = 256 * 1024
const imageLimit = 2 * 1024 * 1024
const cacheLimit = 128
const liveFor = 15 * 60 * 1000

function webAddress(value, base) {
  if (typeof value !== 'string' || !value.trim() || value.length > 4096) return null
  try {
    const url = new URL(value, base)
    const host = url.hostname
    if (!['https:', 'http:'].includes(url.protocol) || url.port || url.username || url.password || !host.includes('.') || isIP(host)) return null
    url.hash = ''
    return url
  } catch {
    return null
  }
}

// Pin each request to an explicitly checked public IPv4 address, including each redirect.
function publicLookup(host, options, callback) {
  lookup(host, { family: 4, all: true }, (error, addresses) => {
    if (error) return callback(error)
    const match = addresses.find(({ address }) => !privateIPv4.check(address))
    if (!match) return callback(new Error('Link preview requires a public address'))
    if (options.all) return callback(null, [match])
    callback(null, match.address, match.family)
  })
}

function readResponse(url, { types, limit, truncate, signal }) {
  return new Promise((resolve, reject) => {
    const transport = url.protocol === 'https:' ? https : http
    const req = transport.get(url, {
      agent: false,
      family: 4,
      lookup: publicLookup,
      signal,
      headers: { Accept: [...types].join(', '), 'Accept-Encoding': 'identity', 'User-Agent': 'BotTalks-Link-Preview/1.0' },
    }, response => {
      const type = String(response.headers['content-type'] || '').split(';')[0].trim().toLowerCase()
      if ([301, 302, 303, 307, 308].includes(response.statusCode)) {
        resolve({ redirect: response.headers.location })
        response.destroy()
        return
      }
      if (response.statusCode !== 200 || !types.has(type) || (!truncate && Number(response.headers['content-length']) > limit)) {
        resolve(null)
        response.destroy()
        return
      }
      const chunks = []
      let length = 0
      response.on('data', chunk => {
        const available = limit - length
        if (chunk.length > available && !truncate) {
          resolve(null)
          response.destroy()
          return
        }
        const part = chunk.subarray(0, available)
        chunks.push(part)
        length += part.length
        if (truncate && (length >= limit || /<\/head\s*>/i.test(part.toString('latin1')))) {
          resolve({ type, bytes: Buffer.concat(chunks) })
          response.destroy()
        }
      })
      response.on('end', () => resolve({ type, bytes: Buffer.concat(chunks) }))
      response.on('error', reject)
      response.on('aborted', () => reject(new Error('Link preview was interrupted')))
    })
    req.on('error', reject)
  })
}

async function fetchPublic(url, options, reader = readResponse) {
  const signal = AbortSignal.timeout(6500)
  for (let i = 0; url && i < 4; i++) {
    const response = await reader(url, { ...options, signal })
    if (response?.redirect) url = webAddress(response.redirect, url)
    else return response ? { ...response, url } : null
  }
  return null
}

const entities = { amp: '&', quot: '"', apos: "'", lt: '<', gt: '>', nbsp: ' ' }
function clean(value, limit) {
  return value.replace(/&(#x[0-9a-f]+|#\d+|amp|quot|apos|lt|gt|nbsp);/gi, (all, name) => {
    if (!name.startsWith('#')) return entities[name.toLowerCase()] || all
    const point = /^#x/i.test(name) ? Number.parseInt(name.slice(2), 16) : Number(name.slice(1))
    return point > 0 && point <= 0x10ffff ? String.fromCodePoint(point) : all
  }).replace(/\s+/g, ' ').trim().slice(0, limit)
}

function openGraph(html) {
  const fields = {}
  const head = html.split(/<\/head\s*>/i, 1)[0].replace(/<!--[\s\S]*?-->/g, '')
  for (const [tag] of head.matchAll(/<meta(?=[\s/>])(?:[^"'<>]|"[^"]*"|'[^']*')*>/gi)) {
    const attributes = {}
    for (const [, name, double, single, bare] of tag.slice(5).matchAll(/([^\s=/>]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>]+))/g)) {
      attributes[name.toLowerCase()] = double ?? single ?? bare
    }
    const key = (attributes.property || attributes.name || '').toLowerCase()
    if (['og:title', 'og:description', 'og:image', 'og:image:secure_url', 'og:site_name'].includes(key) && fields[key] === undefined && attributes.content) {
      fields[key] = attributes.content
    }
  }
  return fields
}

export function openSelfChatLinks({ reader } = {}) {
  const previews = new Map()
  const imageURLs = new Map()
  let inFlight = 0

  function cacheEntry(cache, key, value) {
    if (cache.size >= cacheLimit) cache.delete(cache.keys().next().value)
    cache.set(key, { expires: Date.now() + liveFor, value })
  }

  async function preview(value) {
    const url = webAddress(value)
    if (!url) return null
    const prior = previews.get(url.href)
    if (prior && prior.expires > Date.now()) return prior.value
    if (inFlight >= 6) return null
    inFlight++
    const result = (async () => {
      try {
        const page = await fetchPublic(url, { types: htmlTypes, limit: htmlLimit, truncate: true }, reader)
        if (!page) return null
        const fields = openGraph(page.bytes.toString('utf8'))
        const title = clean(fields['og:title'] || '', 180)
        const description = clean(fields['og:description'] || '', 360)
        const image = webAddress(clean(fields['og:image:secure_url'] || fields['og:image'] || '', 4096), page.url)
        if (!title && !description && !image) return null
        const imageKey = image ? createHash('sha256').update(image.href).digest('hex').slice(0, 32) : null
        if (imageKey) cacheEntry(imageURLs, imageKey, image)
        return { title, description, site: clean(fields['og:site_name'] || '', 100) || page.url.hostname, imageKey }
      } catch {
        return null
      } finally {
        inFlight--
      }
    })()
    cacheEntry(previews, url.href, result)
    return result
  }

  async function image(key) {
    const item = imageURLs.get(key)
    if (!item || item.expires <= Date.now() || inFlight >= 6) return null
    inFlight++
    try {
      return await fetchPublic(item.value, { types: imageTypes, limit: imageLimit, truncate: false }, reader)
    } catch {
      return null
    } finally {
      inFlight--
    }
  }

  return { preview, image }
}
