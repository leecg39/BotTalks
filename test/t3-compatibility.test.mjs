import test from 'node:test'
import assert from 'node:assert/strict'
import { check, latest } from '../scripts/check-t3.mjs'

const manifest = 'integrations/t3/compatibility.json'
const server = 'crates/bottalks-server/Cargo.toml'
const adapter = 'crates/bottalks-t3/Cargo.toml'
const source = 'crates/bottalks-t3/src/lib.rs'
const fixture = {
  [manifest]: JSON.stringify({
    upstream: { repository: 'pingdotgg/t3code', package: 't3', version: '1.2.3', tag: 'v1.2.3' },
    adapterVersion: '0.1.0',
    tools: ['t3_thread_launch', 't3_thread_read', 't3_thread_list']
  }),
  'Cargo.toml': '[workspace]\nmembers = [\n "crates/bottalks-t3",\n]\n[workspace.package]\nversion = "1.1.0"',
  [adapter]: '[package]\nname = "bottalks-t3"\nversion = "0.1.0"',
  [server]: '[dependencies]\nbottalks-t3 = { version = "=0.1.0", path = "../bottalks-t3" }',
  'Cargo.lock': '[[package]]\nname = "bottalks-server"\ndependencies = [\n "bottalks-t3",\n]\n[[package]]\nname = "bottalks-t3"\nversion = "0.1.0"',
  [source]: '["t3_thread_read", "t3_thread_list", "t3_thread_launch"]'
}

test('실제 T3 기준 파일과 연결 패키지를 오프라인으로 대조한다', () => {
  check()
})

test('불일치하는 경로와 버전, 잠금 파일, 도구 이름을 검출한다', () => {
  assert.equal(check(path => fixture[path]), '1.2.3')
  for (const [target, from, to] of [
    [manifest, 'v1.2.3', 'v1.2.4'], [manifest, '1.2.3', 'latest'],
    ['Cargo.toml', '"crates/bottalks-t3"', '# "crates/bottalks-t3"'],
    [adapter, '0.1.0', '0.1.1'], [server, '=0.1.0', '0.1.0'],
    [server, '../bottalks-t3', '../other'], ['Cargo.lock', '0.1.0', '0.2.0'],
    ['Cargo.lock', ' "bottalks-t3",', ' "other",'],
    [source, 't3_thread_read', 't3_thread_send']
  ]) {
    const changed = fixture[target].replace(from, to)
    assert.throws(() => check(path => path === target ? changed : fixture[path]), assert.AssertionError, target)
  }
})

test('npm 응답 오류나 조회 실패를 정상으로 보고하지 않는다', async () => {
  assert.equal(await latest(async () => Response.json({ name: 't3', version: '1.2.4' })), '1.2.4')
  await assert.rejects(latest(async () => { throw Error('offline') }), /offline/)
  await assert.rejects(latest(async () => new Response(null, { status: 404 })), /404/)
  await assert.rejects(latest(async () => Response.json({ name: 'other', version: '1.2.4' })))
})
