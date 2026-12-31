import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8')
const window = {}
runInNewContext(read('assets/locales.js'), { window })
const { names, regions, resolve, messages } = window.botLocales
const html = read('ui-chat.html')
const languages = ['zh', 'es', 'pl', 'vi', 'ja']

test('언어 설정은 지역 태그를 인식하고 주소, 저장값, 호스트, 브라우저 순으로 선택한다', () => {
  assert.deepEqual(Object.keys(names), ['ko', 'en', ...languages])
  assert.equal(resolve('es-MX', 'ja', 'ko'), 'es')
  assert.equal(resolve(null, 'pl_PL', 'vi-VN', 'en'), 'pl')
  assert.equal(resolve('xx', null, 'zh-Hans-CN', 'ko'), 'zh')
  assert.equal(resolve(null, '', undefined, 'JA-jp'), 'ja')
  assert.equal(resolve('constructor', '__proto__', 'fr'), 'en')
  for (const code of Object.keys(names)) {
    assert.equal(resolve(regions[code]), code)
    assert.doesNotThrow(() => new Intl.DateTimeFormat(regions[code]).format(0))
  }
})

// Check all nested fields, including parameterized text and step-by-step guides.
function checkShape(actual, source, path) {
  if (Array.isArray(source)) {
    assert.ok(Array.isArray(actual), path)
    assert.equal(actual.length, source.length, path)
  }
  if (typeof source === 'object') {
    for (const [key, value] of Object.entries(source)) checkShape(actual[key], value, path + '.' + key)
    return
  }
  assert.equal(typeof actual, typeof source, path)
  if (typeof source === 'string' && source) assert.ok(actual.length, path)
}

test('새 언어는 기본 UI와 메모, 예약, 스레드의 모든 문구를 제공한다', () => {
  const start = html.indexOf('const SS=')
  const end = html.indexOf('for (const [code, messages]', start)
  const reference = runInNewContext(html.slice(start, end) + '\nSS.en')
  for (const code of languages) {
    const m = messages[code]
    checkShape(m.app, reference, code)
    checkShape(m, messages.en, code)
    for (const section of ['notes', 'composer', 'push', 'formats', 'schedule']) {
      checkShape(m[section], messages.zh[section], code + '.' + section)
    }
    assert.ok(m.app.sel(0))
    for (const fn of [m.app.sel, m.app.unread, m.camp.replies, m.notes.offlineQueued]) {
      assert.ok(fn(42).includes('42'))
    }
    assert.ok(m.camp.destination('A $& B').includes('A $& B'))
    assert.ok(m.app.typing('DEV').includes('DEV'))
    assert.ok(m.notes.prompt('Blog').includes('Blog'))
    assert.ok(m.composer.remove('A.png').includes('A.png'))
    assert.ok(m.schedule.title === m.ui.schedule)
    assert.equal(m.notes.room, m.push.title)
    assert.doesNotMatch(JSON.stringify(m), /[가-힣]/)
  }
})

test('번역과 화면 스크립트가 배포 파일과 PWA 캐시에 포함된다', () => {
  const worker = read('sw.js')
  const release = read('scripts/build-release.mjs')
  const css = read('assets/bottalks.css')
  const campfire = read('assets/campfire.js')
  const assets = [...html.matchAll(/<script src="(assets\/[^"]+)"/g)].map(match => match[1])
  assert.match(assets[0], /^assets\/locales\.js\?v=/)
  for (const asset of assets) {
    assert.ok(worker.includes("'/" + asset + "'"), asset)
    assert.ok(release.includes("'" + asset.split('?')[0] + "'"), asset)
  }
  const styleHref = html.match(/<link rel="stylesheet" href="(assets\/bottalks\.css\?v=\d+)"/)?.[1]
  assert.ok(styleHref && worker.includes("'/" + styleHref + "'"))
  assert.ok(html.includes('id="edition-toggle"') && html.includes('class="ny-dawn" aria-hidden="true"'))
  assert.ok(release.includes("'assets/newyear.svg'"))
  assert.ok(!html.includes('id="campfire-toggle"'))
  assert.ok(html.includes('id="side-toggle"') && html.includes('id="resize-side"') && html.includes('id="resize-settings"'))
  assert.ok(campfire.includes("resize-thread") && campfire.includes("bindResizer"))
  assert.ok(css.includes('[data-edition="newyear"]') && css.includes('.panel-resizer') && css.includes('.side-closed'))
  for (const code of Object.keys(names)) {
    const u = messages[code].ui
    for (const key of ['newYear', 'sideOpen', 'sideClose', 'resizeSide', 'resizeThread', 'resizeSettings']) {
      assert.equal(typeof u[key], 'string', `${code}.ui.${key}`)
      assert.ok(u[key].length > 0, `${code}.ui.${key}`)
    }
  }
})

test('지난 크리스마스 에디션은 남지 않고, 꺼 둔 사람은 꺼진 채로 새해 에디션을 만난다', () => {
  for (const file of ['ui-chat.html', 'sw.js', 'assets/bottalks.css', 'assets/campfire.js', 'assets/locales.js', 'scripts/build-release.mjs']) {
    assert.doesNotMatch(read(file), /christmas|xmas|santa|크리스마스|🎄|🎅|❄/i, file)
  }
  const source = html.slice(html.indexOf('function applyChatEdition()'), html.indexOf('function applyChatTheme()'))
  const edition = (stored, search = '') => {
    const chatRoot = { dataset: {} }
    new Function('chatRoot', 'preferredEdition', 'location', source + ';applyChatEdition()')(chatRoot, stored, { search })
    return chatRoot.dataset.edition
  }
  for (const stored of [null, 'christmas', 'newyear']) assert.equal(edition(stored), 'newyear', String(stored))
  assert.equal(edition('default'), 'default')
  assert.equal(edition('default', '?edition=christmas'), 'default')
  assert.equal(edition('default', '?edition=newyear'), 'newyear')
  assert.equal(edition('christmas', '?edition=default'), 'default')
})
