import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import vm from 'node:vm'

const script = readFileSync(new URL('../assets/t3.js', import.meta.url), 'utf8')
const tick = () => new Promise(resolve => setImmediate(resolve))

function mount(reply) {
  const host = {room:'test:a', n:7, text:'한글 & #7\n<code>', answers:{}, refreshed:0}
  const calls = [], opened = [], mounted = [], timers = new Set()
  const E = (tag, cls, textContent) => ({
    tag, cls, textContent, hidden:false, value:'', children:[], dataset:{},
    append(...nodes) { this.children.push(...nodes) },
    get childElementCount() { return this.children.length },
    replaceChildren(...nodes) { this.children = nodes },
    setAttribute(name,value) { this[name] = value },
    querySelectorAll(tag) { return this.children.filter(node => node.tag === tag) },
    focus() { host.focused = this },
  })
  const button = (cls, text, click) => ({...E('button', cls, text),click})
  const window = {open:url => opened.push(url), addEventListener(){}}
  vm.runInNewContext(script, {
    window, document:{ addEventListener(){} }, navigator:{onLine:true}, URL,
    confirm:text => { host.asked = text; return host.confirm }, clearTimeout:fn => timers.delete(fn),
    setTimeout:(fn,ms) => { fn.delay = ms; timers.add(fn); return fn },
  })
  const dev = window.setupT3({
    api:async (path,body) => {
      calls.push([path, JSON.parse(JSON.stringify(body))])
      return reply(body,path)
    },
    E, button, history:{before:(...args) => mounted.push(...args)}, form:{},
    source:() => host, region:() => host.lang || 'en-US', refresh() { host.refreshed++ },
    answer:n => host.answers[n],
  })
  dev.labels('Chat')
  const flat = node => typeof node === 'string' || node.hidden ? [] : [node, ...node.children.flatMap(flat)]
  const all = () => mounted.flatMap(flat)
  const find = text => all().find(node => node.textContent === text)
  const click = async text => {
    const target = find(text)
    assert.ok(target && !target.disabled, text)
    target.click()
    await tick()
  }
  return {host, calls, opened, dev, click, all, find, timers}
}

test('development drafts are private by default, available without the Rust server, and only open after confirmation', async () => {
  const ui = mount(() => {throw Object.assign(new Error(), {status:404})})
  assert.equal(ui.calls.length, 0)
  await ui.click('Develop')
  assert.deepEqual(ui.calls, [['rooms/test%3Aa/t3/7',{action:'status'}]])
  await ui.click('Open public draft ↗')
  assert.deepEqual(ui.opened, [])
  ui.host.confirm = true
  await ui.click('Open public draft ↗')
  const url = new URL(ui.opened[0])
  assert.equal(url.origin + url.pathname, 'https://app.t3.codes/new')
  assert.deepEqual([...url.searchParams], [['prompt', ui.host.text]])
  const field = ui.all().find(n => n.tag === 'textarea')
  field.value = 'a'.repeat(8001)
  field.oninput()
  assert.equal(ui.find('Open public draft ↗').disabled, true)
  await ui.click('Chat')
  await ui.click('Develop')
  assert.equal(field.value.length, 8001)
  ui.dev.close()
  assert.equal(field.value, '')
})
test('only an explicitly confirmed start in write mode submits an edited draft, then waits for reconciliation', async () => {
  const ui = mount(({action}) => ({mode:'write', link:action === 'launch' ? {status:'starting'} : null}))
  await ui.click('Develop')
  await ui.click('Start task')
  assert.equal(ui.calls.length, 1)
  const field = ui.all().find(n => n.tag === 'textarea')
  field.value = 'edited'
  field.oninput()
  ui.host.confirm = true
  await ui.click('Start task')
  assert.deepEqual(ui.calls[1][1], {action:'launch',prompt:'edited'})
  assert.ok(ui.find('Find a thread'))
  assert.ok(!ui.find('Start task') && !ui.find('Unlink'))
})
test('late responses cannot replace a new selection and timers stop outside the tab', async () => {
  const old = Promise.withResolvers()
  let count = 0
  const ui = mount(() => ++count === 1 ? old.promise : {mode:'read',link:{id:'new',title:'New',status:'running'}})
  await ui.click('Develop')
  ui.dev.close()
  ui.host.n = 8
  await ui.click('Develop')
  old.resolve({mode:'write',link:{id:'old',title:'Old',status:'done'}})
  await tick()
  assert.ok(ui.find('New') && !ui.find('Old'))
  assert.equal(ui.timers.size, 1)
  ui.dev.cover(true)
  assert.equal(ui.timers.size, 0)
  ui.dev.cover(false)
  assert.equal(ui.timers.size, 1)
  await ui.click('Refresh')
  assert.deepEqual(ui.calls.at(-1), ['rooms/test%3Aa/t3/8',{action:'refresh',threadId:'new'}])
  await ui.click('Chat')
  assert.equal(ui.timers.size, 0)
})
test('a private result stays out of a room until explicitly shared with the expected thread ID', async () => {
  const ui = mount(({action}) => ({mode:'read',link:{
    id:'only', status:'done', title:'Done', summary:'Private', shared:action==='share',
    url:'https://app.t3.codes.evil.test/threads/me/only',
  }}))
  await ui.click('Develop')
  assert.ok(!ui.find('Start task'))
  assert.equal(ui.all().filter(n => n.tag === 'a').length, 1)
  const field = ui.all().find(n => n.tag === 'textarea')
  field.value = 'x'.repeat(3001)
  field.oninput()
  assert.ok(ui.find('Share to room').disabled)
  field.value = 'Public'
  field.oninput()
  await ui.click('Refresh')
  await ui.click('Share to room')
  assert.equal(ui.calls.length, 2)
  ui.host.confirm = true
  await ui.click('Share to room')
  assert.deepEqual(ui.calls.at(-1)[1], {action:'share',threadId:'only',text:'Public'})
  assert.ok(!ui.find('Share to room'))
})
test('connection is a trusted local link in a separate tab, followed by an explicit check and disconnect', async () => {
  let signedIn = false
  let url = 'https://untrusted.test/oauth/mcp/authorize'
  let access = 'write'
  const ui = mount((_, path) => {
    if (path === 't3/connect') return {url,access}
    if (path === 't3/disconnect') signedIn = false
    return {mode:signedIn ? 'read' : 'offline',canConnect:!signedIn}
  })
  await ui.click('Develop')
  await ui.click('Connect T3')
  assert.ok(!ui.find('Sign in to T3 ↗'))
  url = 'http://127.0.0.1:2780/oauth/mcp/authorize?state=demo'
  await ui.click('Connect T3')
  const login = ui.find('Sign in to T3 ↗')
  assert.equal(login.href, url)
  assert.equal(login.target, '_blank')
  assert.equal(login.rel, 'noopener noreferrer')
  const told = word => ui.all().some(n => n.textContent?.includes('choose “' + word + '”'))
  assert.ok(told('Supervised') && !told('Read only'))
  await ui.click('Check connection')
  access = 'read'
  await ui.click('Connect T3')
  assert.ok(told('Read only') && !told('Supervised'))
  await ui.click('Check connection')
  access = 'full'
  await ui.click('Connect T3')
  assert.ok(told('Supervised” or “Full access') && !told('Read only'))
  signedIn = true
  await ui.click('Check connection')
  assert.ok(!ui.find('Sign in to T3 ↗'))
  ui.host.confirm = true
  await ui.click('Disconnect T3 account')
  assert.equal(signedIn, false)
  assert.ok(ui.find('Connect T3'))
})
test('a task under a name that T3 made keeps its link', async () => {
  const link = {id:'mcp:launch:da99', status:'running', title:'Launched', url:'https://app.t3.codes/threads/e/mcp%3Alaunch%3Ada99'}
  const links = async change => {
    const ui = mount(() => ({mode:'read',link:{...link,...change}}))
    await ui.click('Develop')
    return ui.all().filter(n => n.href?.includes('/threads/')).map(n => n.href)
  }
  assert.deepEqual(await links({}),[link.url])
  assert.deepEqual(await links({id:'mcp:launch:other'}),[])
})
test('a failed refresh keeps the selected task, and unlink is explicit and scoped', async () => {
  const ui = mount(({action}) => {
    if (action === 'refresh') throw new Error()
    if (action === 'list') return {mode:'read', threads:[{id:'task', title:'Task title'}]}
    if (action === 'link') return {mode:'read',link:{id:'task', title:'Existing', status:'running', url:'https://app.t3.codes/threads/e/task'}}
    return {mode:'read', link:null}
  })
  await ui.click('Develop')
  await ui.click('Find a thread')
  const select = ui.all().find(n => n.tag === 'select')
  select.value = select.children[0].value
  await ui.click('Link')
  assert.deepEqual(ui.calls.at(-1)[1], {action:'link',threadId:'task'})
  await ui.click('Refresh')
  assert.ok(ui.find('Existing'))
  assert.ok(ui.all().some(n => n.href === 'https://app.t3.codes/threads/e/task'))
  await ui.click('Unlink')
  assert.equal(ui.calls.at(-1)[1].action, 'refresh')
  ui.host.confirm = true
  await ui.click('Unlink')
  assert.deepEqual(ui.calls.at(-1)[1], {action:'unlink',threadId:'task'})
  assert.ok(!ui.find('Existing'))
  ui.host.lang = 'ko-KR'
  ui.dev.labels('스레드')
  assert.ok(ui.find('개발') && ui.find('기존 작업 찾기'))
})

test('clearing a lost launch requires an empty lookup and confirmation, never relaunches', async () => {
  const ui = mount(({action}) => ({mode:'write',link:action==='clearPending' ? null :
    {id:'',requestId:'attempt',title:'BotTalks · attempt',status:'starting'},
    threads:action==='list' ? [] : undefined}))
  await ui.click('Develop')
  assert.ok(!ui.find('Clear pending request'))
  await ui.click('Find a thread')
  await ui.click('Clear pending request')
  assert.equal(ui.calls.length, 2)
  ui.host.confirm = true
  await ui.click('Clear pending request')
  assert.deepEqual(ui.calls.at(-1)[1], {action:'clearPending',requestId:'attempt'})
  assert.ok(ui.find('Start task'))
  assert.ok(!ui.calls.some(([,req])=>req.action==='launch'))
})

test('expired OAuth keeps Connect T3 available and validation errors do not drop an active session', async () => {
  let expired = false, rejectUnlink = true
  const ui = mount(({action}) => {
    if (expired) throw Object.assign(new Error('re-auth'), {status:403, code:'t3_auth_required'})
    if (action === 'unlink' && rejectUnlink) throw Object.assign(new Error('conflict'), {status:400})
    return {mode:'write', link:{id:'t1', title:'Active task', status:'running'}}
  })
  await ui.click('Develop')
  assert.ok(ui.find('Active task'))
  ui.host.confirm = true
  await ui.click('Unlink')
  // Validation 400 must not kick the tab offline or hide online actions
  assert.ok(ui.find('Refresh') && ui.find('Unlink'))
  expired = true
  await ui.click('Refresh')
  // Expired auth (t3_auth_required) must keep Connect T3 accessible immediately
  assert.ok(ui.find('Connect T3'))
})

test('refresh errors slow down polling, recovery restores cadence and completion stops it', async () => {
  const active = {mode:'write', link:{id:'abc',status:'running',title:'Build'}}
  let polls = 0
  const ui = mount(({action}) => {
    if (action === 'status') return active
    assert.equal(action,'refresh')
    polls++
    if (polls <= 2) throw new Error('network')
    if (polls <= 5) return {...active,error:'unavailable'}
    if (polls === 6) return active
    return {...active,link:{...active.link,status:'done'}}
  })
  await ui.click('Develop')
  for (const delay of [7000,14000,28000,56000,60000,60000,7000]) {
    assert.equal(ui.timers.size,1)
    const [poll] = ui.timers
    assert.equal(poll.delay,delay)
    ui.timers.delete(poll)
    await poll()
  }
  assert.equal(ui.timers.size,0)
  assert.equal(polls,7)
  assert.ok(!ui.calls.some(([,r]) => r.action === 'launch'))
})

test('history shows scoped timings, repeated errors and recovery in the selected language', async () => {
  const failure = {action:'refresh',outcome:'network',count:3}
  const ui = mount(({action},path) => ({
    mode:'read', link:{id:'abc',status:'running',title:'Build'},
    history:path.endsWith('/7') ? {
      events:[{...failure,at:1700000000000,durationMs:240,elapsedMs:3500}],
      alerts:[{...failure,recovered:action==='refresh'}],
    } : undefined,
  }))
  await ui.click('Develop')
  const log = ui.all().find(n => n.tag === 'details')
  assert.ok(log && !log.open)
  assert.ok(ui.all().some(n => n.tag==='summary' && n.textContent.includes('Repeated failures')))
  log.open = true
  log.ontoggle()
  assert.ok(ui.find('Check that the T3 server is running.'))
  assert.ok(ui.find('Refresh · Network error ×3'))
  assert.ok(ui.all().some(n => n.textContent?.includes('240 ms') && n.textContent.includes('3.5 s')))
  await ui.click('Refresh')
  assert.ok(log.open)
  assert.ok(ui.find('Recovered'))
  assert.ok(!ui.find('Check that the T3 server is running.'))
  ui.host.lang = 'ko-KR'
  ui.dev.labels('대화')
  assert.ok(ui.find('복구됨') && ui.find('새로고침 · 통신 오류 ×3'))
  ui.dev.close()
  ui.host.n = 8
  await ui.click('개발')
  assert.ok(!log.open && !ui.find('복구됨'))
  assert.ok(!ui.all().some(n => n.tag==='details'))
})

test('an expired session retains server diagnostics without scheduling another attempt', async () => {
  const ui = mount(({action}) => {
    if (action === 'status') return {mode:'read',link:{id:'x',status:'running'},history:{events:[],alerts:[]}}
    const failure = {action:'refresh',outcome:'auth',count:2}
    throw Object.assign(new Error(), {
      status:403, code:'t3_auth_required',
      history:{events:[{...failure,at:1700000000000,durationMs:10}],alerts:[{...failure,recovered:false}]},
    })
  })
  await ui.click('Develop')
  const log = ui.all().find(n => n.tag === 'details')
  log.open = true
  log.ontoggle()
  assert.ok(ui.find('No activity for this message yet.'))
  await ui.click('Refresh')
  assert.ok(ui.find('Connect T3') && ui.find('Sign in to T3 again.'))
  assert.equal(ui.timers.size,0)
  for (const lang of ['es-ES','zh-CN','vi-VN','pl-PL','ja-JP']) {
    ui.host.lang = lang
    ui.dev.labels('Chat')
    assert.ok(ui.all().some(n => n.tag === 'summary' && n.textContent && !n.textContent.includes('undefined')))
    assert.ok(ui.all().some(n => n.textContent?.includes(' ×2')))
  }
})

const task = {id:'t1', title:'Build <b>it</b>', status:'done', url:'https://app.t3.codes/threads/e/t1'}
const linked = (more = {}) => ({mode:'write', link:{...task}, answers:[8,9], ...more})
const answers = () => ({8:{author:'Grok', text:'Use a queue'}, 9:{author:'Muse', text:'First line\nSecond line'}})
const field = ui => ui.all().find(n => n.tag === 'textarea' && n.ariaLabel === 'Edit before sending')
const sends = ui => ui.calls.filter(([,body]) => body.action === 'send').map(([,body]) => body)
const text = ui => ui.all().map(n => n.textContent).join('\n')
async function choose(ui, n) {
  await ui.click('Send an answer')
  const choice = ui.all().find(row => row.tag === 'button' && row.children.some(c => c.textContent?.endsWith('#' + n)))
  choice.click()
  await tick()
}

test('an answer goes to T3 only after the owner has seen the task and the exact text', async () => {
  const ui = mount(({action}) => linked(action === 'send' ? {link:{...task,status:'running'}} : {}))
  ui.host.answers = answers()
  await ui.click('Develop')
  await choose(ui, 9)
  assert.equal(field(ui).value, 'First line\nSecond line')
  field(ui).value = '  First\n<img src=x>  '
  field(ui).oninput()
  await ui.click('Review')
  assert.ok(ui.find('Send this to T3?') && ui.find('Task · Build <b>it</b>') && ui.find('First\n<img src=x>'))
  await ui.click('Edit')
  assert.ok(!ui.find('Send to T3'), 'an edited text is checked again')
  field(ui).value += ' second'
  field(ui).oninput()
  await ui.click('Review')
  ui.find('Send to T3').click({detail:2})
  await tick()
  assert.deepEqual(sends(ui), [], 'nothing leaves before the last click, and a double click is not that click')
  ui.host.answers[9].sentAt = 5
  await ui.click('Send to T3')
  assert.deepEqual(sends(ui), [{action:'send', n:9, text:'First\n<img src=x>   second', threadId:'t1'}])
  assert.equal(ui.host.focused, ui.find('Sent to T3'))
  assert.equal(ui.host.refreshed, 1, 'the room shows its new mark')
  assert.ok(!ui.find('Send again') && !field(ui))
  assert.equal(ui.timers.size, 1, 'the task is followed again')
})
test('sending an answer again needs its own yes, also when another tab has just sent it', async () => {
  const ui = mount(({action}) => {
    if (action === 'send' && sends(ui).length === 1) throw Object.assign(new Error('서버 글'), {status:409, code:'t3_send_repeated'})
    return linked()
  })
  ui.host.answers = answers()
  await ui.click('Develop')
  await choose(ui, 8)
  await ui.click('Review')
  await ui.click('Send to T3')
  assert.ok(ui.find('This answer was sent in the meantime. Review it again if you want to send it once more.'))
  assert.equal(ui.calls.at(-1)[1].action, 'status', 'the tab asks for the state of now')
  ui.host.answers[8].sentAt = 1234
  ui.dev.update()
  const warning = 'This answer was already sent. Sending it again adds it to T3 a second time.'
  assert.ok(ui.find(warning) && !ui.find('Send to T3') && !ui.find('Send again'))
  await ui.click('Review')
  assert.ok(ui.find(warning))
  await ui.click('Send again')
  assert.deepEqual(sends(ui).at(-1), {action:'send', n:8, text:'Use a queue', sentAt:1234, threadId:'t1'})
  await ui.click('Send an answer')
  assert.equal(ui.all().filter(n => n.textContent === 'Sent to T3').length, 1, 'the list marks this answer')
})
test('the send control exists only for a linked task, with write access', async () => {
  let state
  const ui = mount(() => state)
  ui.host.answers = answers()
  for (const other of [linked({mode:'read',answers:undefined}), linked({mode:'offline',canConnect:true}), linked({link:null}),
    linked({link:{id:'',requestId:'r',title:'T',status:'starting'}})]) {
    state = other
    await ui.click('Develop')
    assert.ok(!ui.find('Send an answer'), JSON.stringify(other))
    ui.dev.close()
    ui.dev.labels('Chat')
    await ui.click('Chat')
  }
  state = linked({link:{...task,wide:true}})
  await ui.click('Develop')
  await ui.click('Send an answer')
  assert.ok(ui.find('This task runs with wider permissions than BotTalks, so T3 may refuse the message.'), 'before the owner writes')
  state = linked({link:{...task,id:'t2'}})
  await ui.click('Refresh')
  assert.ok(!ui.find('Choose an answer') && ui.find('Send an answer'), 'another task needs a new choice')
  state = linked({answers:[]})
  await ui.click('Send an answer')
  assert.ok(ui.find('There is no answer to this message yet.'))
})
test('a refused message keeps the text and says why, in every language', async () => {
  const codes = ['mode','waiting','missing','closed','denied','offline','unconfirmed','unsaved','repeated'].map(c => 't3_send_' + c).concat('t3_busy')
  let code
  const ui = mount(({action}) => linked(action === 'send' ? {error:'서버 글', code} : {}))
  ui.host.answers = answers()
  await ui.click('Develop')
  await choose(ui, 8)
  field(ui).value = 'Mine'
  field(ui).oninput()
  await ui.click('Review')
  const send = ui.find('Send to T3'), seen = new Set()
  for (const lang of ['ko','en','zh','es','pl','vi','ja']) {
    ui.host.lang = lang
    ui.dev.labels('Chat')
    for (code of codes) {
      send.click()
      await tick()
      assert.ok(ui.host.focused.textContent && ui.host.focused.textContent !== '서버 글', lang + code)
      seen.add(ui.host.focused.textContent)
      assert.ok(ui.find('Mine'))
    }
    assert.ok(!text(ui).includes('undefined'), lang)
  }
  assert.equal(seen.size, 70)
  assert.equal(ui.timers.size, 0, 'the reason stays until the owner is done')
})
test('an answer that may have arrived blocks the next one until the owner has looked in T3', async () => {
  let open = false, mode = 'write'
  const ui = mount(({action}) => {
    if (action === 'send') { open = true; throw new Error('network') }
    if (action === 'clearOutgoing') open = false
    return linked({mode, ...(open && {link:{...task,status:'sendUnconfirmed',requestId:'r1',n:8}})})
  })
  ui.host.answers = answers()
  await ui.click('Develop')
  await choose(ui, 8)
  field(ui).value = 'My version'
  field(ui).oninput()
  await ui.click('Review')
  await ui.click('Send to T3')
  await tick()
  assert.ok(ui.find('Check if it arrived') && text(ui).includes('#8 · It is not known if this answer reached T3.'))
  assert.ok(!ui.find('Send an answer') && !ui.find('Send to T3') && !ui.find('Unlink'))
  assert.equal(ui.timers.size, 0)
  mode = 'offline'
  await ui.click('Refresh')
  await ui.click('I checked in T3')
  assert.match(ui.host.asked, /Have you looked in T3/)
  assert.ok(!ui.calls.some(([,body]) => body.action === 'clearOutgoing'))
  ui.host.confirm = true
  await ui.click('I checked in T3')
  assert.deepEqual(ui.calls.at(-1)[1], {action:'clearOutgoing', requestId:'r1'})
  mode = 'write'
  await ui.click('Check connection')
  assert.equal(sends(ui).length, 1, 'nothing is sent by itself')
  await choose(ui, 8)
  assert.equal(field(ui).value, 'My version')
})
test('a tab that finds the server busy keeps its task', async () => {
  let busy = false
  const ui = mount(() => {
    if (busy) throw Object.assign(new Error('요청을 처리 중입니다.'), {status:400, code:'t3_busy'})
    return linked()
  })
  await ui.click('Develop')
  busy = true
  await ui.click('Send an answer')
  assert.ok(ui.find('An earlier request is still running. Check again in a moment.') && ui.find('Refresh'))
  assert.ok(!ui.find('Check connection'))
})
test('an answer over 8000 characters cannot be reviewed, and Cancel drops the edit', async () => {
  const ui = mount(() => linked())
  ui.host.answers = answers()
  await ui.click('Develop')
  await choose(ui, 8)
  for (const [value, ok] of [['😀'.repeat(8000), true], ['가'.repeat(8001), false], [' \n ', false]]) {
    field(ui).value = value
    field(ui).oninput()
    assert.equal(ui.find('Review').disabled, !ok)
  }
  await ui.click('Cancel')
  assert.equal(ui.host.focused, ui.find('Send an answer'))
  await choose(ui, 8)
  assert.equal(field(ui).value, 'Use a queue')
})
