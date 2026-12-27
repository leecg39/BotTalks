import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

const readFile = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8')
const version = /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/

// Only the double-quoted fields and inline dependency format used by this workspace.
// Cargo's --locked build separately checks the complete dependency graph.
function section(toml, name) {
  const block = toml.replace(/^\s*#.*$/gm, '').split(/^\s*(?=\[\[?\w)/m)
    .find(line => line.trimStart().startsWith('[' + name + ']'))
  assert.ok(block, 'Missing [' + name + ']')
  return block
}

export function check(read = readFile) {
  const { upstream, adapterVersion, tools } = JSON.parse(read('integrations/t3/compatibility.json'))
  assert.equal(upstream.repository, 'pingdotgg/t3code')
  assert.equal(upstream.package, 't3')
  assert.match(upstream.version, version)
  assert.equal(upstream.tag, 'v' + upstream.version)
  assert.match(adapterVersion, version)
  const root = section(read('Cargo.toml'), 'workspace')
  const members = root.match(/^\s*members\s*=\s*\[([^\]]*)\]/m)?.[1] ?? ''
  assert.match(members, /"crates\/bottalks-t3"/, 'Missing T3 workspace member')

  const adapter = section(read('crates/bottalks-t3/Cargo.toml'), 'package')
  assert.match(adapter, /^\s*name\s*=\s*"bottalks-t3"\s*$/m)
  assert.equal(adapter.match(/^\s*version\s*=\s*"([^"]+)"\s*$/m)?.[1], adapterVersion, 'Adapter version')
  const server = section(read('crates/bottalks-server/Cargo.toml'), 'dependencies')
  const dep = server.match(/^\s*bottalks-t3\s*=\s*\{([^}]+)\}\s*$/m)?.[1] ?? ''
  assert.match(dep, /(?:^|,)\s*path\s*=\s*"\.\.\/bottalks-t3"\s*(?:,|$)/, 'Adapter path')
  assert.equal(dep.match(/(?:^|,)\s*version\s*=\s*"([^"]+)"\s*(?:,|$)/)?.[1], '=' + adapterVersion, 'Exact adapter version')

  const packages = read('Cargo.lock').split(/^\[\[package\]\]/m)
  const locked = packages.filter(p => /^name = "bottalks-t3"\s*$/m.test(p))
  assert.equal(locked.length, 1, 'Expected one locked T3 adapter')
  assert.doesNotMatch(locked[0], /^source\s*=/m, 'Expected a local path dependency')
  assert.equal(locked[0].match(/^version = "([^"]+)"/m)?.[1], adapterVersion, 'Locked adapter version')
  const consumer = packages.find(p => /^name = "bottalks-server"\s*$/m.test(p))
  assert.match(consumer ?? '', /^\s*"bottalks-t3",\s*$/m, 'Server lock entry')

  const optional = p => { try { return read(p) || '' } catch { return '' } }
  const src = [read('crates/bottalks-t3/src/lib.rs'), optional('crates/bottalks-t3/src/oauth.rs')]
    .map(f => f.split('#[cfg(test)]')[0].replace(/\/\/.*$/gm, ''))
    .join('\n')
  const used = [...src.matchAll(/"(t3_[a-z0-9_]+)"/g)].map(m => m[1])
  assert.ok(tools.length > 0, 'No MCP tools declared')
  assert.deepEqual([...new Set(used)].sort(), [...tools].sort(), 'MCP thread tool names')
  return upstream.version
}

export async function latest(request = fetch) {
  const result = await request('https://registry.npmjs.org/t3/latest', {
    redirect: 'error', signal: AbortSignal.timeout(10000)
  })
  assert.ok(result.ok, 'npm HTTP ' + result.status)
  const data = await result.json()
  assert.equal(data.name, 't3')
  assert.match(data.version, version)
  return data.version
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const flags = process.argv.slice(2)
  assert.ok(!flags.length || (flags.length === 1 && flags[0] === '--latest'), 'node scripts/check-t3.mjs [--latest]')
  const pinned = check()
  console.log('T3 compatibility files OK. Reference: t3@' + pinned)
  if (flags.length) {
    const current = await latest()
    console.log('npm latest: t3@' + current + (current === pinned ? ' (matches)' : ' (review required, no changes made)'))
  }
}
