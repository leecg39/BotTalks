// A mock T3 and an isolated BotTalks server for the improvement loop. No real job is ever started.
import assert from 'node:assert/strict'
import {spawn} from 'node:child_process'
import {createHash} from 'node:crypto'
import {once} from 'node:events'
import {existsSync,mkdtempSync,mkdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs'
import {createServer} from 'node:http'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {DatabaseSync} from 'node:sqlite'
import {setTimeout as sleep} from 'node:timers/promises'

const bin = process.env.BOTTALKS_TEST_BIN || join(import.meta.dirname,'../../target/debug',process.platform === 'win32' ? 'bottalks.exe' : 'bottalks')
export const skip = !existsSync(bin) && 'Build bottalks-cli first'
const listen = async server => { server.listen(0,'127.0.0.1'); await once(server,'listening'); return server.address().port }
export const PRIVATE = 'private answer of the agent'

function mockT3(state) {
  return createServer(async (req,res) => {
    let body = ''
    for await (const chunk of req) body += chunk
    const send = obj => { res.writeHead(200,{'Content-Type':'application/json'}); res.end(JSON.stringify(obj)) }
    if (req.url === '/oauth/mcp/register') { const c = JSON.parse(body); state.scope = c.scope; return send({...c,client_id:'test'}) }
    if (req.url === '/oauth/mcp/token') return send({access_token:'fixture',token_type:'Bearer',scope:state.scope})
    const {id,method,params} = JSON.parse(body)
    const reply = result => send({jsonrpc:'2.0',id,result})
    if (method === 'initialize') return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}})
    if (method === 'notifications/initialized') return res.writeHead(202).end()
    const {name,arguments:args} = params
    state.calls.push(name)
    const show = ({request,...row}) => ({link:'t3-thread://v2/env/'+row.threadId,...row})
    const refuse = (code,message) => reply({isError:true,content:[{type:'text',text:JSON.stringify({_tag:'OrchestratorMcpFailure',code,message})}]})
    if (name === 't3_thread_list') {
      if (!args.clientRequestId && state.delays.length) await sleep(state.delays.shift())
      const fault = (args.clientRequestId ? state.lookups : state.lists).shift()
      if (fault) return res.writeHead(fault).end()
      return reply({structuredContent:{projectId:'demo',threads:state.rows.filter(r => !args.clientRequestId || r.request === args.clientRequestId).map(show)}})
    }
    if (name === 't3_thread_read') {
      const row = state.rows.find(r => r.threadId === args.threadId)
      if (!row || state.gone.has(row.threadId)) return refuse('thread_not_found','no such thread')
      const fault = state.broken.has(row.threadId) ? 500 : state.reads.shift()
      if (fault) return res.writeHead(fault).end()
      return reply({structuredContent:{thread:show(row),items:row.status === 'completed' && args.limit > 1
        ? [{createdBy:'agent',sourceThreadId:row.threadId,runId:row.latestRunId,text:PRIVATE,position:1}] : []}})
    }
    assert.equal(name,'t3_thread_launch')
    state.prompts.push(args.message)
    if (state.launch === 'refuse') return refuse('invalid_request','no model is configured')
    if (state.launch !== 'vanish') state.rows.push({request:args.clientRequestId,projectId:'demo',title:args.title,status:'running',
      threadId:'mcp:launch:'+createHash('sha256').update(args.clientRequestId).digest('hex'),latestRunId:'run:'+args.clientRequestId})
    if (state.launch === 'unsure') { state.late = state.rows.pop(); return refuse('orchestration_error','the thread could not be prepared in time') }
    if (state.launch) return res.destroy()
    reply({structuredContent:show(state.rows.at(-1))})
  })
}

export async function lab(t,{messages=3}={}) {
  const state = {calls:[],rows:[],lists:[],reads:[],prompts:[],lookups:[],delays:[],gone:new Set(),broken:new Set(),launch:null}
  const mock = mockT3(state)
  const port = await listen(mock)
  const dir = mkdtempSync(join(tmpdir(),'bt-improve-'))
  mkdirSync(join(dir,'rooms'))
  writeFileSync(join(dir,'rooms/demo.json'),JSON.stringify({id:'demo',kind:'chat',title:'demo',status:'talking',people:[],
    messages:Array.from({length:messages},(_,i) => i+1).map(n => ({n,kind:'owner',text:'secret question '+n,from:'owner',at:n}))}))
  let proc,base,owner
  async function stop() {
    if (!proc || proc.exitCode !== null) return
    const done = once(proc,'exit'); proc.kill(); await done
  }
  t.after(async () => { await stop(); mock.close(); mock.closeAllConnections(); rmSync(dir,{recursive:true,force:true}) })
  async function start() {
    const lease = createServer(), p = await listen(lease)
    await new Promise(done => lease.close(done))
    base = `http://127.0.0.1:${p}/api/`
    proc = spawn(bin,['serve','--home',dir,'--port',String(p),'--no-guest','--no-builtin-runners'],{stdio:'ignore',
      env:{PATH:process.env.PATH,HOME:dir,BOTTALKS_T3_PROJECT:'demo',BOTTALKS_T3_PORT:String(port),BOTTALKS_T3_WRITE:'1',BOTTALKS_T3_IMPROVE:'1'}})
    for (let i = 0; i < 200 && !await fetch(base+'hello').then(r => r.ok).catch(() => false); i++) await sleep(40)
    owner = readFileSync(join(dir,'owner.token'),'utf8').trim()
    await connect()
  }
  async function connect() {
    const {url} = await ok(post('t3/connect',{}))
    const q = new URL(url).searchParams
    assert.equal((await fetch(base+'t3/callback?code=fixture&state='+q.get('state'))).status,200)
  }
  const post = (path,body) => fetch(base+path,{method:'POST',headers:{'x-agenttalk':owner,'content-type':'application/json'},body:JSON.stringify(body)})
  const ok = async p => { const r = await p; const data = await r.json(); assert.equal(r.status,200,JSON.stringify(data)); return data }
  const center = (action,args={}) => post('t3/center',{action,...args})
  const at = (report,n) => report.tasks.find(x => x.n === n)
  const get = async (n=1) => at(await ok(center('overview')),n)
  // Two failures in a row make one registered problem.
  async function fail(n=1,code=503) { for (let i = 0; i < 2; i++) { state.lists.push(code); await post('rooms/demo/t3/'+n,{action:'list'}); await sleep(3) } }
  const improve = async (n=1) => center('improve',{room:'demo',n,proposal:(await get(n)).proposal?.id || 'none',confirm:true})
  const inspect = async (n=1) => at(await ok(center('inspect',{room:'demo',n,request:(await get(n)).pilot.request})),n)
  const close = async (n=1) => center('close',{room:'demo',n,request:(await get(n)).pilot.request})
  const decide = async (decision,n=1) => { await sleep(3); return at(await ok(center('review',{room:'demo',n,revision:(await get(n)).pilot.revision,decision,improvement:true})),n) }
  const finish = (status='completed') => { state.rows.at(-1).status = status }
  // One whole attempt. `good` says whether the check after it succeeds.
  async function attempt(good,n=1) {
    await ok(improve(n)); finish()
    if (!good) state.lists.push(503,503,503,503,503)
    const seen = await inspect(n)
    state.lists.length = 0
    assert.equal(seen.pilot.verified,good)
    if (!good) return decide('rejected',n)
    await decide('reviewed',n)
    return decide('approved',n)
  }
  // Writes straight to the store, as an older version or a broken disk would.
  async function put(key,json,n=1) {
    await stop()
    const db = new DatabaseSync(join(dir,'bottalks.db'))
    db.prepare('INSERT OR REPLACE INTO kv_store(key,json,updated_at) VALUES(?,?,?)').run(`t3:${Buffer.from('demo').toString('hex')}:${n}:http://127.0.0.1:${port}:demo${key}`,json,Date.now())
    db.close()
    await start()
  }
  const run = (action,args={},n=1) => post('rooms/demo/t3/'+n,{action,...args})
  // A task of the message itself, not an improvement.
  const link = async (threadId,status,n=1) => {
    state.rows.push({projectId:'demo',title:'own task',status,threadId,latestRunId:'own-'+threadId})
    return ok(run('link',{threadId},n))
  }
  await start()
  return {state,start,stop,connect,run,link,post,ok,center,get,fail,improve,inspect,close,decide,finish,attempt,put,at}
}
