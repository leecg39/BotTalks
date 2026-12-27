// Exercise the actual CLI, shared SQLite state, browser APIs and MCP transport on loopback.
import assert from 'node:assert/strict'
import {spawn} from 'node:child_process'
import {createHash} from 'node:crypto'
import {once} from 'node:events'
import {existsSync, mkdtempSync, readFileSync, mkdirSync, writeFileSync, rmSync} from 'node:fs'
import {createServer} from 'node:http'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {setTimeout as sleep} from 'node:timers/promises'
import test from 'node:test'

const bin = process.env.BOTTALKS_TEST_BIN || join(import.meta.dirname, '..', 'target', 'debug',
  process.platform === 'win32' ? 'bottalks.exe' : 'bottalks')
const address = port => 'http://127.0.0.1:' + port
async function listen(server) {
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  return server.address().port
}
const task = {threadId:'one',projectId:'demo',status:'completed',title:'Demo',latestRunId:'r2'}
function mockServer(state) {
  return createServer(async (req,res) => {
    try {
      let body = ''
      for await (const chunk of req) body += chunk
      const send = obj => {
        res.writeHead(200,{'Content-Type':'application/json'})
        res.end(JSON.stringify(obj))
      }
      if (req.url === '/oauth/mcp/register') {
        const client = JSON.parse(body)
        state.scope = client.scope
        return send({...client,client_id:'test'})
      }
      if (req.url === '/oauth/mcp/token') {
        const form = new URLSearchParams(body)
        const challenge = createHash('sha256').update(form.get('code_verifier')).digest('base64url')
        assert.equal(challenge,state.challenge)
        return send({access_token:'fixture',token_type:'Bearer',scope:state.scope})
      }
      assert.equal(req.url,'/mcp')
      assert.equal(req.headers.authorization,'Bearer fixture')
      assert.equal(req.headers['t3-mode-limit'],'approval-required/default')
      const {id,method,params} = JSON.parse(body)
      const reply = result => send({jsonrpc:'2.0',id,result})
      if (method==='initialize') {
        res.setHeader('mcp-session-id','mock')
        return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}})
      }
      assert.equal(req.headers['mcp-session-id'],'mock')
      if (method==='notifications/initialized') return res.writeHead(202).end()
      assert.equal(method,'tools/call')
      const {name,arguments:args} = params
      if (name==='t3_thread_list') {
        assert.equal(args.projectId,'demo')
        if (args.clientRequestId) assert.equal(args.clientRequestId,state.lastAttempt)
        const threads = state.empty ? [] : [task]
        return reply({structuredContent:{projectId:'demo',threads}})
      }
      if (name==='t3_thread_read') {
        assert.equal(args.threadId,'one')
        assert.equal(args.view,'messages')
        const item = {createdBy:'agent',sourceThreadId:'one',runId:'r2',text:'private result',position:2}
        const items = [item,{...item,position:3,createdBy:'user',text:'omit user'},
          {...item,position:4,sourceThreadId:'other',text:'omit other'},
          {...item,position:5,runId:'r1',text:'omit old'}]
        return reply({content:[{type:'text',text:JSON.stringify({
          thread:{...task,projectId:state.foreign ? 'other' : 'demo'},items,
        })}]})
      }
      assert.equal(name,'t3_thread_launch')
      assert.equal(args.projectId,'demo')
      assert.equal(args.runtimeMode,'approval-required')
      assert.equal(args.message,'only this draft')
      assert.deepEqual(args.workspaceStrategy,{type:'worktree'})
      assert.ok(args.clientRequestId)
      state.lastAttempt = args.clientRequestId
      state.starts++
      if (state.lost) return res.destroy()
      await sleep(70)
      reply({structuredContent:{...task,status:'running'}})
    } catch (e) { state.error = e; res.writeHead(500).end() }
  })
}

for (const write of [false,true]) test('T3 loopback integration · ' + (write?'supervised':'read-only'), {
  skip:!process.env.BOTTALKS_TEST_BIN && !existsSync(bin) && 'Build bottalks-cli first',timeout:30000,
},async t => {
  const state = {starts:0}
  const mock = mockServer(state)
  const port = await listen(mock)
  const dir = mkdtempSync(join(tmpdir(),'bt-t3-'))
  mkdirSync(join(dir,'rooms'))
  const messages = [1,2,3].map(n=>({n,kind:'owner',text:'original '+n,from:'owner',at:Date.now()}))
  writeFileSync(join(dir,'rooms/demo.json'),JSON.stringify({
    id:'demo',kind:'chat',title:'demo',status:'talking',people:[],messages,
  }))
  let proc,base,owner
  async function stop() {
    if (proc && proc.exitCode === null && proc.signalCode === null) {
      const done = once(proc,'exit')
      proc.kill()
      await done
    }
  }
  t.after(async()=>{
    await stop()
    mock.close()
    rmSync(dir,{recursive:true,force:true})
    if (state.error) throw state.error
  })
  async function start() {
    const lease = createServer()
    const p = await listen(lease)
    await new Promise(resolve=>lease.close(resolve))
    base = address(p)+'/api/'
    proc = spawn(bin,['serve','--home',dir,'--port',String(p),'--no-guest','--no-builtin-runners'],{
      stdio:'ignore',env:{PATH:process.env.PATH,HOME:dir,BOTTALKS_T3_PROJECT:'demo',
        BOTTALKS_T3_PORT:String(port),BOTTALKS_T3_WRITE:write?'1':'0'},
    })
    for (let i=0;i<130;i++) {
      if (proc.exitCode!==null) assert.fail('CLI stopped before startup')
      if (await fetch(address(p)+'/').then(r=>r.ok).catch(()=>false)) break
      await sleep(40)
    }
    owner = readFileSync(join(dir,'owner.token'),'utf8').trim()
  }
  const request = (path,body,token=owner) => fetch(base+path,{
    headers:{'x-agenttalk':token,'content-type':'application/json'},
    method:body?'POST':'GET',body:JSON.stringify(body),
  })
  const path = 'rooms/demo/t3/'
  const run = (action,args={},n=1)=>request(path+n,{action,...args})
  async function ok(p) {
    const r = await p
    assert.equal(r.status,200)
    return r.json()
  }
  async function connect() {
    const {url} = await ok(request('t3/connect',{}))
    const q = new URL(url).searchParams
    assert.equal(q.get('scope').includes('orchestration:operate'),write)
    assert.equal(q.get('redirect_uri'),base+'t3/callback')
    state.challenge = q.get('code_challenge')
    const callback = key=>fetch(base+'t3/callback?code=fixture&state='+key)
    assert.equal((await callback('invalid')).status,400)
    assert.equal((await callback(q.get('state'))).status,200)
    assert.equal((await callback(q.get('state'))).status,400)
  }
  await start()
  const plugin = readFileSync(join(dir,'plugin.token'),'utf8').trim()
  for (const key of ['',plugin]) {
    assert.ok([401,403].includes((await request(path+'1',{action:'status'},key)).status))
    assert.ok([401,403].includes((await request('t3/connect',{},key)).status))
  }
  assert.equal((await run('list')).status,403)
  await connect()
  assert.equal((await ok(run('status'))).mode,write?'write':'read')
  const launch = n=>run('launch',{prompt:'only this draft'},n)
  const id = {threadId:'one'}
  if (write) {
    const requests = await Promise.all([launch(1),launch(1)])
    assert.deepEqual(requests.map(r=>r.status).sort(),[200,400])
    assert.equal(state.starts,1)
    assert.equal((await run('share',{...id,text:'too soon'})).status,400)
    state.lost = true
    const lost = await ok(launch(2))
    assert.equal(lost.link.status,'starting')
    assert.equal((await launch(2)).status,400)
    const reset = {requestId:lost.link.requestId}
    assert.equal((await run('clearPending',reset,2)).status,400)
    assert.equal((await ok(run('link',id,2))).link.id,'one')
    const empty = await ok(launch(3))
    state.empty = true
    assert.equal((await run('clearPending',reset,3)).status,400)
    assert.equal((await ok(run('clearPending',{requestId:empty.link.requestId},3))).link,null)
    state.empty = false
    assert.equal(state.starts,3)
  } else {
    assert.equal((await launch(1)).status,403)
    assert.equal(state.starts,0)
    assert.equal((await run('link',{threadId:'other'})).status,403)
    state.foreign = true
    assert.equal((await run('link',id)).status,400)
    state.foreign = false
    assert.equal((await ok(run('link',id))).link.id,'one')
  }
  assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  await stop()
  await start()
  const saved = await ok(run('status'))
  assert.equal(saved.mode,'offline')
  assert.equal(saved.link.id,'one')
  assert.equal(saved.link.summary,undefined)
  await connect()
  assert.equal((await run('unlink',{threadId:'stale'})).status,400)
  for (let i=0;i<2;i++) assert.ok((await ok(run('share',{...id,text:'public'}))).link.shared)
  const room = await ok(request('rooms/demo'))
  assert.equal(room.messages.length,4)
  assert.equal(room.messages.at(-1).text,'↳ #1 public')
  assert.ok(!JSON.stringify(room).includes('private result'))
  assert.equal((await run('status',{},4)).status,404)
  assert.equal((await ok(run('unlink',id))).link,null)
  await ok(request('t3/disconnect',{}))
  assert.equal((await run('list')).status,403)
})
