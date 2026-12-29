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
        if (args.clientRequestId) assert.equal(args.clientRequestId,state.lastAttempt)
        const threads = state.empty ? [] : [task]
        return reply({structuredContent:{projectId:'demo',threads}})
      }
      if (name==='t3_thread_read') {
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
      if (state.lost) return res.destroy()
      await sleep(70)
      reply({structuredContent:{...task,status:'running'}})
    } catch (e) { state.error = e; res.writeHead(500).end() }
  })
}

for (const write of [false,true]) test('T3 loopback integration · ' + (write?'supervised':'read-only'), {
  skip:!process.env.BOTTALKS_TEST_BIN && !existsSync(bin) && 'Build bottalks-cli first',timeout:30000,
},async t => {
  const state = {starts:0,trace:[],limits:[],sessions:0,errors:[]}
  const mock = mockServer(state)
  const port = await listen(mock)
  const dir = mkdtempSync(join(tmpdir(),'bt-t3-'))
  mkdirSync(join(dir,'rooms'))
  const messages = [1,2,3].map(n=>({n,kind:'owner',text:'original '+n,from:'owner',at:Date.now()}))
  writeFileSync(join(dir,'rooms/demo.json'),JSON.stringify({
    id:'demo',kind:'chat',title:'demo',status:'talking',people:[],messages,
  }))
  let proc,base,owner
  const githubEnv = {BOTTALKS_T3_IMPROVE:'1'}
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
      stdio:'ignore',env:{PATH:process.env.PATH,HOME:dir,...githubEnv,BOTTALKS_T3_PROJECT:'demo',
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
  const center = (args={},token=owner)=>request('t3/center',{action:'overview',...args},token)
  const review = (revision,decision,n=1)=>center({action:'review',room:'demo',n,decision,revision})
  const mainTask = report => report.tasks.find(t=>t.n===1)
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
    for(const action of ['overview','review','audit']) {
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
