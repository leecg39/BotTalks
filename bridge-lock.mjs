// 다리 프로그램이 함께 쓰는 「한 번만 돌기」. pid 파일은 컴퓨터가 갑자기 꺼지면 남고, 그 번호는 다시 켠 뒤 다른 프로그램이 쓸 수 있다.
// 그래서 번호가 살아 있는지만 보지 않고, 그 번호가 정말 그 다리인지 명령줄로 확인한다.
import { execFileSync } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'

function commandOf(pid) {   // 알아내지 못하면 ''
  const [bin, args] = process.platform === 'win32'
    ? ['powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `(Get-CimInstance Win32_Process -Filter 'ProcessId=${pid}').CommandLine`]]
    : ['ps', ['-ww', '-o', 'command=', '-p', String(pid)]]   // -ww: 터미널이 없으면 79자에서 잘려 파일 이름이 안 보인다
  try { return execFileSync(bin, args, { encoding: 'utf8', timeout: 10000, windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] }).replaceAll('"', '').trim() } catch { return '' }
}

// pid 파일의 번호가 run(예: 'aside-bridge.mjs run')을 돌리는 중이면 그 번호, 아니면 0.
// 명령줄을 알아내지 못하면 도는 것으로 본다. sure: 그 번호를 끄려는 때처럼 틀리면 안 될 때는 0
export function bridgePid(file, run, { sure = false } = {}) {
  let pid
  try {
    pid = Number(fs.readFileSync(file, 'utf8'))
    if (!Number.isSafeInteger(pid) || pid <= 0) return 0
    process.kill(pid, 0)
  } catch { return 0 }
  const command = commandOf(pid)
  return (command ? command.includes(run) : !sure) ? pid : 0
}

const runOf = (file) => path.basename(file, '.pid') + '.mjs run'
export const lockedBy = (file) => bridgePid(file, runOf(file))
export function holdLock(file, { run = runOf(file) } = {}) {
  const tmp = `${file}.tmp.${process.pid}.${crypto.randomBytes(4).toString('hex')}`
  const pidText = String(process.pid)
  fs.writeFileSync(tmp, pidText, { mode: 0o600 })
  try {
    for (let attempt = 0; attempt < 4; attempt++) {
      try {
        fs.linkSync(tmp, file)
        process.on('exit', () => { try { if (fs.readFileSync(file, 'utf8') === pidText) fs.unlinkSync(file) } catch {} })
        return
      } catch (e) {
        if (e.code !== 'EEXIST') throw e
        const old = bridgePid(file, run)
        if (old && old !== process.pid) throw new Error(`이미 돌고 있습니다(pid ${old})`)
        if (old === process.pid) return
        try { fs.unlinkSync(file) } catch (u) { if (u.code !== 'ENOENT') throw u }
      }
    }
  } finally {
    try { fs.unlinkSync(tmp) } catch {}
  }
  const old = bridgePid(file, run)
  throw new Error(old ? `이미 돌고 있습니다(pid ${old})` : `잠금 파일을 만들 수 없습니다: ${file}`)
}
