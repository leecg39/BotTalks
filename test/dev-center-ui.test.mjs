// The owner's improvement page: polling and ending a run that T3 never created or no longer has.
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
