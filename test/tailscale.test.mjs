// Tailscale(12-02): 가짜 tailscale 명령으로 상태 읽기·serve 켜기(https 실패 시 http)·끄기·QR을 시험한다. 진짜 tailnet은 건드리지 않는다
import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-ts-')), log = path.join(dir, 'calls.log'), pidFile = path.join(dir, 'child.pid')
const fake = path.join(dir, 'tailscale')
fs.writeFileSync(fake, `#!/bin/sh
echo "$*" >> "${log}"
case "$1" in
  version) echo 1.0;;
  status) echo '{"BackendState":"Running","Self":{"HostName":"me","DNSName":"me.tail.ts.net.","Capabilities":["funnel"]},"Peer":{"a":{"HostName":"box","DNSName":"box.tail.ts.net.","OS":"linux","Online":true,"TailscaleIPs":["100.1.1.1"]},"b":{"HostName":"phone","DNSName":"phone.tail.ts.net.","OS":"iOS","Online":true}}}';;
  serve)
    case "$*" in
      *--https=*http://*)
        [ -n "$FAIL_PERM" ] && { echo "Access denied: serve config denied (run sudo tailscale set --operator=user01)" >&2; exit 1; }
        if [ -n "$DENY_HTTPS" ]; then
          echo "sending serve config: Access denied: serve config denied" >&2
          echo "Write access requires membership in the admin group." >&2
          echo "An administrator can grant full CLI access to this user with 'tailscale set --operator=user01'." >&2
          exit 1
        fi
        if [ -n "$HANG_ENABLE" ]; then
          sleep 30 &
          echo $! > "${pidFile}"
          echo "Serve is not enabled on your tailnet."
          echo "To enable, visit:"
          echo ""
          echo "         https://login.tailscale.com/f/serve?node=testnode"
          echo ""
          wait
          exit 0
        fi
        [ -n "$FAIL_HTTPS" ] && { echo "certs off" >&2; exit 1; }
        exit 0;;
      *--http=*http://*)
        if [ -n "$DENY_HTTP" ]; then
          echo "sending serve config: Access denied: serve config denied" >&2
          echo "Write access requires membership in the admin group." >&2
          echo "An administrator can grant full CLI access to this user with 'tailscale set --operator=user01'." >&2
          exit 1
        fi
        exit 0;;
      *) exit 0;;
    esac;;
  funnel)
    if [ -n "$HANG_FUNNEL" ]; then
      echo "Funnel is not enabled on your tailnet."
      echo "To enable, visit:"
      echo ""
      echo "         https://login.tailscale.com/f/funnel?node=testnode"
      echo ""
      sleep 30
      exit 0
    fi
    exit 0;;
esac
`, { mode: 0o755 })
const fakeBin = path.join(dir, 'bin')
fs.mkdirSync(fakeBin, { recursive: true })
fs.writeFileSync(path.join(fakeBin, 'ssh'), `#!/bin/sh
case "$*" in
  *-G*) echo "hostname box.tail.ts.net";;
  *"echo ok"*) echo ok;;
esac
`, { mode: 0o755 })
process.env.PATH = `${fakeBin}:${process.env.PATH}`
process.env.TAILSCALE_CLI = fake
process.env.AGENTTALK_HOME = path.join(dir, 'home')
process.env.AGENTTALK_PORT = '48610'
const T = await import('../tailscale.mjs')

test('상태: 이 기기·PC만 목록(휴대폰 제외), serve 꺼짐', async () => {
  const s = await T.status()
  assert.equal(s.running, true); assert.equal(s.self.dns, 'me.tail.ts.net'); assert.equal(s.serve.on, false); assert.equal(s.serve.https, false)
  assert.deepEqual(s.peers.map((p) => p.name), ['box'])
})
test('휴대폰에서 열기: https로 켜고, 끄면 우리 포트만 끔', async () => {
  const url = await T.serveOn(); assert.equal(url, 'https://me.tail.ts.net:48610/')
  assert.equal(T.served().host, 'me.tail.ts.net:48610')
  const st = await T.status()
  assert.equal(st.serve.on, true); assert.equal(st.serve.https, true)
  await T.serveOff(); assert.equal(T.served(), null)
  const calls = fs.readFileSync(log, 'utf8'); assert.match(calls, /serve --https=48610 off/); assert.doesNotMatch(calls, /serve reset/)
})
test('tailnet에 https가 꺼져 있으면 http로', async () => {
  process.env.FAIL_HTTPS = '1'
  try {
    assert.equal(await T.serveOn(), 'http://me.tail.ts.net:48620/')
    const st = await T.status()
    assert.equal(st.serve.on, true)
    assert.equal(st.serve.https, false)
  } finally {
    delete process.env.FAIL_HTTPS
    await T.serveOff()
  }
})
test('권한 오류 시 --operator=user01 해결 안내를 돌려준다', async () => {
  process.env.FAIL_PERM = '1'
  try {
    await assert.rejects(() => T.serveOn(), /tailscale set --operator=user01/)
  } finally {
    delete process.env.FAIL_PERM
  }
})
test('addPeer(user@host)와 removePeer로 원격 PC를 추가·제거한다', async () => {
  const m = await T.addPeer('alice@box.tail.ts.net', 'Box Linux')
  assert.equal(m.id, 'box')
  assert.equal(m.label, 'Box Linux')
  assert.equal(m.ssh, 'alice@box.tail.ts.net')
  const st1 = await T.status()
  assert.equal(st1.peers.find((p) => p.name === 'box')?.added, true)

  assert.equal(T.removePeer('box.tail.ts.net'), true)
  const st2 = await T.status()
  assert.equal(st2.peers.find((p) => p.name === 'box')?.added, false)
  assert.equal(T.removePeer('box.tail.ts.net'), false)
})
test('권한 오류(Access denied) 시 관리자 operator 명령을 안내하고 http로 재시도하지 않음', async () => {
  const before = fs.readFileSync(log, 'utf8').length
  process.env.DENY_HTTPS = '1'
  try {
    await assert.rejects(() => T.serveOn(), (err) => {
      assert.match(err.message, /Tailscale 권한이 필요합니다/)
      assert.match(err.message, /sudo tailscale set --operator=user01/)
      return true
    })
    const added = fs.readFileSync(log, 'utf8').slice(before)
    assert.doesNotMatch(added, /--http=/)
  } finally { delete process.env.DENY_HTTPS }
})
test('Serve 활성화 대기 프롬프트는 즉시 종료하고 자식 프로세스를 남기지 않으며 두 안내를 함께 표시', async () => {
  process.env.HANG_ENABLE = '1'
  process.env.DENY_HTTP = '1'
  const t0 = Date.now()
  try {
    await assert.rejects(() => T.serveOn(), (err) => {
      assert.match(err.message, /sudo tailscale set --operator=user01/)
      assert.match(err.message, /https:\/\/login\.tailscale\.com\/f\/serve\?node=testnode/)
      return true
    })
    assert.ok(Date.now() - t0 < 5000, '30초 대기 없이 즉시 종료되어야 함')
    assert.ok(fs.existsSync(pidFile), '자식 sleep PID 파일이 기록되어야 함')
    const childPid = Number(fs.readFileSync(pidFile, 'utf8').trim())
    assert.ok(Number.isInteger(childPid) && childPid > 0, '유효한 자식 PID여야 함')
    let alive = true
    for (let i = 0; i < 20; i++) {
      try { process.kill(childPid, 0); alive = true } catch { alive = false; break }
      await new Promise((r) => setTimeout(r, 75))
    }
    assert.equal(alive, false, '자식 sleep 프로세스가 남아 있지 않아야 함')
  } finally { delete process.env.HANG_ENABLE; delete process.env.DENY_HTTP }
})
test('Funnel 활성화 대기 프롬프트도 즉시 종료하고 링크를 안내', async () => {
  process.env.HANG_FUNNEL = '1'
  const t0 = Date.now()
  try {
    await assert.rejects(() => T.funnelOn(48630), (err) => {
      assert.match(err.message, /https:\/\/login\.tailscale\.com\/f\/funnel\?node=testnode/)
      return true
    })
    assert.ok(Date.now() - t0 < 5000, '30초 대기 없이 즉시 종료되어야 함')
  } finally { delete process.env.HANG_FUNNEL }
})
test('QR은 svg', () => { assert.match(T.qrSvg('https://me.tail.ts.net:48610/#abc'), /^<svg/) })
