// What the owner sees of the improvement loop. The page runs in a small stand-in for the DOM.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {join} from 'node:path'
import test from 'node:test'
import vm from 'node:vm'

const source = readFileSync(join(import.meta.dirname,'../assets/dev-center.js'),'utf8')
class Node {
  constructor(tag) { Object.assign(this,{tag,childNodes:[],dataset:{},attributes:{}}) }
  append(...nodes) { this.childNodes.push(...nodes) }
  prepend(...nodes) { this.childNodes.unshift(...nodes) }
  replaceChildren(...nodes) { this.childNodes = nodes }
  setAttribute(key,value) { this.attributes[key] = value }
  focus() {}
  showModal() { this.open = true }
  close() { this.open = false }
  get children() { return this.childNodes.filter(n => n instanceof Node) }
  get childElementCount() { return this.children.length }
  get text() { return this.childNodes.map(n => n instanceof Node ? n.text : String(n)).join('') }
  set textContent(value) { this.childNodes = [value] }
  get textContent() { return this.text }
  find(tag,text) {
    for (const node of this.children) {
      if (node.tag === tag && node.text.includes(text)) return node
      const inner = node.find(tag,text)
      if (inner) return inner
    }
  }
}
const byClass = (node,name) => (node.className || '').split(' ').includes(name) ? [node] : node.children.flatMap(n => byClass(n,name))
const settle = () => new Promise(done => setImmediate(done))
async function page(task,{more={},tab='자율 개선'}={}) {
  const calls = [], timers = [], confirms = [], ui = {calls,timers,confirms,broken:false}
  const document = {hidden:false,body:new Node('body'),createElement:tag => new Node(tag),createElementNS:(ns,tag) => Object.assign(new Node(tag),{namespaceURI:ns})}
  ui.report = {project:'demo',mode:'write',improveEnabled:true,improvement:{attempts:0,fixed:0,regressed:0,unsolved:0},analysis:{suggestions:[]},
    tasks:[{room:'r',n:1,roomTitle:'방',status:'unlinked',decision:'pending',checks:[],history:{events:[]},held:[],proposal:null,...task}],...more}
  const context = {document,navigator:{onLine:true},confirm:text => { confirms.push(text); return true },
    setTimeout:(run,ms) => timers.push({run,ms}),clearTimeout() {}}
  context.window = context
  vm.runInNewContext(source,context)
  const center = context.setupDevCenter({region:() => 'ko-KR',openTask() {},api:async (path,body) => {
    calls.push(body)
    if (ui.broken) throw new Error('T3 통신 오류')
    if (ui.refuse && body.action === 'improve') throw new Error('이전 개선 작업이 T3에 있어 새로 시작하지 않았습니다.')
    return structuredClone(ui.report)
  }})
  center.open(); await settle()
  ui.dialog = document.body.children[0]
  if (tab) ui.dialog.find('button',tab).onclick()
  return ui
}
const run = more => ({request:'12345678-aaaa',title:'목록 조회 오류 점검',status:'running',decision:'pending',checkedAt:1,started:1,attempts:1,past:[],effect:null,...more})

const analysed = async (task,scan={}) => {
  const ui = await page(task,{tab:null})
  Object.assign(ui.report,{scan:{at:1,error:null,checked:0,changed:0,found:0,missing:0,improvements:0,improvementsFailed:0,improvementsLeft:0,others:[],othersTotal:0,...scan}})
  ui.dialog.find('button','분석 시작').onclick(); await settle()
  return ui
}

test('todo · the analysis lists improvements that need the owner', async () => {
  for (const [pilot,text,button] of [[{status:'needs_input'},/T3/],[{status:'done',verified:true,revision:'v'},/검토/,'검토'],[{status:'done',verified:true,revision:'v',decision:'approved',effect:'regressed'},/재발/]]) {
    const ui = await page({pilot:run(pilot)},{tab:null})
    Object.assign(ui.report,{scan:{at:1,error:null,checked:0,changed:0,found:0,missing:0,improvements:1,others:[],othersTotal:0}})
    ui.dialog.find('button','분석 시작').onclick(); await settle()
    assert.ok(ui.dialog.find('div','분석을 마쳤습니다. 확인할 일 1건'),pilot.status)
    const [row] = byClass(ui.dialog,'dc-row')
    assert.match(row.text,/개선/); assert.match(row.text,text)
    if (button) { row.find('button',button).onclick(); assert.ok(ui.dialog.find('h2','승인 관리')); assert.ok(ui.dialog.find('div','개선 작업 12345678')) }
  }
})
test('poll-waiting · an improvement that waits for the owner is still checked', async () => {
  const ui = await page({pilot:run({status:'needs_input'})})
  assert.equal(ui.timers.length,1); assert.equal(ui.timers[0].ms,7000)
  ui.timers[0].run(); await settle()
  assert.equal(ui.calls.at(-1).action,'inspect')
})
test('poll-errors · an error slows the checks down but does not end them', async () => {
  const ui = await page({pilot:run()})
  ui.broken = true
  const waits = []
  for (let i = 0; i < 6; i++) { ui.timers.at(-1).run(); await settle(); assert.equal(ui.timers.length,i+2,'a next check is planned'); waits.push(ui.timers.at(-1).ms) }
  assert.ok(waits[0] > 7000); assert.ok(waits.every((ms,i) => !i || ms >= waits[i-1])); assert.equal(waits.at(-1),60000)
  assert.ok(ui.dialog.find('div','T3 통신 오류'))
  ui.broken = false; ui.timers.at(-1).run(); await settle()
  assert.equal(ui.timers.at(-1).ms,7000)
})
test('held · a stopped problem says so, and going on needs a yes', async () => {
  const ui = await page({pilot:run({status:'done',decision:'rejected',attempts:3}),held:[{problem:'list:network',title:'목록 조회 오류 점검',attempts:3}]})
  assert.ok(ui.dialog.find('div','3번 시도'))
  ui.dialog.find('button','다시 시도 허용').onclick(); await settle()
  assert.equal(ui.confirms.length,1)
  const {action,room,n,problem} = ui.calls.at(-1)
  assert.deepEqual([action,room,n,problem],['resume','r',1,'list:network'])
})
test('past · earlier attempts and their effect are readable', async () => {
  const past = [{title:'목록 조회 오류 점검',operation:'list',started:1,verified:true,decision:'approved',effect:'regressed'},{title:'상태 조회 지연 점검',operation:'refresh',started:1,verified:false,decision:'rejected',effect:'unsolved'}]
  const ui = await page({pilot:run({attempts:3,past})},{more:{improvement:{attempts:3,fixed:0,regressed:1,unsolved:1}}})
  const list = ui.dialog.find('details','지난 시도 2건')
  assert.ok(list); assert.match(list.text,/재발/); assert.match(list.text,/상태 조회 지연 점검/); assert.match(list.text,/해결 안 됨/)
  const [head] = byClass(ui.dialog,'dc-metrics')
  assert.match(head.text,/해결됨/); assert.match(head.text,/재발/)
})
test('unreadable · a broken record explains itself and can be dropped after a yes', async () => {
  const ui = await page({pilot:{status:'unreadable'}})
  assert.ok(ui.dialog.find('div','기록을 읽지 못했습니다'))
  assert.equal(ui.dialog.find('button','승인 후 실행'),undefined); assert.equal(ui.dialog.find('button','결과 확인'),undefined); assert.equal(ui.timers.length,0)
  ui.dialog.find('button','기록 지우기').onclick(); await settle()
  assert.equal(ui.confirms.length,1); assert.equal(ui.calls.at(-1).action,'close'); assert.equal(ui.calls.at(-1).request,'unreadable')
})
test('stopped-shown · a failed or unclear improvement is something to look at, and can be checked', async () => {
  for (const status of ['failed','unknown']) {
    const ui = await analysed({pilot:run({status,effect:status === 'failed' ? 'unsolved' : null})})
    assert.ok(ui.dialog.find('div','분석을 마쳤습니다. 확인할 일 1건'),status)
    ui.dialog.find('button','자율 개선').onclick()
    ui.dialog.find('button','결과 확인').onclick(); await settle()
    assert.equal(ui.calls.at(-1).action,'inspect')
  }
})
test('approve-shown · the page offers an approval exactly when the server takes it', async () => {
  const checks = [{action:'send',outcome:'rejected',count:2,recovered:false}]
  for (const blocked of [false,true]) {
    const ui = await page({checks,blocked:true,pilot:run({status:'done',verified:true,revision:'v',decision:'reviewed',blocked})},{tab:'승인 관리'})
    assert.equal(byClass(ui.dialog,'dc-row').some(r => r.children.some(b => b.tag === 'button' && b.text === '승인')),!blocked)
  }
  const own = await page({checks,blocked:false,status:'done',decision:'reviewed',revision:'v'},{tab:'승인 관리'})
  assert.ok(byClass(own.dialog,'dc-row')[0].children.some(b => b.tag === 'button' && b.text === '승인'))
})
test('double-cost · a second job for the same fault is announced before it is approved', async () => {
  const proposal = {id:'p',title:'목록 조회 오류 점검',prompt:'봇톡스 개선 요청',attempt:1}
  const ui = await page({proposal,elsewhere:[{room:'other',n:7,roomTitle:'다른 방'}]})
  assert.ok(ui.dialog.find('div','다른 방 #7'))
  ui.dialog.find('button','승인 후 실행').onclick(); await settle()
  assert.match(ui.confirms[0],/다른 방 #7/)
})
test('applied · the owner can say when an approved change went into use', async () => {
  const ui = await page({pilot:run({status:'done',verified:true,revision:'v',decision:'approved',effect:'fixed'})})
  ui.dialog.find('button','적용함').onclick(); await settle()
  assert.equal(ui.confirms.length,1); assert.equal(ui.calls.at(-1).action,'applied'); assert.equal(ui.calls.at(-1).request,'12345678-aaaa')
  const waiting = await page({pilot:run({status:'done',verified:true,revision:'v'})})
  assert.equal(waiting.dialog.find('button','적용함'),undefined)
})
test('honest-check · a passed check does not claim that the change is in use', async () => {
  const ui = await page({pilot:run({status:'done',verified:true,revision:'v',samples:3})})
  assert.match(ui.dialog.find('div','목록 조회 오류 점검').text,/적용/)
})
test('past-link · an earlier attempt opens in T3', async () => {
  const past = [{title:'목록 조회 오류 점검',operation:'list',started:1,effect:'unsolved',decision:'rejected',url:'https://app.t3.codes/threads/e/old'}]
  const ui = await page({pilot:run({attempts:2,past})})
  assert.equal(ui.dialog.find('details','지난 시도 1건').find('a','T3에서 열기').href,'https://app.t3.codes/threads/e/old')
})
test('left-over · an analysis that could not check everything says so', async () => {
  const ui = await analysed({},{improvements:10,improvementsLeft:2})
  assert.ok(ui.dialog.find('div','남은 개선 작업 2건'))
})
test('put-aside · the owner can put a stopped attempt aside, and is told what that means', async () => {
  const ui = await page({pilot:run({status:'failed',effect:'unsolved'})})
  ui.dialog.find('button','추적 종료').onclick(); await settle()
  assert.equal(ui.confirms.length,1); assert.equal(ui.calls.at(-1).action,'close')
  const gone = await analysed({pilot:run({status:'failed',effect:'unsolved',decision:'rejected'})})
  assert.ok(gone.dialog.find('div','분석을 마쳤습니다. 확인할 일 0건'))
})
test('refused-start · after a refusal the page shows the state that the server has now', async () => {
  const proposal = {id:'p',title:'목록 조회 오류 점검',prompt:'봇톡스 개선 요청',attempt:1}
  const ui = await page({proposal,pilot:run({status:'starting',decision:'rejected',effect:'closed'})})
  ui.refuse = true
  Object.assign(ui.report.tasks[0],{proposal:null,pilot:run({status:'running'})})
  ui.dialog.find('button','승인 후 실행').onclick(); await settle(); await settle(); await settle()
  assert.ok(ui.dialog.find('div','이전 개선 작업이 T3에 있어'),'the reason stays')
  assert.ok(ui.dialog.find('button','결과 확인')); assert.equal(ui.dialog.find('button','승인 후 실행'),undefined)
  assert.ok(ui.timers.length,'the page goes on watching')
})
test('applied-late · an earlier approved attempt can still go into use', async () => {
  const past = [{request:'99999999-bbbb',title:'목록 조회 오류 점검',operation:'list',started:1,effect:'regressed',decision:'approved'},
    {request:'88888888-cccc',title:'목록 조회 오류 점검',operation:'list',started:1,effect:'unsolved',decision:'rejected'}]
  const ui = await page({pilot:run({attempts:3,past})})
  const list = ui.dialog.find('details','지난 시도 2건')
  assert.equal(list.children.flatMap(row => row.children).filter(b => b.tag === 'button').length,1)
  list.find('button','적용함').onclick(); await settle()
  assert.equal(ui.confirms.length,1); assert.equal(ui.calls.at(-1).action,'applied'); assert.equal(ui.calls.at(-1).request,'99999999-bbbb')
})
test('still-running · a second job next to one that was only closed here is announced', async () => {
  const proposal = {id:'p',title:'목록 조회 오류 점검',prompt:'봇톡스 개선 요청',attempt:1}
  const ui = await page({proposal,pilot:run({status:'running',decision:'rejected',effect:'closed'})})
  ui.dialog.find('button','승인 후 실행').onclick(); await settle()
  assert.match(ui.confirms[0],/비용/)
  const ended = await page({proposal,pilot:run({status:'done',decision:'rejected',effect:'unsolved'})})
  ended.dialog.find('button','승인 후 실행').onclick(); await settle()
  assert.doesNotMatch(ended.confirms[0],/비용이 또/)
})
test('hidden · what the report cannot show is something to look at', async () => {
  const ui = await page({},{tab:null,more:{hidden:{archived:2,unreadable:1}}})
  Object.assign(ui.report,{scan:{at:1,error:null,checked:0,changed:0,found:0,missing:0,improvements:0,improvementsFailed:0,improvementsLeft:0,others:[],othersTotal:0}})
  ui.dialog.find('button','분석 시작').onclick(); await settle()
  assert.ok(ui.dialog.find('div','보관한 방')); assert.ok(ui.dialog.find('div','확인할 일 2건'))
})
