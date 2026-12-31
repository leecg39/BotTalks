// The improvement loop of the development center against a mock T3: propose, approve, run, check, decide, repeat.
import assert from 'node:assert/strict'
import {setTimeout as sleep} from 'node:timers/promises'
import test from 'node:test'
import {PRIVATE,lab,skip} from './helpers/t3-lab.mjs'

const scenario = (name,run,options) => test('T3 improvement · ' + name,{skip,timeout:90000},async t => run(await lab(t,options)))
const bad = async p => { const r = await p; assert.ok(r.status >= 400 && r.status < 500,'status '+r.status); return (await r.json()).error }

scenario('memory-kept · an earlier attempt and its result stay after the next one starts, also after a restart', async x => {
  await x.fail(); await x.attempt(true); await x.fail(); await x.ok(x.improve())
  await x.stop(); await x.start()
  const {pilot} = await x.get()
  assert.equal(pilot.attempts,2)
  assert.equal(pilot.past.length,1)
  const [first] = pilot.past
  assert.equal(first.verified,true); assert.equal(first.decision,'approved'); assert.equal(first.operation,'list')
  assert.ok(first.started > 0 && first.title)
})
scenario('memory-used · the next request says how the last attempt ended, in fixed words only', async x => {
  await x.fail()
  const before = await x.get()
  assert.doesNotMatch(before.proposal.prompt,/지난 시도/)
  await x.attempt(true); await x.fail()
  const {proposal} = await x.get()
  assert.match(proposal.prompt,/지난 시도/); assert.match(proposal.prompt,/재발/); assert.equal(proposal.attempt,2)
  await x.attempt(false); await x.fail()
  assert.match((await x.get()).proposal.prompt,/지난 시도/)
  await x.ok(x.improve())
  for (const text of x.state.prompts) assert.doesNotMatch(text,new RegExp(PRIVATE+'|secret question|fixture|Bearer'))
})
scenario('memory-bounded · many attempts keep a short list and a true count', async x => {
  x.state.launch = 'vanish'
  await x.fail()
  for (let i = 0; i < 13; i++) { await x.ok(x.improve()); await x.ok(x.close()) }
  await x.ok(x.improve())
  const {pilot} = await x.get()
  assert.equal(pilot.attempts,14); assert.equal(pilot.past.length,10)
})
scenario('old-records · a record of v2.2.0 still opens and becomes the first memory', async x => {
  await x.fail()
  await x.put(':pilot',JSON.stringify({request:'11111111-2222-3333-4444-555555555555',plan:{id:'old',title:'목록 조회 오류 점검',prompt:'old prompt',operation:'list',beforeMs:12,slow:false},
    started:5,checked:9,thread:{id:'old-thread',title:'BotTalks · 11111111',status:'done',url:null,run_id:'r1'},completed:8,verified:true,after_ms:4,
    review:{revision:'v1',decision:'approved',at:10,github:null},attempts:4}))
  const old = await x.get()
  assert.equal(old.pilot.status,'done'); assert.equal(old.pilot.attempts,4); assert.ok(old.proposal)
  await x.ok(x.improve())
  const {pilot} = await x.get()
  assert.equal(pilot.attempts,5); assert.equal(pilot.past.length,1); assert.equal(pilot.past[0].started,5)
})
scenario('effect · an approved fix is fixed until the same problem comes back', async x => {
  await x.fail()
  assert.equal((await x.attempt(true)).pilot.effect,'fixed')
  x.state.reads.push(503)
  assert.equal((await x.get()).pilot.effect,'fixed')
  await x.fail()
  assert.equal((await x.get()).pilot.effect,'regressed')
})
scenario('stop · three attempts without a lasting result end the proposals for that problem', async x => {
  for (const good of [false,true,false]) { await x.fail(); assert.ok((await x.get()).proposal); await x.attempt(good) }
  await x.fail()
  const task = await x.get()
  assert.equal(task.proposal,null)
  assert.deepEqual(task.held.map(h => [h.problem,h.attempts]),[['list:network',3]])
  const launches = x.state.prompts.length
  assert.notEqual((await x.improve()).status,200); assert.equal(x.state.prompts.length,launches)
})
scenario('stop-is-narrow · another problem of the same message is still proposed', async x => {
  for (let i = 0; i < 3; i++) { await x.fail(); await x.attempt(false) }
  await x.fail()
  assert.equal((await x.get()).proposal,null)
  await x.fail(1,403)
  const {proposal,held} = await x.get()
  assert.equal(held.length,1); assert.equal(proposal?.operation,'list'); assert.doesNotMatch(proposal.prompt,/통신 오류/)
})
scenario('resume · only the owner lifts the stop', async x => {
  for (let i = 0; i < 3; i++) { await x.fail(); await x.attempt(false) }
  await x.fail()
  assert.notEqual((await x.center('resume',{room:'demo',n:1,problem:'list:auth'})).status,200)
  await x.ok(x.center('resume',{room:'demo',n:1,problem:'list:network'}))
  const task = await x.get()
  assert.deepEqual(task.held,[]); assert.ok(task.proposal); assert.equal(task.pilot.attempts,3)
})
scenario('refused-launch · a start that T3 turned down says why and leaves nothing behind', async x => {
  await x.fail(); await x.attempt(true); await x.fail()
  const before = await x.get()
  x.state.launch = 'refuse'
  const r = await x.improve()
  assert.ok(r.status >= 400 && r.status < 500); assert.ok((await r.json()).error)
  const after = await x.get()
  assert.equal(after.pilot.request,before.pilot.request); assert.equal(after.pilot.attempts,1); assert.ok(after.proposal)
})
scenario('lost-launch · a start without an answer is kept and never repeated', async x => {
  await x.fail(); x.state.launch = 'lose'
  await x.ok(x.improve())
  const {pilot,proposal} = await x.get()
  assert.equal(pilot.status,'starting'); assert.equal(proposal,null); assert.equal(x.state.prompts.length,1)
  assert.equal((await x.inspect()).pilot.status,'running'); assert.equal(x.state.prompts.length,1)
})
scenario('samples · a check asks more than once and says how often', async x => {
  await x.fail(); await x.ok(x.improve()); x.finish()
  const before = x.state.calls.filter(c => c === 't3_thread_list').length
  const {pilot} = await x.inspect()
  assert.equal(pilot.samples,3); assert.equal(pilot.verified,true)
  assert.equal(x.state.calls.filter(c => c === 't3_thread_list').length-before,3)
})
scenario('flaky · one failure among the samples is not a pass', async x => {
  await x.fail(); await x.ok(x.improve()); x.finish()
  x.state.lists.push(0,503,0)
  assert.equal((await x.inspect()).pilot.verified,false)
  x.state.lists.length = 0
  assert.equal((await x.inspect()).pilot.verified,true,'the owner can check again')
})
scenario('analysis-checks · the analysis button brings a finished improvement to its result', async x => {
  await x.fail(); await x.ok(x.improve())
  const running = await x.ok(x.center('analyze'))
  assert.equal(x.at(running,1).pilot.status,'running'); assert.equal(running.scan.error,null)
  x.finish()
  const report = await x.ok(x.center('analyze'))
  const {pilot} = x.at(report,1)
  assert.equal(pilot.status,'done'); assert.equal(pilot.verified,true); assert.equal(report.scan.improvements,1)
  assert.equal(x.state.prompts.length,1,'an analysis starts nothing')
  await x.decide('reviewed')
  assert.equal(x.at(await x.ok(x.center('analyze')),1).pilot.decision,'reviewed','a decision survives the next analysis')
})
scenario('analysis-recovers · the analysis button finds an improvement whose start had no answer', async x => {
  await x.fail(); x.state.launch = 'lose'; await x.ok(x.improve())
  assert.equal((await x.get()).pilot.status,'starting')
  assert.equal(x.at(await x.ok(x.center('analyze')),1).pilot.status,'running')
})
scenario('analysis-isolates · one improvement that T3 lost does not stop the others', async x => {
  await x.fail(1); await x.ok(x.improve(1))
  await x.fail(2); await x.ok(x.improve(2))
  x.state.gone.add(x.state.rows[0].threadId)
  for (const row of x.state.rows) row.status = 'completed'
  const report = await x.ok(x.center('analyze'))
  assert.equal(x.at(report,2).pilot.status,'done'); assert.equal(x.at(report,1).pilot.status,'running')
})
scenario('unreadable · a broken record is shown, offers nothing and starts nothing', async x => {
  await x.fail(1); await x.fail(2)
  const {proposal} = await x.get()
  await x.put(':pilot','{"request":7}')
  const task = await x.get()
  assert.equal(task.pilot?.status,'unreadable'); assert.equal(task.proposal,null)
  assert.ok((await x.get(2)).proposal,'the other message is not affected')
  assert.notEqual((await x.center('improve',{room:'demo',n:1,proposal:proposal.id,confirm:true})).status,200)
  assert.equal(x.state.prompts.length,0)
})
scenario('unreadable-cleared · the owner can drop a broken record and go on', async x => {
  await x.fail(); await x.put(':pilot','{"request":7}')
  await x.ok(x.center('close',{room:'demo',n:1,request:'unreadable'}))
  const task = await x.get()
  assert.equal(task.pilot,null); assert.ok(task.proposal)
})
scenario('summary · the project view says whether improving helps', async x => {
  await x.fail(1); await x.attempt(true,1)
  await x.fail(2); await x.attempt(false,2)
  await x.fail(1); await x.ok(x.improve(1))
  assert.deepEqual((await x.ok(x.center('overview'))).improvement,{attempts:3,fixed:0,regressed:1,unsolved:1})
})
const problems = task => task.held.map(h => h.problem)
const applied = async x => x.center('applied',{room:'demo',n:1,request:(await x.get()).pilot.request})

scenario('unsure-refusal · a refusal that can come after T3 took the job keeps the attempt', async x => {
  await x.fail(); x.state.launch = 'unsure'
  await x.improve()
  const {pilot,proposal} = await x.get()
  assert.equal(pilot?.status,'starting'); assert.equal(proposal,null)
  x.state.launch = null; x.state.rows.push(x.state.late)
  assert.equal((await x.inspect()).pilot.status,'running'); assert.equal(x.state.prompts.length,1)
})
scenario('closed-unsure · a start that was given up blind is looked up before the next one', async x => {
  await x.fail(); x.state.launch = 'lose'; await x.ok(x.improve())
  const lost = (await x.get()).pilot.request
  x.state.lookups.push(503)
  await x.ok(x.close()); x.state.launch = null
  await bad(x.improve())
  const {pilot} = await x.get()
  assert.equal(x.state.prompts.length,1,'T3 has this job already'); assert.equal(pilot.request,lost); assert.equal(pilot.status,'running'); assert.equal(pilot.decision,'pending')
})
scenario('own-problem · another open problem of the message does not block a good fix, and is next', async x => {
  for (let i = 0; i < 2; i++) await x.run('share',{threadId:'none',text:'x'})
  await x.fail()
  assert.equal((await x.get()).proposal.operation,'list')
  const task = await x.attempt(true)
  assert.equal(task.pilot.decision,'approved'); assert.equal(task.pilot.effect,'fixed')
  assert.equal(task.proposal?.operation,'share')
})
scenario('others-kept · deciding one problem does not discard what is known about another', async x => {
  for (let i = 0; i < 3; i++) { await x.fail(); await x.attempt(false) }
  await x.fail(); await x.fail(1,403)
  assert.deepEqual(problems(await x.get()),['list:network'])
  await x.attempt(true)
  assert.deepEqual(problems(await x.get()),['list:network'])
  await x.ok(x.center('resume',{room:'demo',n:1,problem:'list:network'}))
  assert.equal((await x.get()).proposal.operation,'list')
})
scenario('checkable · a check of the status can pass whatever became of the task it reads', async x => {
  await x.link('own','running')
  for (let i = 0; i < 2; i++) { x.state.reads.push(503); await x.run('refresh',{threadId:'own'}); await sleep(3) }
  assert.equal((await x.get()).proposal.operation,'refresh')
  await x.ok(x.improve()); x.finish()
  Object.assign(x.state.rows.find(r => r.threadId === 'own'),{status:'failed',latestRunId:'another'})
  assert.equal((await x.inspect()).pilot.verified,true)
})
scenario('repeated-only · a single fault, a failed task or an expired login is no paid job', async x => {
  x.state.lists.push(503); await x.run('list')
  assert.equal((await x.get()).proposal,null,'once')
  await x.ok(x.run('list'))
  for (let i = 0; i < 2; i++) { x.state.lists.push(401); await x.run('list'); await x.connect() }
  await x.ok(x.run('list'))
  assert.equal((await x.get()).proposal,null,'login')
  await x.link('own','running',2)
  x.state.rows.at(-1).status = 'failed'; await x.run('refresh',{threadId:'own'},2)
  assert.equal((await x.get(2)).proposal,null,'the task of the owner')
})
scenario('polling · watching a running task is not a fault', async x => {
  await x.link('own','running')
  for (let i = 0; i < 6; i++) await x.ok(x.run('refresh',{threadId:'own'}))
  const report = await x.ok(x.center('overview'))
  assert.equal(x.at(report,1).proposal,null)
  assert.ok(report.analysis.suggestions.some(s => s.title === '상태 조회 간격 점검'),'the advice stays')
})
scenario('interrupted · a stopped improvement that goes on in T3 can be checked again', async x => {
  await x.fail(); await x.ok(x.improve()); x.finish('interrupted')
  assert.equal((await x.inspect()).pilot.status,'failed')
  x.finish('running')
  assert.equal((await x.inspect()).pilot.status,'running'); assert.equal((await x.get()).proposal,null)
  x.finish('interrupted'); await x.inspect()
  x.finish()
  const {pilot} = x.at(await x.ok(x.center('analyze')),1)
  assert.equal(pilot.status,'done'); assert.equal(pilot.verified,true)
})
scenario('interrupted-start · nothing new starts while the stopped one runs again', async x => {
  await x.fail(); await x.ok(x.improve()); x.finish('interrupted'); await x.inspect()
  await x.fail()
  assert.ok((await x.get()).proposal)
  assert.ok(x.at(await x.ok(x.center('analyze')),1).proposal,'a check of the failed one uses up no evidence')
  x.finish('running')
  await bad(x.improve())
  assert.equal(x.state.prompts.length,1); assert.equal((await x.get()).pilot.status,'running')
})
scenario('scan-goes-on · one task that T3 cannot read does not stop the analysis of the others', async x => {
  await x.fail(1); await x.ok(x.improve(1)); await x.fail(2); await x.ok(x.improve(2)); await x.fail(3); await x.ok(x.improve(3))
  for (const row of x.state.rows) row.status = 'completed'
  x.state.broken.add(x.state.rows[1].threadId)
  const report = await x.ok(x.center('analyze'))
  assert.deepEqual([1,2,3].map(n => x.at(report,n).pilot.status),['done','running','done'])
  assert.equal(report.scan.improvements,2); assert.equal(report.scan.improvementsFailed,1)
})
scenario('scan-past-launch · a refused lookup of another start does not skip the improvements', async x => {
  await x.fail(1); await x.ok(x.improve(1)); x.finish()
  x.state.launch = 'vanish'; await x.run('launch',{prompt:'a task'},2)
  x.state.lookups.push(500)
  const report = await x.ok(x.center('analyze'))
  assert.equal(x.at(report,1).pilot.status,'done'); assert.ok(report.scan.error)
})
scenario('scan-bad-history · one unreadable history does not end the analysis', async x => {
  await x.fail(1); await x.ok(x.improve(1)); x.finish()
  await x.link('own','running',2); x.state.rows.at(-1).status = 'completed'
  await x.put(':history','{broken',2)
  assert.equal(x.at(await x.ok(x.center('analyze')),1).pilot.status,'done')
})
scenario('scan-many · with more than ten open improvements the rest is counted and comes next', async x => {
  for (let n = 1; n <= 12; n++) { await x.fail(n); await x.ok(x.improve(n)) }
  for (const row of x.state.rows) row.status = 'completed'
  const first = await x.ok(x.center('analyze'))
  assert.equal(first.scan.improvements,10); assert.equal(first.scan.improvementsLeft,2)
  const second = await x.ok(x.center('analyze'))
  assert.equal(second.tasks.filter(task => task.pilot?.status === 'done').length,12); assert.equal(second.scan.improvementsLeft,0)
},{messages:12})
scenario('shared-problem · messages with the same fault know of each other', async x => {
  for (const n of [1,2,3]) await x.fail(n)
  assert.deepEqual((await x.get(2)).elsewhere,[])
  await x.ok(x.improve(1))
  assert.deepEqual((await x.get(2)).elsewhere.map(e => [e.room,e.n]),[['demo',1]])
  x.finish(); await x.inspect(1); await x.decide('reviewed',1); await x.decide('approved',1)
  assert.equal((await x.get(2)).proposal,null,'the evidence was used for the first one')
  await x.fail(2)
  assert.equal((await x.get(1)).pilot.effect,'regressed'); assert.equal((await x.get(2)).proposal.attempt,2)
  assert.match((await x.get(2)).proposal.prompt,/지난 시도/)
})
scenario('shared-stop · the limit counts all messages of the project', async x => {
  for (const n of [1,2,3]) { await x.fail(n); await x.attempt(false,n) }
  await x.fail(1)
  const task = await x.get(1)
  assert.equal(task.proposal,null); assert.deepEqual(task.held.map(h => [h.problem,h.attempts]),[['list:network',3]])
  await x.ok(x.center('resume',{room:'demo',n:1,problem:'list:network'}))
  assert.ok((await x.get(1)).proposal)
})
scenario('stop-survives · ten other attempts do not make the loop forget that it stopped', async x => {
  for (let i = 0; i < 3; i++) { await x.fail(); await x.attempt(false) }
  await x.fail(1,403)
  x.state.launch = 'vanish'
  for (let i = 0; i < 11; i++) { await x.ok(x.improve()); await x.ok(x.close()) }
  await x.fail()
  const task = await x.get()
  assert.deepEqual(task.held.map(h => [h.problem,h.attempts]),[['list:network',3]]); assert.doesNotMatch(task.proposal?.prompt || '',/통신 오류/)
})
scenario('stale-check · an approval needs a check that is newer than the last fault', async x => {
  const slow = async () => { x.state.delays.push(1050); await x.ok(x.run('list')); await sleep(3) }
  await slow(); await slow()
  await x.ok(x.improve()); x.finish(); await x.inspect(); await x.decide('reviewed')
  await slow()
  const {pilot} = await x.get()
  await bad(x.center('review',{room:'demo',n:1,revision:pilot.revision,decision:'approved',improvement:true}))
  assert.equal((await x.inspect()).pilot.verified,true)
  if ((await x.get()).pilot.decision === 'pending') await x.decide('reviewed')
  assert.equal((await x.decide('approved')).pilot.effect,'fixed')
})
scenario('slow-again · a slow answer that came back is not forgotten with the old events', async x => {
  const slow = async () => { for (let i = 0; i < 2; i++) { x.state.delays.push(1050); await x.ok(x.run('list')) } }
  await slow()
  assert.match((await x.get()).proposal.title,/지연/)
  await x.attempt(true)
  assert.equal((await x.get()).pilot.effect,'fixed')
  await slow()
  assert.equal((await x.get()).pilot.effect,'regressed')
  for (let i = 0; i < 55; i++) await x.ok(x.run('list'))
  assert.equal((await x.get()).pilot.effect,'regressed')
})
scenario('old-honest · an approved record that does not name its problem claims no effect', async x => {
  await x.fail()
  await x.put(':pilot',JSON.stringify({request:'11111111-2222-3333-4444-555555555555',plan:{id:'old',title:'목록 조회 오류 점검',prompt:'old prompt',operation:'list',beforeMs:12,slow:false},
    started:5,checked:9,thread:{id:'old-thread',title:'BotTalks · 11111111',status:'done',url:null,run_id:'r1'},completed:8,verified:true,after_ms:4,
    review:{revision:'v1',decision:'approved',at:10,github:null},attempts:1}))
  const report = await x.ok(x.center('overview'))
  assert.equal(x.at(report,1).pilot.effect,null); assert.equal(report.improvement.fixed,0); assert.equal(report.improvement.attempts,1)
})
scenario('applied · a relapse only counts from the time the owner put the change to use', async x => {
  await x.fail(); await x.ok(x.improve()); x.finish(); await x.inspect()
  await bad(applied(x))
  await x.decide('reviewed'); await x.decide('approved')
  await x.fail()
  assert.equal((await x.get()).pilot.effect,'regressed')
  await sleep(3); await x.ok(applied(x)); await sleep(3)
  const task = await x.get()
  assert.equal(task.pilot.effect,'fixed'); assert.equal(task.proposal,null); assert.ok(task.pilot.applied > task.pilot.decidedAt)
  await x.fail()
  assert.equal((await x.get()).pilot.effect,'regressed')
})
scenario('past-in-t3 · earlier attempts keep their link and are not strangers to the analysis', async x => {
  for (const good of [true,false]) { await x.fail(); await x.attempt(good) }
  await x.fail(); await x.ok(x.improve())
  const report = await x.ok(x.center('analyze'))
  assert.equal(report.scan.othersTotal,0)
  for (const p of x.at(report,1).pilot.past) assert.match(p.url,/^https:\/\/app\.t3\.codes\/threads\//)
})
scenario('blocked-flag · the server says itself what holds an approval up', async x => {
  await x.fail()
  assert.equal((await x.get()).blocked,true)
  await x.ok(x.run('list'))
  for (let i = 0; i < 2; i++) await x.run('clearPending',{requestId:'none'})
  const task = await x.get()
  assert.ok(task.checks.some(c => !c.recovered)); assert.equal(task.blocked,false)
})
const review = async (x,decision,n=1) => x.center('review',{room:'demo',n,revision:(await x.get(n)).pilot.revision,decision,improvement:true})
const slow = async (x,n=1) => { x.state.delays.push(1050); await x.ok(x.run('list',{},n)); await sleep(3) }
const share = async (x,n=1) => { for (let i = 0; i < 2; i++) await x.run('share',{threadId:'none',text:'x'},n); await sleep(3) }
// What v2.2.0 stored about an attempt at `목록 조회 오류 점검`.
const old = (thread,more={}) => JSON.stringify({request:'11111111-2222-3333-4444-555555555555',started:5,checked:9,completed:null,verified:null,after_ms:null,attempts:1,
  plan:{id:'old',title:'목록 조회 오류 점검',operation:'list',beforeMs:12,slow:false,
    prompt:'봇톡스 개선 요청 · 목록 조회 오류 점검\n시도 2회 중 통신 오류 2건\nT3 서버가 실행 중인지, 연결 포트가 맞는지 확인하세요.\n이 프로젝트에서 원인을 재현하고 회귀 테스트를 추가하세요.'},
  thread:{id:thread.threadId,title:thread.title,status:'running',url:null,run_id:thread.latestRunId,...more},review:{revision:'v1',decision:'pending',at:null,github:null}})
const oldTask = (x,status) => { const row = {projectId:'demo',title:'BotTalks · 11111111',status,threadId:'old-thread',latestRunId:'old-run'}; x.state.rows.push(row); return row }

scenario('newer-elsewhere · an approval needs a check that is newer than the last fault of any message', async x => {
  await x.fail(1); await x.ok(x.improve(1)); x.finish(); await x.inspect(1); await x.decide('reviewed',1)
  await x.fail(2)
  await bad(review(x,'approved',1))
  assert.ok((await x.get(2)).proposal,'the fault of the other message is not used up')
  await x.inspect(1)
  if ((await x.get(1)).pilot.decision === 'pending') await x.decide('reviewed',1)
  assert.equal((await x.decide('approved',1)).pilot.effect,'fixed')
})
for (const linked of [true,false]) scenario(`status-approval ${linked ? 'linked' : 'unlinked'} · a passed check of the status is enough to approve`, async x => {
  await x.link('own','running')
  for (let i = 0; i < 2; i++) { x.state.reads.push(503); await x.run('refresh',{threadId:'own'}); await sleep(3) }
  if (!linked) await x.ok(x.run('unlink',{threadId:'own'}))
  assert.equal((await x.get()).proposal.operation,'refresh')
  await x.ok(x.improve()); x.finish()
  assert.equal((await x.inspect()).pilot.verified,true); assert.equal((await x.get()).pilot.blocked,false)
  await x.decide('reviewed')
  assert.equal((await x.decide('approved')).pilot.effect,'fixed')
})
scenario('dismiss-stopped · a stopped attempt that T3 cannot read any more can be put aside', async x => {
  await x.fail(); await x.ok(x.improve()); x.finish('failed'); await x.inspect()
  x.state.broken.add(x.state.rows[0].threadId)
  await x.fail()
  await bad(x.improve())
  const {pilot} = x.at(await x.ok(x.close()),1)
  assert.equal(pilot.decision,'rejected'); assert.equal(pilot.effect,'unsolved')
  await x.ok(x.improve())
  assert.equal(x.state.prompts.length,2); assert.equal((await x.get()).pilot.status,'running')
})
scenario('dismiss-ambiguous · a request that T3 has twice does not end all improvements of the message', async x => {
  await x.fail(); x.state.launch = 'lose'; await x.ok(x.improve()); x.state.launch = null
  x.state.lookups.push(503); await x.ok(x.close())
  x.state.rows.push({...x.state.rows[0],threadId:'twin'})
  await bad(x.improve())
  assert.equal(x.state.prompts.length,1,'the first press only shows what T3 has')
  await x.ok(x.close())
  await x.ok(x.improve())
  assert.equal(x.state.prompts.length,2)
})
for (const kind of ['never-arrived','unreadable']) scenario(`fair-turns ${kind} · ten checks that always fail do not keep the others waiting`, async x => {
  if (kind === 'never-arrived') x.state.launch = 'vanish'
  for (let n = 1; n <= 10; n++) { await x.fail(n); await x.ok(x.improve(n)) }
  if (kind === 'unreadable') for (const row of x.state.rows) x.state.broken.add(row.threadId)
  x.state.launch = null
  for (const n of [11,12]) { await x.fail(n); await x.ok(x.improve(n)); x.finish() }
  await x.ok(x.center('analyze'))
  const report = await x.ok(x.center('analyze'))
  assert.deepEqual([11,12].map(n => x.at(report,n).pilot.status),['done','done'])
},{messages:12})
scenario('old-stopped · looking again at a stopped attempt of v2.2.0 uses up no evidence', async x => {
  const row = oldTask(x,'failed')
  await x.fail()
  await x.put(':pilot',old(row,{status:'failed'}))
  assert.ok((await x.get()).proposal)
  assert.ok(x.at(await x.ok(x.center('analyze')),1).proposal)
})
scenario('old-running · an attempt that v2.2.0 started ends under the new rules', async x => {
  const row = oldTask(x,'running')
  await x.fail(); await share(x); await x.fail(2)
  await x.put(':pilot',old(row))
  assert.deepEqual((await x.get(2)).elsewhere.map(e => e.n),[1])
  row.status = 'completed'
  assert.equal((await x.inspect()).pilot.verified,true)
  await x.decide('reviewed')
  const task = await x.decide('approved')
  assert.equal(task.pilot.effect,'fixed'); assert.equal(task.proposal?.operation,'share')
})
scenario('slow-kept · deciding a failure does not discard that the answers are slow', async x => {
  await slow(x); await slow(x); await x.fail()
  assert.match((await x.get()).proposal.title,/오류/)
  const task = await x.attempt(true)
  assert.match(task.proposal?.title || '',/지연/)
})
scenario('applied-late · a change can go into use after the next attempt has started', async x => {
  await x.fail(); await share(x)
  const {request} = (await x.attempt(true)).pilot
  await x.ok(x.improve()); await x.fail(2)
  assert.equal((await x.get()).pilot.past[0].effect,'regressed')
  await sleep(3); await x.ok(x.center('applied',{room:'demo',n:1,request})); await sleep(3)
  assert.equal((await x.get()).pilot.past[0].effect,'fixed'); assert.equal((await x.get(2)).proposal,null)
  await x.fail(2)
  assert.equal((await x.get()).pilot.past[0].effect,'regressed'); assert.equal((await x.get(2)).proposal.attempt,2)
})
scenario('slow-once · one slow answer after an approval is no relapse, two are', async x => {
  await slow(x); await slow(x); await x.attempt(true)
  for (let i = 0; i < 5; i++) await x.ok(x.run('list'))
  await slow(x)
  assert.equal((await x.get()).pilot.effect,'fixed')
  await slow(x)
  assert.equal((await x.get()).pilot.effect,'regressed')
})
scenario('stop-old · more than 200 newer messages do not make the loop forget that it stopped', async x => {
  for (let i = 0; i < 3; i++) { await x.fail(); await x.attempt(false) }
  for (let n = 2; n <= 206; n++) await x.ok(x.run('list',{},n))
  await x.fail(207)
  const task = await x.get(207)
  assert.equal(task.proposal,null); assert.deepEqual(task.held.map(h => [h.problem,h.attempts]),[['list:network',3]])
  await x.ok(x.center('resume',{room:'demo',n:207,problem:'list:network'}))
  assert.ok((await x.get(207)).proposal)
},{messages:207})
scenario('hidden · the report counts what it cannot show', async x => {
  assert.deepEqual((await x.ok(x.center('overview'))).hidden,{archived:0,unreadable:0})
  await x.fail(1); await x.ok(x.improve(1)); await x.fail(2)
  await x.put(':history','{"events":7}',2)
  assert.deepEqual((await x.ok(x.center('overview'))).hidden,{archived:0,unreadable:1})
  await x.ok(x.post('rooms/demo/archive',{on:true}))
  assert.equal((await x.ok(x.center('overview'))).hidden.archived,1,'only the unfinished improvement')
})
