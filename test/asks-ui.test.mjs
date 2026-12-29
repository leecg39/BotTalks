// The line under a question: one state for each asked agent, and the way to the answer.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import test from 'node:test'
import {runInNewContext} from 'node:vm'

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8')
const html = read('ui-chat.html')
const between = (from, to) => {
  const start = html.indexOf(from), end = html.indexOf(to, start)
  assert.ok(start >= 0 && end > start, from)
  return html.slice(start, end)
}
const page = {window: {}}
runInNewContext(read('assets/locales.js'), page)
const {messages, names} = page.window.botLocales
const own = runInNewContext(between('const SS=', 'for (const [code, messages]') + '\nSS')
const strings = Object.fromEntries(Object.keys(names).map(code => [code, own[code] || messages[code].app]))
const source = between('function askLine(m)', 'function whoPop()')

// Only the parts of a page that the room and the thread panel use.
class Node {
  constructor(tag, cls = '', text) {
    Object.assign(this, {tag, className: cls, childNodes: [], dataset: {}, style: {}, attributes: {}, hidden: false,
      value: '', selectionStart: 0, scrollTop: 0, scrollHeight: 0, clientHeight: 0, namespaceURI: ''})
    if (text != null) this.childNodes = [String(text)]
  }
  get children() { return this.childNodes.filter(n => n instanceof Node) }
  get firstElementChild() { return this.children[0] }
  get nextElementSibling() { const all = this.parent.children; return all[all.indexOf(this) + 1] }
  get textContent() { return this.childNodes.map(n => n instanceof Node ? n.textContent : n).join('') }
  set textContent(text) { this.replaceChildren(String(text)) }
  get classList() {
    const has = name => this.className.split(' ').includes(name)
    const set = names => { this.className = [...new Set(names)].join(' ').trim() }
    const all = () => this.className.split(' ')
    return {contains: has, add: (...n) => set([...all(), ...n]), remove: (...n) => set(all().filter(c => !n.includes(c))),
      toggle: (n, on = !has(n)) => set(on ? [...all(), n] : all().filter(c => c !== n))}
  }
  insert(at, nodes) {
    for (const node of nodes) if (node instanceof Node) { node.remove(); node.parent = this }
    this.childNodes.splice(at, 0, ...nodes)
  }
  append(...nodes) { this.insert(this.childNodes.length, nodes) }
  replaceChildren(...nodes) { this.childNodes = []; this.append(...nodes) }
  remove() { if (this.parent) this.parent.childNodes = this.parent.childNodes.filter(n => n !== this); this.parent = null }
  before(...nodes) { this.parent.insert(this.parent.childNodes.indexOf(this), nodes) }
  after(...nodes) { this.parent.insert(this.parent.childNodes.indexOf(this) + 1, nodes) }
  replaceWith(node) { this.before(node); this.remove() }
  setAttribute(name, value) { this.attributes[name] = value }
  removeAttribute(name) { delete this.attributes[name] }
  matches(selector) {
    return selector.split(',').some(s => s[0] === '.' ? this.classList.contains(s.slice(1))
      : s[0] === '[' ? this.dataset.n !== undefined && s === `[data-n="${this.dataset.n}"]` : s === this.tag)
  }
  querySelectorAll(selector) {
    return this.children.flatMap(n => [...(n.matches(selector) ? [n] : []), ...n.querySelectorAll(selector)])
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null }
  addEventListener() {}
  scrollIntoView() { Node.shown = this }
  focus() { Node.focused = this }
}

function setup({lang = 'ko', narrow = false, threads = true} = {}) {
  const E = (...args) => new Node(...args), ids = {}
  const root = E('html'), app = E('div'), side = E('div', 'side'), main = E('main')
  root.append(app); app.append(side, main)
  const $ = id => ids[id] ||= (() => { const node = E('div'); (id === 'rooms-heading' ? side : main).append(node); return node })()
  const context = {
    $, E, S: strings[lang], LANG: lang, R: null, last: '', cur: 'r', PCTX: null, roomScheduler: null, innerWidth: 1200,
    region: () => 'ko-KR', tm: () => '10:00', nm: r => r.title, short: name => name, pn: name => name,
    md: text => E('div', 'md', text), participantIcon: () => E('span', 'hi'), profileIcon: () => E('span', 'hi'),
    camp: () => messages[lang].camp, api() {}, matchMedia: () => ({matches: narrow, addEventListener() {}}),
    NodeFilter: {}, document: {documentElement: root, querySelector: s => root.querySelector(s), addEventListener() {},
      createElement: tag => E(tag), createElementNS: (ns, tag) => E(tag), createTreeWalker: () => ({nextNode: () => false})},
  }
  context.window = context
  Node.shown = Node.focused = null
  const drawing = runInNewContext(`${source}\n${read('assets/campfire.js')}
    if (${threads}) window.campfire = setupCampfire({$, E, api, pn, tm, short, askLine, camp, region, current: () => cur,
      toggleSet() {}, closeSet() {}, icon: participantIcon, refresh() {}})
    ;({renderRoom})`, context)
  return {...drawing, log: $('log'), panel: root.querySelector('.cf-thread')}
}

const people = [{id: 'g', name: '그록'}, {id: 'm', name: '뮤즈'}].map(p => ({...p, state: 'joined', machine: 'local'}))
const ask = (to, state, more) => ({to, at: 1, state, ...more})
const room = (asks, more = []) => ({id: 'r', kind: 'chat', status: 'open', title: '방', people, messages: [
  {n: 1, kind: 'owner', text: '@그록 @뮤즈 어때?', at: 1, asks},
  ...more,
]})
const answer = {n: 2, kind: 'talk', by: 'g', from: '그록', text: '좋습니다', at: 2}
const line = node => node.querySelector('.asks')

test('the line names the question and the state of each agent, in every language', () => {
  for (const lang of Object.keys(names)) {
    const {asks} = strings[lang]
    for (const [state, more] of [['accepted'], ['working'], ['answered', {n: 2}], ['passed']]) {
      const ui = setup({lang})
      ui.renderRoom(room([ask('g', state, more), ask('m', 'working')], [answer]))
      assert.equal(line(ui.log).textContent, `#1 · 그록 ${asks[state]} · 뮤즈 ${asks.working}`)
      assert.equal(ui.log.querySelectorAll('.asks').length, 1, 'a message without questions has no line')
    }
  }
})

test('a failure gives its reason on hover and to a screen reader', () => {
  const ui = setup()
  ui.renderRoom(room([ask('g', 'failed', {n: 2, why: '로그인이 필요합니다'})], [{n: 2, kind: 'note', text: '그록: 로그인이 필요합니다', at: 2}]))
  const failed = line(ui.log).querySelector('.failed')
  assert.equal(failed.title, '로그인이 필요합니다')
  assert.equal(failed.querySelector('.spoken').textContent, ': 로그인이 필요합니다')
  assert.equal(failed.textContent, '그록 실패: 로그인이 필요합니다')
  assert.equal(ui.log.querySelector('.note').textContent, '그록: 로그인이 필요합니다')
})

test('the screen is drawn again when only a state changes', () => {
  const ui = setup(), messages = [answer]
  ui.renderRoom(room([ask('m', 'accepted')], messages))
  const before = line(ui.log)
  ui.renderRoom(room([ask('m', 'accepted')], messages))
  assert.equal(line(ui.log), before, 'nothing changed')
  ui.renderRoom(room([ask('m', 'working')], messages))
  assert.equal(line(ui.log).textContent, '#1 · 뮤즈 작업 중')
})

test('an answer in the room is shown by its button, with and without the thread panel', () => {
  for (const threads of [true, false]) {
    const ui = setup({threads})
    ui.renderRoom(room([ask('g', 'answered', {n: 2})], [answer]))
    line(ui.log).querySelector('button').onclick()
    assert.equal(Node.shown, ui.log.querySelector('[data-n="2"]'))
    assert.equal(Node.focused, Node.shown)
  }
})

test('an answer folded into a thread is shown in its thread', () => {
  const ui = setup()
  ui.renderRoom(room([ask('g', 'answered', {n: 2})], [{...answer, text: '↳ #1 좋습니다'}]))
  assert.equal(ui.log.querySelector('[data-n="2"]').hidden, true)
  line(ui.log).querySelector('button').onclick()
  assert.equal(ui.panel.hidden, false)
  assert.equal(Node.shown, ui.panel.querySelector('[data-n="2"]'))
})

test('a question asked in a thread has its line in the thread, and the thread makes way for the answer on a phone', () => {
  const ui = setup({narrow: true})
  ui.renderRoom(room(undefined, [
    {n: 2, kind: 'owner', text: '↳ #1 @그록 왜?', at: 2, asks: [ask('g', 'answered', {n: 3})]}, {...answer, n: 3}]))
  ui.log.querySelector('.cf-link').onclick()
  assert.equal(line(ui.panel).textContent, '#2 · 그록 답 도착')
  line(ui.panel).querySelector('button').onclick()
  assert.equal(ui.panel.hidden, true)
  assert.equal(Node.shown, ui.log.querySelector('[data-n="3"]'))
})
