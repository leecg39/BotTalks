function createNotePushControl({ request, $, language }) {
  const section = $('note-push-settings')
  const heading = $('note-push-title')
  const button = $('note-push')
  const status = $('note-push-status')
  if (!section) return null

  const endpointKey = 'bottalks.notes.push'
  const labels = {
    ko: {
      title: '나와의 채팅',
      enable: '동기화 알림 켜기', disable: '동기화 알림 끄기',
      enabled: '앱을 닫아도 맥에 다시 연결되면 저장한 메모를 보내요.',
      denied: 'Chrome에서 봇톡스의 알림 권한을 허용해 주세요.',
      failed: '맥에 연결된 상태에서 동기화 알림 설정을 다시 시도해 주세요.',
      insecure: 'HTTPS 주소에서만 동기화 알림을 켤 수 있어요. Tailscale DNS → HTTPS Certificates를 켠 뒤 설정에서 「휴대폰에서 열기」를 껐다 켜 주세요.',
      unsupported: '백그라운드 동기화 알림은 HTTPS로 설치한 Android Chrome 앱(PWA)에서 사용할 수 있어요.',
      preparing: '동기화 알림을 준비하는 중…',
      swUnavailable: '서비스 워커를 준비하지 못했어요. 페이지를 새로 고친 뒤 다시 시도해 주세요.',
    },
    en: {
      title: 'Chat with myself',
      enable: 'Turn on sync notifications', disable: 'Turn off sync notifications',
      enabled: 'Queued notes sync when the Mac reconnects, even with the app closed.',
      denied: 'Allow notifications for BotTalks in Chrome.',
      failed: 'Connect to the Mac and try setting up sync notifications again.',
      insecure: 'HTTPS is required for sync notifications. Enable Tailscale DNS → HTTPS Certificates, then turn Open on phone off and back on.',
      unsupported: 'Background sync notifications require Android Chrome (installed PWA over HTTPS).',
      preparing: 'Preparing sync notifications…',
      swUnavailable: 'Could not prepare the service worker. Reload the page and try again.',
    },
  }
  const secure = Boolean(window.isSecureContext)
  const supported = secure && 'PushManager' in window && 'Notification' in window && 'serviceWorker' in navigator
  let subscription
  let registration
  let confirmed
  let busy = false
  let swFailed = false
  let message = ''
  let errorText = ''
  try { confirmed = localStorage.getItem(endpointKey) } catch {}

  function decodeApplicationServerKey(publicKey) {
    const raw = publicKey.replaceAll('-', '+').replaceAll('_', '/')
    const base64 = raw.padEnd(Math.ceil(raw.length / 4) * 4, '=')
    return Uint8Array.from(atob(base64), char => char.charCodeAt(0))
  }

  function render() {
    const copy = labels[language()] || window.botLocales?.messages[language()]?.push || labels.en
    heading.textContent = copy.title
    if (!secure) {
      button.disabled = true
      button.textContent = copy.enable
      button.setAttribute('aria-pressed', 'false')
      status.textContent = copy.insecure
      return
    }
    if (!supported) {
      button.disabled = true
      button.textContent = copy.enable
      button.setAttribute('aria-pressed', 'false')
      status.textContent = copy.unsupported
      return
    }
    if (swFailed) {
      button.disabled = true
      button.textContent = copy.enable
      button.setAttribute('aria-pressed', 'false')
      status.textContent = copy.swUnavailable
      return
    }
    if (!registration) {
      button.disabled = true
      button.textContent = copy.enable
      button.setAttribute('aria-pressed', 'false')
      status.textContent = copy.preparing
      return
    }
    const enabled = Boolean(subscription && confirmed === subscription.endpoint && Notification.permission === 'granted')
    button.disabled = busy
    button.textContent = enabled ? copy.disable : copy.enable
    button.setAttribute('aria-pressed', String(enabled))
    status.textContent = errorText || (message ? copy[message] : enabled ? copy.enabled : '')
  }

  async function updateSubscription() {
    try {
      subscription = await registration.pushManager.getSubscription()
    } catch {
      subscription = null
    }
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
    if (!registration || busy) return
    busy = true
    message = ''
    errorText = ''
    render()
    try {
      if (subscription && confirmed === subscription.endpoint) {
        await request('self-chat/push/unsubscribe', { endpoint: subscription.endpoint })
        confirm(null)
        await subscription.unsubscribe()
      } else if (await Notification.requestPermission() === 'granted') {
        const { publicKey } = await request('self-chat/push')
        if (!subscription) {
          const bytes = decodeApplicationServerKey(publicKey)
          subscription = await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes })
        }
        await request('self-chat/push/subscribe', { endpoint: subscription.endpoint })
        confirm(subscription.endpoint)
      } else {
        message = 'denied'
      }
      await updateSubscription()
    } catch (error) {
      const detail = typeof error?.message === 'string' ? error.message.trim() : ''
      if (detail) errorText = detail
      else message = 'failed'
    } finally {
      busy = false
      render()
    }
  }

  section.hidden = false
  render()

  if (supported) {
    navigator.serviceWorker.ready.then(async serviceWorker => {
      registration = serviceWorker
      await updateSubscription()
    }).catch(() => {
      swFailed = true
      render()
    })
  }

  return { section, render }
}
