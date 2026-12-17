// Tailscale(12-02): 가짜 tailscale 명령으로 상태 읽기·serve 켜기(https 실패 시 http)·끄기·QR을 시험한다. 진짜 tailnet은 건드리지 않는다
import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aigit-ts-')), log = path.join(dir, 'calls.log')
const fake = path.join(dir, 'tailscale')
fs.writeFileSync(fake, `#!/bin/sh
echo "$*" >> "${log}"
case "$1" in
  version) echo 1.0;;
  status) echo '{"BackendState":"Running","Self":{"HostName":"me","DNSName":"me.tail.ts.net."},"Peer":{"a":{"HostName":"box","DNSName":"box.tail.ts.net.","OS":"linux","Online":true,"TailscaleIPs":["100.1.1.1"]},"b":{"HostName":"phone","DNSName":"phone.tail.ts.net.","OS":"iOS","Online":true}}}';;
  serve) case "$*" in *--https=*http://*) [ -n "$FAIL_PERM" ] && { echo "Access denied: serve config denied (run sudo tailscale set --operator=user01)" >&2; exit 1; }; [ -n "$FAIL_HTTPS" ] && { echo "certs off" >&2; exit 1; }; exit 0;; *) exit 0;; esac;;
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
test('QR은 svg', () => { assert.match(T.qrSvg('https://me.tail.ts.net:48610/#abc'), /^<svg/) })
