// Cache the app shell. API requests always go to the server, including background note uploads.
importScripts('/assets/selfchatoutbox.js', '/assets/selfchatmedia.js')

const C = 'bottalks-v36'
const shell = ['/', '/assets/locales.js?v=6', '/assets/bottalks.css?v=22', '/assets/bottalkslogo.svg', '/assets/santareindeer.png?v=1', '/assets/selfchatoutbox.js', '/assets/selfchatpush.js?v=2', '/assets/selfchatmedia.js', '/assets/selfchatcomposer.js?v=2', '/assets/selfchatpreview.js', '/assets/selfchat.js?v=2', '/assets/bottalksiconsmall.png?v=4', '/assets/roomscheduler.js?v=2', '/assets/chatscroll.js?v=2', '/assets/agentation.js?v=3', '/assets/t3.js?v=6', '/assets/dev-center.js?v=9', '/assets/dev-center.css?v=6', '/assets/campfire.js?v=11']
self.addEventListener('install', event => {
  event.waitUntil(caches.open(C).then(cache => cache.addAll(shell)).then(() => self.skipWaiting()))
})
self.addEventListener('activate', event => {
  event.waitUntil(caches.keys().then(keys => Promise.all(keys.filter(key => (key.startsWith('aigit-') || key.startsWith('bottalk-') || key.startsWith('bottalks-')) && key !== C).map(key => caches.delete(key)))).then(() => self.clients.claim()))
})

self.addEventListener('fetch', event => {
  const url = new URL(event.request.url)
  if (event.request.method !== 'GET' || url.origin !== location.origin) return
  const key = url.pathname === '/' ? '/' : url.pathname + url.search // Do not cache the login key.
  if (key !== '/' && !key.startsWith('/assets/')) return
  event.respondWith((async () => {
    const cache = await caches.open(C)
    const cached = await cache.match(key)
    try {
      const response = await fetch(event.request.url, {
        cache: 'no-cache',
        credentials: 'same-origin',
        signal: cached ? AbortSignal.timeout(key === '/' ? 8000 : 4000) : undefined,
      })
      if (!response.ok) return cached || response
      await cache.put(key, response.clone()).catch(() => {})
      return response
    } catch (error) {
      if (cached) return cached
      throw error
    }
  })())
})

async function syncNotes() {
  let count = 0
  try {
    await selfChatOutbox.flush(await selfChatOutbox.list(), (note, owner) => selfChatMedia.submit(note, async (route, body) => {
      const response = await fetch('/api/' + route, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-agenttalk': owner },
        body: JSON.stringify(body),
        signal: AbortSignal.timeout(7000),
      })
      if (!response.ok) throw new Error('BotTalks did not accept the note')
      return response.json()
    }), () => { count++ })
    return count
  } finally {
    const clients = await self.clients.matchAll({ type: 'window' })
    for (const client of clients) client.postMessage({ type: selfChatOutbox.syncTag })
  }
}

self.addEventListener('sync', event => {
  if (event.tag === selfChatOutbox.syncTag) event.waitUntil(syncNotes())
})

self.addEventListener('push', event => {
  event.waitUntil((async () => {
    const ko = navigator.language?.startsWith('ko')
    let body
    try {
      const count = await syncNotes()
      body = count
        ? (ko ? '메모 ' + count + '개를 동기화했어요.' : 'Synced ' + count + ' notes.')
        : (ko ? '동기화할 메모가 없어요.' : 'No notes are waiting to sync.')
    } catch {
      body = ko ? '메모가 기기에 저장되어 있어요. 연결되면 다시 동기화해요.' : 'Notes are saved on this device and will sync when the Mac is reachable.'
      await self.registration.sync?.register(selfChatOutbox.syncTag).catch(() => {})
    }
    await self.registration.showNotification(ko ? '봇톡스' : 'BotTalks', {
      body, icon: '/assets/bottalksiconsmall.png?v=4', tag: 'bottalks-note-sync', silent: true,
    })
  })())
})

self.addEventListener('notificationclick', event => {
  if (event.notification.tag !== 'bottalks-note-sync') return
  event.notification.close()
  event.waitUntil((async () => {
    const clients = await self.clients.matchAll({ type: 'window' })
    if (clients.length) await clients[0].focus()
    else await self.clients.openWindow('/')
  })())
})
