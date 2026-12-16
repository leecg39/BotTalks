const PHONE_AGENT = /Android|iPhone|iPod|iPad/i
const ACTIVE_MS = 20_000

export function createMobilePresence(now = () => performance.now()) {
  let lastContact = -Infinity
  return {
    note({ owner, overTailscale, userAgent, url }) {
      if (owner && overTailscale && PHONE_AGENT.test(userAgent) && /^\/api\/(?:rooms|self-chat)(?:\/|\?|$)/.test(url)) {
        lastContact = now()
      }
    },
    connected() { return now() - lastContact < ACTIVE_MS },
  }
}
