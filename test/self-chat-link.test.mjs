import assert from 'node:assert/strict'
import test from 'node:test'
import { openSelfChatLinks } from '../self-chat-link.mjs'

test('extracts Open Graph fields and retrieves a registered thumbnail', async () => {
  const calls = []
  const html = `<head><meta content='A &amp; B' property='og:title'>
    <meta name=og:description content="A description &#x3E; details">
    <meta property="og:image" content="/thumbnail.png"><meta property="og:site_name" content="Example"></head>`
  const links = openSelfChatLinks({ reader: async (url, options) => {
    calls.push(url.href)
    if (options.types.has('image/png')) return { type: 'image/png', bytes: Buffer.from('image') }
    if (url.pathname === '/redirect') return { redirect: '/article' }
    return { type: 'text/html', bytes: Buffer.from(html) }
  } })
  const preview = await links.preview('https://example.com/redirect#part')
  assert.equal(preview.title, 'A & B')
  assert.equal(preview.description, 'A description > details')
  assert.equal(preview.site, 'Example')
  assert.match(preview.imageKey, /^[a-f0-9]{32}$/)
  assert.equal((await links.image(preview.imageKey)).type, 'image/png')
  assert.deepEqual(await links.preview('https://example.com/redirect'), preview)
  assert.deepEqual(calls, ['https://example.com/redirect', 'https://example.com/article', 'https://example.com/thumbnail.png'])
  assert.equal(await links.image('missing'), null)
})

test('ignores non-Open Graph pages and refuses ineligible addresses before fetching', async () => {
  const calls = []
  const links = openSelfChatLinks({ reader: async url => {
    calls.push(url.href)
    if (url.pathname === '/redirect') return { redirect: 'http://127.0.0.1/admin' }
    return { type: 'text/html', bytes: Buffer.from('<head><title>No Open Graph</title></head>') }
  } })
  for (const url of ['https://user:password@example.com/', 'http://127.0.0.1/', 'http://example.com:3000/', 'file:///etc/hosts']) {
    assert.equal(await links.preview(url), null)
  }
  assert.equal(await links.preview('https://example.com/redirect'), null)
  assert.equal(await links.preview('https://example.com/plain'), null)
  assert.deepEqual(calls, ['https://example.com/redirect', 'https://example.com/plain'])
})
