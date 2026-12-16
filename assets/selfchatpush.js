function createNotePushControl({ request, $, language }) {
  const section = $('note-push-settings')
  const heading = $('note-push-title')
  const button = $('note-push')
  const status = $('note-push-status')
  if (!('PushManager' in window && 'Notification' in window && 'serviceWorker' in navigator)) return

  const endpointKey = 'bottalks.notes.push'
  const labels = {
    ko: {
      title: '나와의 채팅',
      enable: '동기화 알림 켜기', disable: '동기화 알림 끄기',
      enabled: '앱을 닫아도 맥에 다시 연결되면 저장한 메모를 보내요.',
      denied: 'Chrome에서 봇톡스의 알림 권한을 허용해 주세요.',
      failed: '맥에 연결된 상태에서 동기화 알림 설정을 다시 시도해 주세요.',
    },
    en: {
      title: 'Chat with myself',
      enable: 'Turn on sync notifications', disable: 'Turn off sync notifications',
      enabled: 'Queued notes sync when the Mac reconnects, even with the app closed.',
      denied: 'Allow notifications for BotTalks in Chrome.',
      failed: 'Connect to the Mac and try setting up sync notifications again.',
    },
  }
  let subscription
  let registration
  let confirmed
  let message = ''
  try { confirmed = localStorage.getItem(endpointKey) } catch {}

  function render() {
    const copy = labels[language()]
    const enabled = Boolean(subscription && confirmed === subscription.endpoint && Notification.permission === 'granted')
    heading.textContent = copy.title
    button.textContent = enabled ? copy.disable : copy.enable
    button.setAttribute('aria-pressed', String(enabled))
    status.textContent = message ? copy[message] : enabled ? copy.enabled : ''
  }

  async function updateSubscription() {
    subscription = await registration.pushManager.getSubscription()
    render()
  }

  function confirm(endpoint) {
    confirmed = endpoint
    try {
      if (endpoint) localStorage.setItem(endpointKey, endpoint)
      else localStorage.removeItem(endpointKey)
    } catch {}
  }

  button.onclick = async () => {
    if (!registration || button.disabled) return
    button.disabled = true
    message = ''
    try {
      if (subscription && confirmed === subscription.endpoint) {
        await request('self-chat/push/unsubscribe', { endpoint: subscription.endpoint })
        confirm(null)
        await subscription.unsubscribe()
      } else if (await Notification.requestPermission() === 'granted') {
        const { publicKey } = await request('self-chat/push')
        if (!subscription) {
          const base64 = publicKey.replaceAll('-', '+').replaceAll('_', '/')
          const bytes = Uint8Array.from(atob(base64), char => char.charCodeAt(0))
          subscription = await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes })
        }
        await request('self-chat/push/subscribe', { endpoint: subscription.endpoint })
        confirm(subscription.endpoint)
      } else {
        message = 'denied'
      }
      await updateSubscription()
    } catch {
      message = 'failed'
    } finally {
      button.disabled = false
      render()
    }
  }

  navigator.serviceWorker.ready.then(async serviceWorker => {
    registration = serviceWorker
    await updateSubscription()
    section.hidden = false
  }).catch(() => {})

  return { section, render }
}
