// Exercise the actual CLI, shared SQLite state, browser APIs and MCP transport on loopback.
import assert from 'node:assert/strict'
import {spawn,spawnSync} from 'node:child_process'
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
// As T3 0.1.18 does it: one request key is one message, whatever happens to the connection.
async function sendMessage(state,args,{reply,refuse,lose}) {
  assert.deepEqual(Object.keys(args).sort(),['clientRequestId','message','mode','threadId'])
  assert.equal(args.mode,'queue')
  state.calls.push(args)
  if (state.refusal) return refuse(...state.refusal)
  assert.equal(args.threadId,'one')
  const known = state.inbox.find(m=>m.clientRequestId===args.clientRequestId)
  if (known && known.message!==args.message) return refuse('invalid_request','already used for a different message')
  if (!known) state.inbox.push(args)
  await state.taken?.()
  if (state.lose) { state.lose--; return lose() }
  reply({content:[{type:'text',text:JSON.stringify({
    threadId:'one',messageId:'m'+state.inbox.length,runId:'r3',status:'queued',delivery:'queued',
  })}]})
}
// T3 0.1.18 names launched threads and runs like this, and escapes the names in its links.
function launched(request) {
  const threadId = 'mcp:launch:'+createHash('sha256').update(request).digest('hex')
  return {request,threadId,projectId:'demo',title:'BotTalks · '+request.slice(0,8),status:'running',
    link:'https://app.t3.codes/threads/env-1/'+encodeURIComponent(threadId),runtimeMode:'approval-required',
    latestRunId:'run:thread:'+encodeURIComponent(threadId)+':ordinal:1'}
}
const visible = ({request,...row}) => row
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
        return send({access_token:'fixture',token_type:'Bearer',scope:state.granted || state.scope})
      }
      assert.equal(req.url,'/mcp')
      assert.equal(req.headers.authorization,'Bearer fixture')
      assert.equal(req.headers['t3-mode-limit'],'approval-required/default')
      const {id,method,params} = JSON.parse(body)
      state.trace.push(params?.name || method)
      const reply = result => send({jsonrpc:'2.0',id,result})
      if (method==='initialize') {
        assert.equal(req.headers['mcp-session-id'],undefined)
        state.ids = new Set([id])
        state.sid = state.stateless ? undefined : 'mock-' + (++state.sessions)
        if (state.sid) res.setHeader('mcp-session-id',state.sid)
        return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}})
      }
      assert.equal(req.headers['mcp-session-id'],state.sid)
      assert.equal(req.headers['mcp-protocol-version'],'2025-06-18')
      if (method==='notifications/initialized') return res.writeHead(202).end()
      assert.equal(method,'tools/call')
      assert.ok(!state.ids.has(id),'RPC IDs must be unique in the same session')
      state.ids.add(id)
      if (state.errors.length) return res.writeHead(state.errors.shift()).end()
      const {name,arguments:args} = params
      if (name==='t3_thread_list') {
        assert.equal(args.projectId,'demo')
        if (state.rows) return reply({structuredContent:{projectId:'demo',threads:state.rows
          .filter(r=>!args.clientRequestId || r.request===args.clientRequestId).map(visible)}})
        if (args.clientRequestId) assert.equal(args.clientRequestId,state.lastAttempt)
        const threads = state.empty ? [] : [task]
        return reply({structuredContent:{projectId:'demo',threads}})
      }
      if (name==='t3_thread_read') {
        if (state.rows) return reply({structuredContent:{items:[],
          thread:visible(state.rows.find(r=>r.threadId===args.threadId))}})
        assert.equal(args.threadId,'one')
        assert.equal(args.view,'messages')
        state.limits.push([args.limit,args.maxCharsPerItem])
        if (state.running || args.limit===1) return reply({structuredContent:{
          thread:{...task,status:state.running?'running':'completed'},items:[],
        }})
        const item = {createdBy:'agent',sourceThreadId:'one',runId:'r2',text:'private result',position:2}
        const items = [item,{...item,position:3,createdBy:'user',text:'omit user'},
          {...item,position:4,sourceThreadId:'other',text:'omit other'},
          {...item,position:5,runId:'r1',text:'omit old'}]
        return reply({content:[{type:'text',text:JSON.stringify({
          thread:{...task,latestRunId:state.runId || 'r2',projectId:state.foreign ? 'other' : 'demo'},items,
        })}]})
      }
      if (name==='t3_thread_send') return sendMessage(state,args,{
        reply,lose:()=>res.destroy(),
        refuse:(code,message)=>reply({isError:true,content:[{type:'text',
          text:JSON.stringify({_tag:'OrchestratorMcpFailure',code,message})}]}),
      })
      assert.equal(name,'t3_thread_launch')
      assert.equal(args.projectId,'demo')
      assert.equal(args.runtimeMode,'approval-required')
      if (args.message !== 'only this draft') {
        assert.match(args.message,/^봇톡스 개선 요청/)
        assert.doesNotMatch(args.message,/private result|original|fixture|Bearer/)
        state.improvement = true
      }
      assert.deepEqual(args.workspaceStrategy,{type:'worktree'})
      assert.ok(args.clientRequestId)
      state.lastAttempt = args.clientRequestId
      state.starts++
      if (state.rows) state.rows.push(launched(args.clientRequestId))
      if (state.lost) return res.destroy()
      if (state.rows) {
        const {threadId,link,projectId,latestRunId} = state.rows.at(-1)
        return reply({structuredContent:{threadId,link,projectId,runId:latestRunId,status:'queued'}})
      }
      await sleep(70)
      reply({structuredContent:{...task,status:'running'}})
    } catch (e) { state.error = e; res.writeHead(500).end() }
  })
}

// The real server with a mock T3 and one room.
async function bench(t,{write,messages,people=[],env={}}) {
  const state = {starts:0,trace:[],limits:[],sessions:0,errors:[],calls:[],inbox:[]}
  const mock = mockServer(state)
  const port = await listen(mock)
  const dir = mkdtempSync(join(tmpdir(),'bt-t3-'))
  mkdirSync(join(dir,'rooms'))
  writeFileSync(join(dir,'rooms/demo.json'),JSON.stringify({
    id:'demo',kind:'chat',title:'demo',status:'talking',people,messages,
  }))
  let proc,base,owner
  const log = []
  async function stop(signal) {
    if (proc && proc.exitCode === null && proc.signalCode === null) {
      const done = once(proc,'exit')
      proc.kill(signal)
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
      stdio:['ignore','pipe','pipe'],env:{PATH:process.env.PATH,HOME:dir,...env,BOTTALKS_T3_PROJECT:'demo',
        BOTTALKS_T3_PORT:String(port),BOTTALKS_T3_WRITE:write?'1':'0'},
    })
    for (const out of [proc.stdout,proc.stderr]) out.on('data',chunk=>log.push(chunk))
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
  async function refuse(granted) {
    const {url,access} = await ok(request('t3/connect',{}))
    assert.equal(access,!write?'read':env.BOTTALKS_T3_FULL_ACCESS==='1'?'full':'write')
    const q = new URL(url).searchParams
    Object.assign(state,{granted,challenge:q.get('code_challenge')})
    const r = await fetch(base+'t3/callback?code=fixture&state='+q.get('state'))
    delete state.granted
    assert.equal(r.status,400)
    assert.equal((await ok(run('status'))).mode,'offline')
    return r.text()
  }
  async function connect() {
    const {url} = await ok(request('t3/connect',{}))
    const q = new URL(url).searchParams
    assert.equal(q.get('scope').includes('orchestration:operate'),write)
    assert.equal(q.get('redirect_uri'),base+'t3/callback')
    state.challenge = q.get('code_challenge')
    const callback = key=>fetch(base+'t3/callback?code=fixture&state='+key)
    const stale = await callback('invalid')
    assert.equal(stale.status,400)
    assert.match(await stale.text(),/만료.*10분.*「연결 확인」.*「T3 연결」/)
    assert.equal((await callback(q.get('state'))).status,200)
    assert.equal((await callback(q.get('state'))).status,400)
  }
  return {state,mock,port,dir,path,start,stop,connect,refuse,request,run,ok,log:()=>Buffer.concat(log).toString()}
}

for (const write of [false,true]) test('T3 loopback integration · ' + (write?'supervised':'read-only'), {
  skip:!process.env.BOTTALKS_TEST_BIN && !existsSync(bin) && 'Build bottalks-cli first',timeout:30000,
},async t => {
  const messages = [1,2,3].map(n=>({n,kind:'owner',text:'original '+n,from:'owner',at:Date.now()}))
  const githubEnv = {BOTTALKS_T3_IMPROVE:'1'}
  const {state,dir,path,start,stop,connect,refuse,request,run,ok} = await bench(t,{write,messages,env:githubEnv})
  const center = (args={},token)=>request('t3/center',{action:'overview',...args},token)
  const review = (revision,decision,n=1)=>center({action:'review',room:'demo',n,decision,revision})
  const mainTask = report => report.tasks.find(t=>t.n===1)
  await start()
  const plugin = readFileSync(join(dir,'plugin.token'),'utf8').trim()
  for (const key of ['',plugin]) {
    assert.ok([401,403].includes((await request(path+'1',{action:'status'},key)).status))
    assert.ok([401,403].includes((await request('t3/connect',{},key)).status))
    for(const action of ['overview','analyze','review','audit']) {
      const body = action==='review' ? {action,room:'demo',n:1,decision:'reviewed',revision:'stale'} : {action}
      assert.ok([401,403].includes((await center(body,key)).status))
    }
  }
  const initial = await ok(center())
  assert.deepEqual(initial.tasks,[])
  assert.equal(initial.project,'demo')
  assert.equal(initial.analysis.estimatedKrw,null)
  assert.equal(initial.auditEnabled,false)
  assert.equal((await center({action:'audit'})).status,400)
  assert.equal((await center({action:'audit',root:'unsafe'})).status,422)
  assert.equal((await center({unitCost:100000001})).status,400)
  assert.deepEqual((await ok(run('status'))).history,{events:[],alerts:[]})
  for (const count of [1,2]) {
    const denied = await run('list')
    assert.equal(denied.status,403)
    const {history,code} = await denied.json()
    assert.equal(code,'t3_auth_required')
    assert.equal(history.events[0].outcome,'auth')
    assert.equal(history.alerts.length,count - 1)
  }
  const blocked = await ok(center())
  assert.equal(mainTask(blocked).status,'unlinked')
  assert.deepEqual(blocked.analysis.evaluation,{active:1,recovered:0})
  assert.equal(blocked.analysis.failures,2)
  const choice = write ? /「감독」\(Supervised\)/ : /「읽기 전용」\(Read only\)/
  const full = await refuse(everything)
  assert.match(full,/넓어/)
  assert.match(full,choice)
  if (write) {
    const narrow = await refuse('orchestration:read')
    assert.match(narrow,/부족/)
    assert.match(narrow,choice)
    assert.match(narrow,/「연결 확인」.*「T3 연결」/)
  }
  await connect()
  const listed = await ok(run('list'))
  assert.deepEqual(listed.history.alerts,[{action:'list',outcome:'auth',count:2,recovered:true}])
  assert.deepEqual((await ok(run('status',{},2))).history,{events:[],alerts:[]})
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
    state.trace.length = 0
    state.errors.push(404)
    assert.equal((await ok(launch(3))).link.status,'starting')
    assert.deepEqual(state.trace,['t3_thread_launch'],'never replay writes on session expiry')
  } else {
    assert.equal((await launch(1)).status,403)
    assert.equal(state.starts,0)
    assert.equal((await run('link',{threadId:'other'})).status,403)
    state.foreign = true
    assert.equal((await run('link',id)).status,400)
    state.foreign = false
    state.running = true
    assert.equal((await ok(run('link',id))).link.id,'one')
  }
  state.running = true
  state.trace.length = state.limits.length = 0
  // The supervised branch invalidated the session with the launch 404 above.
  if (write) await ok(run('list'))
  state.trace.length = 0
  for (let i=0;i<5;i++) assert.equal((await ok(run('refresh',id))).link.status,'running')
  assert.deepEqual(state.trace,Array(5).fill('t3_thread_read'))
  assert.deepEqual(state.limits,Array(5).fill([1,64]))
  const active = await ok(center())
  assert.equal(mainTask(active).status,'running')
  assert.equal((await review(mainTask(active).revision,'reviewed')).status,400)
  assert.ok(active.analysis.suggestions.length)
  state.running = false
  state.limits.length = 0
  assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  assert.deepEqual(state.limits,[[1,64],[12,3000]],'load the full preview only at completion')
  const handshake = ['initialize','notifications/initialized']
  state.trace.length = 0
  for (let i=0;i<5;i++) assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  assert.deepEqual(state.trace,Array(5).fill('t3_thread_read'))

  state.trace.length = 0
  // Replay a service outage with real HTTP failures and prove recovery, without re-launching.
  state.errors.push(503,503)
  for (const count of [1,2]) {
    const {history,error} = await ok(run('refresh',id))
    assert.ok(error)
    const first = history.events[0]
    assert.equal(first.outcome,'network')
    assert.equal(first.count,count)
    assert.ok(first.at > 0 && Number.isInteger(first.durationMs))
    assert.equal(history.alerts.some(a=>a.outcome==='network' && !a.recovered),count===2)
  }
  const recovered = await ok(run('refresh',id))
  assert.equal(recovered.history.events[0].outcome,'done')
  assert.ok(recovered.history.events[0].elapsedMs >= 0)
  assert.deepEqual(recovered.history.alerts[0],{action:'refresh',outcome:'network',count:2,recovered:true})
  assert.deepEqual(state.trace,Array(3).fill('t3_thread_read'))
  state.trace.length = 0
  state.errors.push(404)
  assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  assert.deepEqual(state.trace,['t3_thread_read',...handshake,'t3_thread_read'])

  state.trace.length = 0
  state.errors.push(404,404)
  assert.ok((await ok(run('refresh',id))).error)
  assert.deepEqual(state.trace,['t3_thread_read',...handshake,'t3_thread_read'],'retry at most once')

  state.trace.length = 0
  state.errors.push(401)
  assert.equal((await ok(run('refresh',id))).mode,'offline')
  assert.equal((await run('list')).status,403)
  assert.deepEqual(state.trace,[...handshake,'t3_thread_read'])

  await connect()
  state.trace.length = 0
  assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  assert.deepEqual(state.trace,[...handshake,'t3_thread_read'])

  const reconnect = mainTask(await ok(center()))
  assert.ok(reconnect.checks.some(c=>c.action==='list' && c.recurrences===1 && !c.recovered))
  await ok(run('list'))
  const operationCount = state.trace.length
  const report = await ok(center({unitCost:325}))
  assert.equal(report.mode,write?'write':'read')
  assert.equal(report.analysis.estimatedKrw,report.analysis.launches*325)
  assert.ok(report.analysis.launches>0)
  assert.ok(report.analysis.evaluation.recovered>=2)
  assert.ok(report.analysis.attempts>report.analysis.samples)
  assert.doesNotMatch(JSON.stringify(report),/private result|only this draft|original|fixture|Bearer|"one"|"r2"/)
  const first = mainTask(report)
  assert.equal(first.roomTitle,'demo')
  assert.equal(first.decision,'pending')
  assert.equal((await review(first.revision,'approved')).status,400)
  const checked = mainTask(await ok(review(first.revision,'reviewed')))
  assert.equal(checked.decision,'reviewed')
  assert.equal((await review(first.revision,'approved')).status,409)
  state.errors.push(503)
  assert.ok((await ok(run('refresh',id))).error)
  const regressed = mainTask(await ok(center()))
  assert.ok(regressed.checks.some(c=>c.outcome==='network' && !c.recovered && c.recurrences>=1))
  assert.equal((await review(checked.revision,'approved')).status,400)
  await ok(run('refresh',id))
  const approved = mainTask(await ok(review(checked.revision,'approved')))
  assert.equal(approved.decision,'approved')
  assert.ok(approved.decidedAt)
  assert.equal(state.trace.length,operationCount+2,'decisions do not initiate an MCP call')
  const beforeRestart = (await ok(run('status'))).history
  assert.doesNotMatch(JSON.stringify(beforeRestart), /private result|only this draft|original|fixture|Demo|Bearer|"one"/)
  await stop()
  await start()
  const saved = await ok(run('status'))
  assert.deepEqual(saved.history,beforeRestart)
  assert.deepEqual(mainTask(await ok(center())),approved)
  assert.equal(saved.mode,'offline')
  assert.equal(saved.link.id,'one')
  assert.equal(saved.link.summary,undefined)
  state.stateless = true
  await connect()
  state.trace.length = 0
  for (let i=0;i<2;i++) assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  assert.deepEqual(state.trace,[...handshake,'t3_thread_read','t3_thread_read'])
  await connect() // A new grant must also renegotiate a session without a server-issued ID.
  state.trace.length = 0
  assert.equal((await ok(run('refresh',id))).link.summary,'private result')
  assert.deepEqual(state.trace,[...handshake,'t3_thread_read'])
  assert.equal(mainTask(await ok(center())).decision,'approved')
  state.runId = 'r3'
  await ok(run('refresh',id))
  const nextRun = mainTask(await ok(center()))
  assert.equal(nextRun.decision,'pending','a follow-up on the same thread needs a fresh review')
  assert.equal((await review(approved.revision,'reset')).status,409)
  const rejected = mainTask(await ok(review(nextRun.revision,'rejected')))
  assert.equal(rejected.decision,'rejected')
  assert.equal(mainTask(await ok(review(rejected.revision,'reset'))).decision,'pending')
  state.runId = 'r2'
  await ok(run('refresh',id))
  assert.equal((await run('unlink',{threadId:'stale'})).status,400)
  for (let i=0;i<2;i++) assert.ok((await ok(run('share',{...id,text:'public'}))).link.shared)
  const room = await ok(request('rooms/demo'))
  assert.equal(room.messages.length,4)
  assert.equal(room.messages.at(-1).text,'↳ #1 public')
  assert.ok(!JSON.stringify(room).includes('private result'))
  assert.equal((await run('status',{},4)).status,404)
  const proposal = mainTask(await ok(center())).proposal
  const approve = {action:'improve',room:'demo',n:1,proposal:proposal.id,confirm:true}
  assert.equal((await center({...approve,confirm:false})).status,400)
  assert.equal((await center({...approve,prompt:'injected'})).status,422)
  assert.equal((await center(approve,plugin)).status,403)
  if (!write) assert.equal((await center(approve)).status,403)
  else {
    const before = state.starts
    assert.equal((await center({...approve,proposal:'stale'})).status,409)
    state.lost = true
    const attempts = await Promise.all([center(approve),center(approve)])
    assert.equal(attempts.filter(r=>r.ok).length,1)
    assert.equal(state.starts,before+1)
    assert.ok(state.improvement)
    const parked = mainTask(await ok(center())).pilot
    assert.equal(parked.status,'starting')
    await stop()
    await start()
    await connect()
    assert.equal((await center(approve)).status,409)
    const inspect=()=>center({action:'inspect',room:'demo',n:1,request:parked.request})
    const completed = mainTask(await ok(inspect()))
    assert.equal(completed.pilot.status,'done')
    assert.equal(completed.pilot.verified,true)
    assert.equal(completed.pilot.attempts,1)
    assert.equal(completed.decision,'pending')
    const decide=(revision,decision)=>center({action:'review',room:'demo',n:1,revision,decision,improvement:true})
    assert.equal((await decide(completed.pilot.revision,'approved')).status,400)
    const checked=mainTask(await ok(decide(completed.pilot.revision,'reviewed'))).pilot
    state.runId='r4'
    assert.equal((await decide(checked.revision,'approved')).status,409)
    state.runId='r2'
    const accepted=mainTask(await ok(decide(checked.revision,'approved')))
    assert.equal(accepted.pilot.decision,'approved')
    assert.equal(accepted.decision,'pending')
    assert.equal(accepted.proposal,null,'a successful check cannot create a new proposal by itself')
    assert.equal(state.starts,before+1)
    assert.equal((await center(approve)).status,409)
    state.errors.push(503,503)
    await run('list')
    await run('list')
    const later=mainTask(await ok(center()))
    assert.equal(later.proposal.operation,'list')
    assert.notEqual(later.proposal.id,proposal.id)
    // A launch that never reached T3 must not block this message forever.
    const again = {...approve,proposal:later.proposal.id}
    state.lost = state.empty = true
    const lostRun = mainTask(await ok(center(again))).pilot
    assert.equal(lostRun.status,'starting')
    const close = request=>center({action:'close',room:'demo',n:1,request})
    assert.equal((await center({action:'inspect',room:'demo',n:1,request:lostRun.request})).status,400)
    state.empty = false
    assert.equal((await close(lostRun.request)).status,400,'an existing T3 task must be checked, not dropped')
    state.empty = true
    assert.equal((await close(parked.request)).status,409)
    const starts = state.starts
    const closed = mainTask(await ok(close(lostRun.request)))
    assert.equal(closed.pilot.decision,'rejected')
    assert.equal(closed.proposal.operation,'list','unused evidence can be proposed again')
    assert.notEqual(closed.proposal.id,again.proposal)
    assert.equal((await close(lostRun.request)).status,409)
    assert.equal((await center(again)).status,409)
    assert.equal(state.starts,starts,'closing never launches')
    state.empty = false
    await ok(run('list'))
    assert.doesNotMatch(JSON.stringify(accepted),/private result|original|fixture|Bearer/)
  }
  if (write && process.platform !== 'win32') {
    await stop()
    const gh = join(dir,'github-mock')
    writeFileSync(gh,`#!/usr/bin/env node
const path = process.argv.at(-1)
const head = require('node:fs').readFileSync(process.env.HOME+'/sha','utf8')
if (process.argv.slice(2,5).join(' ') !== 'api --method GET' || !['/repos/team/project/pulls/12','/repos/team/project/pulls/12/reviews?per_page=100'].includes(path)) process.exit(2)
const reviews = ['code[bot]','qa[bot]'].map(login=>({user:{login},state:'APPROVED',commit_id:head}))
console.log(JSON.stringify(path.endsWith('12') ? {number:12,state:'open',draft:false,base:{repo:{full_name:'team/project'}},user:{login:'dev'},head:{sha:head}} : reviews))
`,{mode:0o700})
    const sha = join(dir,'sha')
    writeFileSync(sha,'a'.repeat(40))
    Object.assign(githubEnv,{GH_BIN:gh,BOTTALKS_GITHUB_REPO:'team/project',BOTTALKS_GITHUB_REVIEWERS:'code[bot],qa[bot]'})
    await start()
    const task = mainTask(await ok(center()))
    const github = await ok(center({action:'github',number:12}))
    assert.deepEqual(github.votes,[true,true])
    assert.equal((await review(task.revision,'reviewed')).status,400)
    const inspect = proof=>center({action:'review',room:'demo',n:1,revision:task.revision,decision:'reviewed',github:proof})
    assert.equal((await inspect({...github,head:'c'.repeat(40)})).status,400)
    const checked = mainTask(await ok(inspect(github)))
    writeFileSync(sha,'b'.repeat(40))
    assert.equal((await review(checked.revision,'approved')).status,400)
    writeFileSync(sha,'a'.repeat(40))
    const final = mainTask(await ok(review(checked.revision,'approved')))
    assert.deepEqual(final.github,github)
    await connect()
  }
  const unlinked = await ok(run('unlink',id))
  assert.equal(unlinked.link,null)
  assert.equal(mainTask(await ok(center())).status,'unlinked')
  assert.equal((await review(approved.revision,'approved')).status,400)
  assert.equal(unlinked.history.events[0].action,'unlink')
  assert.ok(unlinked.history.events.some(e=>e.action==='share'))
  assert.ok(!JSON.stringify(unlinked.history).includes('public'))
  await ok(request('t3/disconnect',{}))
  assert.equal((await run('list')).status,403)
})

const by = (n,kind,text,more) => ({n,kind,text,from:kind==='owner'?'owner':'A',at:n,...more})
const failed = {to:'a',at:1,state:'failed',why:'off'}
const conversation = [
  by(1,'owner','question',{asks:[{to:'a',at:1,state:'answered',n:2}]}),
  by(2,'talk','a plain answer'),
  by(3,'note','↳ #1 still busy'),
  by(4,'owner','another question',{asks:[{to:'a',at:1,state:'answered',n:5}]}),
  by(5,'talk','its answer',{t3Sent:{thread:'two',at:99}}),
  by(6,'talk','↳ #4 its reply'),
  by(7,'owner','↳ #1 nobody hears this',{asks:[failed]}),
  by(8,'talk','↳ #1 from T3',{t3Share:'1:one'}),
  by(9,'talk','↳ #1 a secret reply'),
]
const participant = {id:'a',name:'A',machine:'tool',state:'joined',token:'participant-key'}
const sendable = [2,9]
const built = {
  skip:!process.env.BOTTALKS_TEST_BIN && !existsSync(bin) && 'Build bottalks-cli first',timeout:60000,
}
async function linked(t,write=true) {
  const it = await bench(t,{write,messages:conversation,people:[participant]})
  await it.start()
  await it.connect()
  await it.ok(it.run('link',{threadId:'one'}))
  const send = (args={},n=1)=>it.run('send',{threadId:'one',n:9,text:'a letter',...args},n)
  const sent = async n=>(await it.ok(it.request('rooms/demo'))).messages.find(m=>m.n===n).t3Sent
  const code = async p => { const r = await p; return [r.status,(await r.json()).code] }
  return {...it,send,sent,code,status:()=>it.ok(it.run('status'))}
}

test('an answer of the room goes to the linked T3 thread once', built, async t => {
  const {state,request,run,ok,send,sent,code,status,dir,log} = await linked(t)
  const plugin = readFileSync(join(dir,'plugin.token'),'utf8').trim()
  assert.equal((await request('rooms/demo/pass',{},participant.token)).status,400,'the room knows this key, but it is not its turn')
  const body = {action:'send',threadId:'one',n:9,text:'x'}
  for (const token of ['',plugin,participant.token]) assert.equal((await request('rooms/demo/t3/1',body,token)).status,403)

  assert.deepEqual((await status()).answers,sendable)
  for (const n of [1,3,4,5,6,7,8,10]) assert.equal((await send({n})).status,400,'message '+n)
  assert.equal((await send({n:9},4)).status,400,'another message with no link of its own')
  assert.equal((await send({threadId:'two'})).status,400,'the link has changed')
  for (const text of ['',' \n ','가'.repeat(8001)]) assert.equal((await send({text})).status,400)
  assert.equal(state.calls.length,0,'nothing of this reached T3')

  // Somebody writes while T3 works. Neither the new message nor the mark may get lost.
  state.taken = ()=>ok(request('rooms/demo/tell',{text:'meanwhile'}))
  const letter = '<b>edited</b> letter\n' + '😀'.repeat(7900)
  const answer = await ok(send({text:letter}))
  state.taken = undefined
  assert.equal(answer.error,null)
  assert.deepEqual([answer.link.id,answer.link.status,answer.link.requestId],['one','running',undefined])
  assert.deepEqual(answer.history.events[0].action,'send')
  assert.deepEqual(state.inbox.map(m=>m.message),[letter],'exactly the confirmed text')
  const mark = await sent(9)
  assert.equal(mark.thread,'one')
  assert.ok((await ok(request('rooms/demo'))).messages.some(m=>m.text==='meanwhile'))

  assert.deepEqual(await code(send()),[409,'t3_send_repeated'],'a second screen does not know the mark yet')
  assert.deepEqual(await code(send({sentAt:mark.at-1})),[409,'t3_send_repeated'])
  assert.equal(state.inbox.length,1)
  await ok(send({sentAt:mark.at}))
  assert.equal(state.inbox.length,2,'the owner asked for it')
  assert.notEqual(state.inbox[0].clientRequestId,state.inbox[1].clientRequestId)

  // Two clicks at the same time.
  state.taken = ()=>sleep(300)
  const twice = await Promise.all([code(send({n:2})),code(send({n:2}))])
  assert.deepEqual(twice.sort((a,b)=>a[0]-b[0]),[[200,undefined],[400,'t3_busy']])
  assert.equal(state.inbox.length,3)

  const {DatabaseSync} = await import('node:sqlite')
  const db = new DatabaseSync(join(dir,'bottalks.db'),{readOnly:true})
  const stored = JSON.stringify(db.prepare('SELECT * FROM kv_store').all())
  db.close()
  assert.match(stored,/"send\\?"/)
  assert.doesNotMatch(stored+log(),/letter|secret|plain answer|fixture/)
  assert.equal((await ok(run('unlink',{threadId:'one'}))).link,null)
  assert.equal((await send({n:2})).status,400,'the link is gone')
})

test('a result of T3 is shared once, and again after an answer went back', built, async t => {
  const {state,request,run,ok,send} = await linked(t)
  const shares = async()=>(await ok(request('rooms/demo'))).messages.filter(m=>m.t3Share).map(m=>m.text)
  const share = async text=>(await ok(run('share',{threadId:'one',text}))).link.shared
  const before = ['↳ #1 from T3']
  assert.ok((await ok(run('refresh',{threadId:'one'}))).link.shared,'an answer to another task says nothing about this one')
  assert.ok(await share('first'))
  assert.deepEqual(await shares(),before)

  state.runId = 'r3'
  await ok(send())
  assert.equal((await run('share',{threadId:'one',text:'too soon'})).status,400,'T3 is still working')
  const next = (await ok(run('refresh',{threadId:'one'}))).link
  assert.deepEqual([next.status,next.shared],['done',false])
  assert.ok(await share('second'))
  assert.ok(await share('second again'))
  assert.deepEqual(await shares(),[...before,'↳ #1 second'])
  assert.ok((await ok(run('refresh',{threadId:'one'}))).link.shared)
  const overview = (await ok(request('t3/center',{action:'overview'}))).tasks.find(task=>task.n===1)
  assert.equal(overview.shared,true)

  await ok(send({n:2}))
  assert.equal((await ok(run('refresh',{threadId:'one'}))).link.shared,false)
  assert.ok(await share('third'))
  assert.deepEqual(await shares(),[...before,'↳ #1 second','↳ #1 third'])
})

test('a refusal of T3 is told in our own words and not tried again', built, async t => {
  const {state,mock,port,send,sent,code,status,connect,log} = await linked(t)
  const quoted = 'Refused: "a letter" for '
  for (const [refusal,expected] of [
    [['runtime_mode_escalation_denied',quoted],'t3_send_mode'],
    [['interaction_mode_escalation_denied',quoted],'t3_send_mode'],
    [['invalid_request','Nothing was sent: thread one is waiting on a question, and a message cannot reach it.'],'t3_send_waiting'],
    [['thread_not_found',quoted],'t3_send_missing'],
    [['thread_not_sendable',quoted],'t3_send_closed'],
    [['invalid_request',quoted],'t3_send_denied'],
  ]) {
    state.refusal = refusal
    state.calls.length = 0
    const response = await send()
    assert.equal(response.status,200)
    const answer = await response.json()
    assert.equal(answer.code,expected)
    assert.match(answer.error,/보내지 않았습니다/)
    assert.doesNotMatch(JSON.stringify(answer),/letter|Refused|Nothing was sent/)
    assert.equal(answer.link.status,'done','ready for another try')
    assert.equal(state.calls.length,1,expected)
  }
  assert.doesNotMatch(log(),/letter|Refused/)
  state.refusal = undefined

  // T3 is not running.
  state.calls.length = 0
  mock.closeAllConnections()
  await new Promise(resolve=>mock.close(resolve))
  assert.deepEqual(await code(send()),[200,'t3_send_offline'])
  assert.equal((await status()).link.status,'done')
  mock.listen(port,'127.0.0.1')
  await once(mock,'listening')
  state.errors.push(401)
  assert.deepEqual(await code(send()),[200,'t3_send_offline'],'the permission has ended')
  assert.deepEqual(await code(send()),[403,'t3_auth_required'])
  assert.equal(state.calls.length,0)
  assert.equal(await sent(9),undefined)
  await connect()
  assert.deepEqual(await code(send()),[200,undefined])
  assert.equal(state.inbox.length,1)
})

test('an unclear result waits for the owner, also after a restart', built, async t => {
  const {state,dir,request,run,ok,send,sent,code,status,start,stop,connect} = await linked(t)
  // The answer gets lost once or twice: the same request finds out what happened.
  state.lose = 2
  assert.deepEqual(await code(send()),[200,undefined])
  assert.equal(state.calls.length,3)
  assert.equal(new Set(state.calls.map(c=>c.clientRequestId)).size,1)
  assert.equal(state.inbox.length,1)
  // An old session ends before the message is looked at.
  state.errors.push(404)
  assert.deepEqual(await code(send({n:2})),[200,undefined])
  assert.equal(state.inbox.length,2)

  async function unclear(sentAt) {
    const open = (await status()).link
    assert.equal(open.status,'sendUnconfirmed')
    assert.equal(open.n,9)
    const calls = state.calls.length
    assert.deepEqual(await code(send({sentAt})),[409,'t3_send_unconfirmed'])
    assert.deepEqual(await code(run('unlink',{threadId:'one'})),[409,'t3_send_unconfirmed'])
    assert.equal((await ok(run('refresh',{threadId:'one'}))).link.status,'sendUnconfirmed')
    assert.equal((await run('clearOutgoing',{requestId:'stale'})).status,400)
    assert.equal(state.calls.length,calls,'nothing is sent by itself')
    return {requestId:open.requestId}
  }
  let {at} = await sent(9)
  state.calls.length = 0
  state.lose = 3
  const lost = await ok(send({sentAt:at}))
  assert.equal(lost.code,'t3_send_unconfirmed')
  assert.equal(lost.history.events[0].outcome,'unknown')
  assert.equal(state.calls.length,3,'at most three tries')
  await unclear(at)
  await stop()
  await start()
  const closed = await status()
  assert.equal(closed.mode,'offline')
  assert.equal(closed.link.status,'sendUnconfirmed')
  assert.equal((await ok(run('clearOutgoing',{requestId:closed.link.requestId}))).link.status,'done','T3 is not needed for this')
  await connect()
  assert.equal(state.calls.length,3)
  assert.equal((await sent(9)).at,at)

  // The program dies while T3 has the message.
  state.taken = ()=>stop('SIGKILL')
  await assert.rejects(send({sentAt:at}))
  state.taken = undefined
  await start()
  await connect()
  await ok(run('clearOutgoing',await unclear(at)))

  // T3 has it, but the room cannot be saved.
  const {DatabaseSync} = await import('node:sqlite')
  const sql = text => {
    const db = new DatabaseSync(join(dir,'bottalks.db'))
    db.exec('PRAGMA busy_timeout=2000;'+text)
    db.close()
  }
  state.taken = ()=>sql("CREATE TRIGGER full BEFORE UPDATE ON rooms BEGIN SELECT RAISE(ABORT,'disk full'); END")
  const unsaved = await ok(send({sentAt:at}))
  state.taken = undefined
  sql('DROP TRIGGER full')
  assert.equal(unsaved.code,'t3_send_unsaved')
  assert.equal((await sent(9)).at,at)
  await ok(run('clearOutgoing',await unclear(at)))
  await ok(send({sentAt:at}))
  assert.ok((await sent(9)).at>at)
  assert.equal((await ok(request('rooms/demo'))).messages.length,conversation.length)
})

test('without the write switch no answer can be sent', built, async t => {
  const {state,send,status} = await linked(t,false)
  const {mode,answers} = await status()
  assert.deepEqual([mode,answers],['read',undefined])
  assert.equal((await send()).status,403)
  assert.equal(state.calls.length,0)
})

const everything = 'orchestration:read orchestration:operate settings:write source-control:write'
test('the owner can let T3 hand out Full access, and work still starts supervised', built, async t => {
  const env = {BOTTALKS_T3_FULL_ACCESS:'1'}
  const {state,start,connect,refuse,run,ok} = await bench(t,{write:true,messages:originals(1),env})
  await start()
  // Only the two extra rights of that level are let in.
  const choice = /「감독」\(Supervised\)/
  const wider = await refuse(everything+' terminal:operate')
  assert.match(wider,/넓어/)
  assert.match(wider,choice)
  const narrow = await refuse('orchestration:read')
  assert.match(narrow,/부족/)
  assert.match(narrow,choice)
  state.granted = everything
  await connect()
  assert.equal((await ok(run('status'))).mode,'write')
  // The mock turns away a launch or a request that asks for more than supervised work.
  assert.equal((await ok(run('launch',{prompt:'only this draft'}))).link.id,'one')
  assert.equal(state.starts,1)
  assert.deepEqual([...new Set(state.trace)].filter(name=>name.startsWith('t3_')),['t3_thread_launch'])
})

test('Full access stays refused on a server that only reads', built, async t => {
  const {start,connect,refuse,run,ok} = await bench(t,{write:false,messages:originals(1),env:{BOTTALKS_T3_FULL_ACCESS:'1'}})
  await start()
  assert.match(await refuse(everything),/「읽기 전용」\(Read only\)/)
  await connect()
  assert.equal((await ok(run('status'))).mode,'read')
})

const originals = n => Array.from({length:n},(_,i)=>({n:i+1,kind:'owner',text:'original '+(i+1),from:'owner',at:Date.now()}))

test('a launch is linked under the names that T3 gives to threads and runs', built, async t => {
  const {state,start,connect,run,ok,request} = await bench(t,{write:true,messages:originals(1)})
  state.rows = []
  await start()
  await connect()
  const {link,error} = await ok(run('launch',{prompt:'only this draft'}))
  assert.equal(error,null)
  const [{threadId,link:url}] = state.rows
  assert.deepEqual([link.id,link.url,link.status],[threadId,url,'running'])
  state.rows[0].waitingForInput = true
  assert.equal((await ok(run('refresh',{threadId}))).link.status,'needs_input')
  state.rows[0].status = 'completed'
  delete state.rows[0].waitingForInput
  // A decision holds only while the run is known to be the same.
  const revision = async () => {
    await ok(run('refresh',{threadId}))
    return (await ok(request('t3/center',{action:'overview'}))).tasks[0].revision
  }
  assert.equal(await revision(),await revision())
})

test('an analysis reads T3 once and brings the linked tasks up to date', built, async t => {
  const audited = mkdtempSync(join(tmpdir(),'bt-audit-'))
  t.after(()=>rmSync(audited,{recursive:true,force:true}))
  const git = (...args) => assert.equal(spawnSync('git',['-c','user.name=t','-c','user.email=t@localhost',...args],{cwd:audited}).status,0)
  writeFileSync(join(audited,'a.txt'),'one\n')
  git('init','-q')
  git('add','.')
  git('commit','-qm','first')
  writeFileSync(join(audited,'a.txt'),'one\ntwo\n')
  const {state,start,connect,run,ok,request,mock} = await bench(t,{write:true,messages:originals(4),env:{BOTTALKS_T3_AUDIT_ROOT:audited}})
  const analyze = () => ok(request('t3/center',{action:'analyze'}))
  const of = (report,n) => report.tasks.find(task=>task.n===n)
  state.rows = []
  await start()

  // Not connected yet: the checkout is still inspected.
  const offline = await analyze()
  assert.match(offline.scan.error,/다시 승인/)
  assert.deepEqual([offline.audit.added,offline.audit.removed],[1,0])
  await connect()
  await ok(run('launch',{prompt:'only this draft'},1))
  state.lost = true
  assert.equal((await ok(run('launch',{prompt:'only this draft'},2))).link.status,'starting')
  state.lost = false
  state.rows[0].waitingForInput = true
  state.rows.push({...launched('elsewhere'),title:'Started in T3'})

  state.trace.length = 0
  const first = await analyze()
  assert.deepEqual(state.trace,['t3_thread_list','t3_thread_list'],'one list, and one lookup for the unclear launch')
  assert.equal(first.scan.error,null)
  assert.deepEqual([first.scan.checked,first.scan.changed,first.scan.found],[2,1,1])
  assert.deepEqual(first.scan.others.map(o=>o.title),['Started in T3'])
  assert.equal(first.scan.othersTotal,1)
  assert.equal(of(first,1).status,'needs_input')
  assert.equal(of(first,1).url,state.rows[0].link)
  assert.equal(of(first,1).history.events[0].action,'refresh')
  assert.equal(of(first,2).status,'running')
  assert.equal(of(first,2).history.events[0].action,'link')
  assert.equal(first.audit.files.length,1)
  assert.equal(state.starts,2,'an analysis never starts a task')

  // Nothing new: no new history, and a finished task keeps its review.
  delete state.rows[0].waitingForInput
  state.rows[0].status = 'completed'
  const done = of(await analyze(),1)
  assert.equal(done.status,'done')
  const again = await analyze()
  assert.deepEqual([again.scan.checked,again.scan.changed,again.scan.found],[2,0,0])
  assert.deepEqual(of(again,1).history,done.history)
  assert.equal(of(again,1).revision,done.revision)

  state.rows[1].status = 'failed'
  assert.equal(of(await analyze(),2).history.events[0].outcome,'failed')

  // The tasks keep their places, also when T3 no longer lists one of them.
  await ok(run('refresh',{threadId:state.rows[0].threadId},1))
  assert.deepEqual((await analyze()).tasks.map(task=>task.n),[1,2])
  state.rows.splice(1,1)
  const less = await analyze()
  assert.deepEqual([less.scan.checked,less.scan.missing],[1,1])
  assert.equal(of(less,2).status,'failed')

  mock.closeAllConnections()
  await new Promise(resolve=>mock.close(resolve))
  const down = await analyze()
  assert.match(down.scan.error,/응답하지 않습니다/)
  assert.equal(of(down,1).status,'done','what is known stays')
  assert.ok(down.audit)
})
