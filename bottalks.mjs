#!/usr/bin/env node
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const [command, ...args] = process.argv.slice(2)
const bridges = {
  'muse': './muse-bridge.mjs',
  'dots-ego': './integrations/browser-agent-bridge.mjs',
  'duet-ego': './integrations/browser-agent-bridge.mjs',
}
let entry = './aigit.mjs'
let input = command ? [command, ...args] : []
if (command === 'configure-browser') {
  const [service, space, page] = args
  if (!Object.hasOwn(bridges, service) || !space || !page || args.length !== 3) {
    console.error('Usage: bottalks configure-browser <muse|dots-ego|duet-ego> <space-id> <page-label>')
    process.exit(2)
  }
  entry = bridges[service]
  input = service === 'muse' ? ['configure', space, page] : ['configure', service, space, page]
} else if (command === 'configure-openbot') {
  entry = './setup.mjs'
  input = ['configure-openbot', ...args]
}
const child = spawnSync(process.execPath, [fileURLToPath(new URL(entry, import.meta.url)), ...input], {
  env: { ...process.env, BOTTALKS_DISTRIBUTION: '1' },
  stdio: 'inherit',
})
if (child.error) console.error(child.error.message)
process.exitCode = child.status ?? 1
