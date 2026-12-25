import fs from 'node:fs'
import path from 'node:path'
import http from 'node:http'
import { timingSafeEqual } from 'node:crypto'
import { startPasskeyLogin, passkeyStatus, cancelPasskeyLogin } from './pickle-passkey.mjs'

// Separate loopback-only surface so the Rust server can use the existing QR
// login helper. Every request requires the owner token, including status.
export async function startPickleControl({ home, port, onLogin }) {
  const server = http.createServer(async (req, res) => {
    const send = (code, body) => {
      res.writeHead(code, { 'content-type': 'application/json', 'cache-control': 'no-store', 'x-content-type-options': 'nosniff' })
      res.end(JSON.stringify(body))
    }
    req.resume()
    try {
      const expected = Buffer.from(fs.readFileSync(path.join(home, 'owner.token'), 'utf8').trim())
      const supplied = Buffer.from(String(req.headers['x-agenttalk'] || ''))
      if (!expected.length || expected.length !== supplied.length || !timingSafeEqual(expected, supplied)) return send(403, { error: '권한이 없습니다.' })
      if (req.method === 'GET' && req.url === '/passkey/status') return send(200, { ok: true, ...passkeyStatus() })
      if (req.method === 'POST' && req.url === '/passkey/start') return send(200, { ok: true, ...startPasskeyLogin({ home, onDone: onLogin }) })
      if (req.method === 'POST' && req.url === '/passkey/cancel') {
        cancelPasskeyLogin()
        return send(200, { ok: true, active: false, state: 'idle' })
      }
      send(404, { error: '없는 경로입니다.' })
    } catch { send(503, { error: '피클 로그인 서비스를 사용할 수 없습니다.' }) }
  })
  server.requestTimeout = 10000
  server.headersTimeout = 10000
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(port, '127.0.0.1', resolve)
  })
  server.on('close', cancelPasskeyLogin)
  return server
}
