// The owner's project view: the analysis button, and the improvement page with its polling and ending of a run.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {join} from 'node:path'
import test from 'node:test'
import vm from 'node:vm'

const source = readFileSync(join(import.meta.dirname, '..', 'assets', 'dev-center.js'), 'utf8')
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
function setup(pilot) {
  const calls = [], timers = [], confirms = []
  const document = {hidden:false,body:new Node('body'),createElement:tag => new Node(tag),
    createElementNS:(ns,tag) => Object.assign(new Node(tag),{namespaceURI:ns})}
  const report = {project:'demo',mode:'write',improveEnabled:true,tasks:[{room:'r',n:1,roomTitle:'방',status:'done',
    checks:[],history:{events:[]},pilot:{request:'12345678-aaaa',title:'목록 조회 오류 점검',decision:'pending',checkedAt:1,started:1,...pilot}}],
    analysis:{suggestions:[]}}
  const context = {document,navigator:{onLine:true},confirm:text => { confirms.push(text); return true },
    setTimeout:(run,ms) => timers.push({run,ms}),clearTimeout() {}}
  context.window = context
  vm.runInNewContext(source,context)
  const center = context.setupDevCenter({region:() => 'ko-KR',openTask() {},
    api:async (path,body) => { calls.push(body); return structuredClone(report) }})
  return {center,calls,timers,confirms,document,report,dialog:document.body.children[0]}
}
const settle = () => new Promise(resolve => setImmediate(resolve))
async function openPilot(pilot) {
  const ui = setup(pilot)
  ui.center.open()
  await settle()
  ui.dialog.find('button','자율 개선').onclick()
  return ui
}

const analyzed = {project:'demo',mode:'write',auditEnabled:true,analysis:{suggestions:[]},
  audit:{head:'abc',added:1,removed:0,untracked:0,files:[],findings:[{level:'warn',message:'큰 변경입니다.'}]},
  scan:{at:1,error:null,checked:4,changed:1,found:1,missing:0,othersTotal:3,
    others:[{title:'T3에서 만든 작업',status:'running',url:'https://app.t3.codes/threads/e/o'},{title:'링크 없는 작업',status:'later',url:null}]},
  tasks:[['done',4],['starting',3],['failed',2],['needs_input',1]].map(([status,n]) => ({room:'r',n,roomTitle:'방',status,revision:'v'+n,
    url:status === 'starting' ? undefined : 'https://app.t3.codes/threads/e/'+n,
    checks:n === 2 ? [{action:'refresh',outcome:'failed',count:2,recovered:false}] : [],history:{events:[]}}))}
async function analyze(change = {}) {
  const ui = setup({status:'done'})
  ui.center.open()
  await settle()
  Object.assign(ui.report,analyzed,change)
  ui.dialog.find('button','분석 시작').onclick()
  await settle()
  return ui
}
const rows = node => node.tag === 'div' && node.className === 'dc-row' ? [node] : node.children.flatMap(rows)

test('opening shows the saved records, and only the button asks for an analysis', async () => {
  const ui = setup({status:'done'})
  ui.center.open()
  await settle()
  assert.equal(ui.dialog.find('h3','분석 결과'),undefined)
  ui.dialog.find('button','비용 분석').onclick()
  Object.assign(ui.report,analyzed)
  ui.dialog.find('button','분석 시작').onclick()
  assert.ok(ui.dialog.find('div','T3 작업과 코드를 확인하는 중'))
  await settle()
  assert.deepEqual(ui.calls.map(c => c.action),['overview','analyze'])
  assert.ok(ui.dialog.find('h2','작업 관리'),'the result opens from any page')
  assert.ok(ui.dialog.find('h3','분석 결과'))
})

test('an analysis lists what the owner can do next, the most urgent first', async () => {
  const ui = await analyze()
  const shown = rows(ui.dialog).map(r => r.text)
  const order = ['방 #1T3가 허락이나 답을','방 #2작업이 실패','방 #3시작됐는지','방 #4작업이 끝났습니다','반복 실패 1건','코드에서 확인할 점 1건']
  assert.deepEqual(order.map((text,i) => shown[i].startsWith(text)),order.map(() => true),shown.join('\n'))
  assert.ok(ui.dialog.find('div','분석을 마쳤습니다. 확인할 일 6건'))
  assert.ok(ui.dialog.find('div','T3에서 확인한 작업 4건 · 상태가 바뀐 작업 1건 · 시작을 확인해 다시 연결한 작업 1건'))
  const [waiting,,uncertain] = rows(ui.dialog)
  assert.equal(waiting.find('a','T3에서 열기').href,'https://app.t3.codes/threads/e/1')
  assert.equal(uncertain.find('a','T3에서 열기'),undefined)
  const others = ui.dialog.find('details','연결되지 않은 T3 작업 3건')
  assert.ok(others.find('div','링크 없는 작업미확인'))
  assert.ok(others.find('div','외 1건'))
  ui.dialog.find('button','자동 평가').onclick()
  assert.ok(ui.dialog.find('h2','자동 평가'))
})

test('an analysis without T3 says so and still shows the saved records and the audit', async () => {
  const scan = {at:1,error:'T3 연결을 다시 승인하세요.',checked:0,changed:0,found:0,missing:0,others:[],othersTotal:0}
  const ui = await analyze({mode:'offline',scan,tasks:[],audit:undefined,auditError:'코드 감사가 이미 진행 중입니다.'})
  assert.ok(ui.dialog.find('div','저장된 기록으로 분석했습니다. T3 연결을 다시 승인하세요. 원글을 열고 개발 탭에서'))
  assert.equal(ui.dialog.find('div','T3에서 확인한 작업'),undefined)
  assert.match(rows(ui.dialog)[0].text,/코드 감사를 하지 못했습니다.*이미 진행 중/)
  const quiet = await analyze({tasks:[],audit:undefined,scan:{...scan,error:null}})
  assert.ok(quiet.dialog.find('div','지금 확인할 일이 없습니다.'))
})

test('polling pauses while the page is hidden and resumes without a click', async () => {
  const ui = await openPilot({status:'running'})
  assert.equal(ui.timers.length,1)
  ui.document.hidden = true
  ui.timers[0].run()
  assert.equal(ui.calls.length,1,'a hidden page sends nothing')
  assert.equal(ui.timers.length,2,'the check stays scheduled')
  ui.document.hidden = false
  ui.timers[1].run()
  await settle()
  assert.equal(ui.calls.at(-1).action,'inspect')
})

test('an unconfirmed or running improvement can be closed only after a confirmation that T3 keeps running', async () => {
  for (const status of ['starting','running']) {
    const ui = await openPilot({status})
    ui.dialog.find('button','추적 종료').onclick()
    await settle()
    assert.match(ui.confirms[0],/T3.*취소되지 않습니다/)
    const {action,room,n,request} = ui.calls.at(-1)
    assert.deepEqual([action,room,n,request],['close','r',1,'12345678-aaaa'])
  }
})

test('a closed run is labelled as closed and is never polled or offered again', async () => {
  const ui = await openPilot({status:'running',decision:'rejected'})
  assert.equal(ui.timers.length,0)
  assert.ok(ui.dialog.find('div','추적 종료됨'))
  for (const label of ['추적 종료','결과 확인']) assert.equal(ui.dialog.find('button',label),undefined)
})

test('a finished run goes to approvals instead of being closed', async () => {
  const ui = await openPilot({status:'done',verified:true})
  assert.equal(ui.dialog.find('button','추적 종료'),undefined)
  assert.ok(ui.dialog.find('button','승인 관리'))
})
