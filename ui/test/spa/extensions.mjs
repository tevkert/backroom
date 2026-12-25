// SPA tests: extension elements, slots, modals and shell elements.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { JSDOM } from 'jsdom'
import { check } from '../contract.mjs'
import { RECORD_ACTIONS, adoptWindow, auditPage, governance, inbox, incidental, mount, page, record, shellRead, sleep, teardown, test, testUrl } from './harness.mjs'
import { AWAITING, M32_FIELD_PROPS, M32_PAGE_PROPS, M32_WIDGET_PROPS, M33_SHELL_PROPS, actionEntry, article, articleSchema, card, chartData, choose, completed, createdAs, dashboardItem, dialogButton, dialogForm, entry, field, go, group, headerAction, heading, listPage, listWidget, listWidgetItem, m10Manifest, m12Manifest, m17FileSchema, m17Image, m17LinkSchema, m17Orders, m17PageApi, m17PageSchema, m17Saved, m17Section, m17Settings, m17Shop, m17Widget, m17WidgetApi, m17WidgetSchema, m27Slot, m27TabApi, m28bInline, m29Import, m29List, m29OpenImport, m29UploadCalls, m29Uploads, m31Bar, m31Trigger, m32Boot, m32Define, m32Dialog, m32DialogButton, m32ModalApp, m32ModalSchema, m32PageApi, m32PageSchema, m32Refusal, m32RefusalSoon, m32Until, m32Watch, m33All, m33Api, m33Manifest, m33One, m33ShellApp, m33Visible, m33WithShell, m9Manifest, mainReady, manifest, metricItem, metricSummary, peek, popTo, recordReply, resourceEntry, rows3, rowsOf, ruBootstrap, sample, shapes, tabbed, tile, valueCard, widgetItem, widgetReads, widgetSlot, withAction, withCount, withDashboard, withTrash, written, toastTexts } from './fixtures.mjs'

test('the pager keeps seven equal slots on every page, so Previous, Next and the clicked button never move', async () => {
  const rows = Array.from({ length: 500 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', articleSchema(), withCount((_, path) => {
    const page = Number(new URLSearchParams(path.split('?')[1]).get('page') ?? 1)
    return listPage(rows.slice((page - 1) * 25, page * 25), page, 500)
  }, 500))
  const seen = []
  for (let page = 1; page <= 20; page++) {
    const slots = app.$$('[data-page-slot]')
    assert.equal(slots.length, 7, `seven slots on page ${page}`)
    assert.ok(slots.every((slot) => /\bw-8\b/.test(slot.className) && /\bshrink-0\b/.test(slot.className)), 'every slot has one fixed width')
    assert.equal(app.$('[data-page-slot][aria-current=page]').textContent, String(page))
    seen.push(slots.map((slot) => slot.textContent).join(' '))
    if (page < 20) await app.click(app.$('button[aria-label="Next page"]'))
  }
  assert.equal(seen[0], '1 2 3 4 5 … 20')
  assert.equal(seen[3], '1 2 3 4 5 … 20', 'page 4 keeps the first window')
  assert.equal(seen[9], '1 … 9 10 11 … 20')
  assert.equal(seen[16], '1 … 16 17 18 19 20')
  assert.equal(seen[19], '1 … 16 17 18 19 20')
})

test('the deferred count fills fixed slots after the rows, and is skipped when totals are off', async () => {
  const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/count')) return { body: { total: 100000, exact: false }, delay: 50 }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello', status: 'in_review' }], true)
  })
  await sleep(150)
  assert.match(rowsOf(app)[0], /count=false/)
  assert.match(rowsOf(app)[0], /fields=title%2Cstatus%2Cid/)
  assert.ok(app.calls.some((call) => call.path === '/resources/articles/count'))
  assert.equal(app.$('[data-count-badge]').textContent, '100k+')
  assert.match(app.$('main').textContent, /1–1 of 100,000\+/)
  assert.ok(app.$('[aria-label="Next page"]').disabled === false, 'has_more drives Next')
  assert.match(app.$('tbody').textContent, /Awaiting review/, 'enum labels from the titled oneOf')

  const off = await mount('/resources/articles', m12Manifest({ totals: { mode: 'off', cap: null } }), () => page([{ id: 1, title: 'Hello' }]))
  assert.ok(!off.calls.some((call) => call.path.includes('/count')), 'no count under `off`')
})

test('view tabs: All first, counts in slots, More for the rest, and a history entry per switch', async () => {
  const views = ['unpaid', 'to_ship', 'refunded', 'late', 'lost', 'gift'].map((name) => ({ name, label: name.replace('_', ' '), help: null, badge: null, count: true }))
  const app = await mount('/resources/articles', m12Manifest({ views }), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/resources/articles/views') return { body: { data: views.map((view, index) => ({ name: view.name, count: index * 1000, exact: true })) } }
    return page([{ id: 1, title: 'Hello' }])
  })
  await sleep(100)
  const tabs = app.$$('[role=tab]').map((tab) => tab.textContent)
  assert.deepEqual(tabs.slice(0, 5), ['All', 'unpaid0', 'to ship1,000', 'refunded2,000', 'late3,000'])
  assert.ok(app.button('More'), 'the rest fold into More')
  await app.click(app.$$('[role=tab]')[1])
  assert.match(app.dom.window.location.search, /view=unpaid/)
  assert.ok(rowsOf(app).some((path) => path.includes('view=unpaid')))
})

test('navigation badges carry a tone and an aria-label in a fixed slot', async () => {
  const schema = m12Manifest({ badge: { tone: 'warning', view: 'unpaid' } })
  const app = await mount('/', schema, (method, path) => {
    if (path === '/badges') return { body: { data: { articles: { count: 12, exact: true, tone: 'warning', view: 'unpaid', label: 'Unpaid' } }, pages: {} } }
    return incidental(method, path)
  })
  const badge = app.$('nav [aria-label="12 unpaid articles"]')
  assert.ok(badge, app.$('nav').innerHTML)
  assert.equal(badge.textContent, '12')
  assert.equal(badge.dataset.tone, 'warning')
})

test('the dashboard commits at once while a slow item loads in its own slot', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('slow-report', 'value'), dashboardItem()])
  const app = await mount('/audit', schema, (method, path) => {
    if (path.startsWith('/widgets/slow-report')) return { body: { data: widgetItem('slow-report', valueCard(42)) }, delay: 1500 }
    if (path === AWAITING) return { body: { data: metricItem() }, delay: 20 }
    if (path.startsWith('/audit')) return { body: auditPage([]) }
    return incidental(method, path)
  })
  go(app, 'Dashboard')
  await sleep(15)
  assert.equal(heading(app), 'Dashboard')
  await sleep(200)
  assert.ok(app.$('[data-slot="slow-report"] [data-pending]'), 'the slow slot still waits')
  assert.match(app.$('[data-slot="metric:articles:awaiting"]').textContent, /3/, 'the other card is not delayed')
})

test('a 404 from /widgets/{id} revokes the slot and revalidates the manifest', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('gone', 'value'), dashboardItem()])
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/gone')) return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path === AWAITING) return { body: { data: metricItem() } }
    return incidental(method, path)
  })
  assert.match(app.$('[data-slot="gone"]').textContent, /Not available/)
  assert.equal(app.calls.filter((call) => call.path === '/schema').length, 2, 'the manifest is asked again')
})

/** Records each `[data-slot]`'s id, span and rows when it is first inserted, from before the app mounts. */
function recordSlots(window, seen) {
  const record = (node) => {
    if (node.nodeType !== 1) return
    for (const slot of [node, ...node.querySelectorAll('[data-slot]')]) {
      if (slot.dataset?.slot && !seen.has(slot.dataset.slot)) seen.set(slot.dataset.slot, `${slot.dataset.slot}:${slot.dataset.span}:${slot.dataset.rows}`)
    }
  }
  new window.MutationObserver((records) => records.forEach((entry) => entry.addedNodes.forEach(record))).observe(window.document, { subtree: true, childList: true })
}
const slotsNow = (app) => app.$$('[data-slot]').map((slot) => `${slot.dataset.slot}:${slot.dataset.span}:${slot.dataset.rows}`)

test('dashboard and strip slots are the same in the first frame and after the load', async () => {
  const schema = withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), dashboardItem({ span: 2 }), widgetSlot('orders-chart', 'chart')])
  const reply = (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/governance') return { body: governance({ waiting: { count: 1, oldest: null } }), delay: 60 }
    if (path === AWAITING) return { body: { data: metricItem() }, delay: 80 }
    if (path.startsWith('/widgets/orders-chart')) return { body: { data: widgetItem('orders-chart', chartData()) }, delay: 100 }
    return incidental(method, path)
  }
  const first = new Map()
  const app = await mount('/', schema, reply, { settle: 300, before: (window) => recordSlots(window, first) })
  assert.deepEqual([...first.values()], ['governance:waiting:1:1', 'metric:articles:awaiting:2:1', 'orders-chart:2:3'], 'the first frame')
  assert.ok(app.$('[data-slot="orders-chart"] svg.ts-chart'), 'every reply landed')
  assert.deepEqual(slotsNow(app), [...first.values()], 'the same ids, order, spans and rows after the load')

  const strip = m10Manifest()
  strip.resources[0].metrics = [metricSummary(), metricSummary({ name: 'drafts', label: 'Drafts', shape: 'chart', span: 2, rows: 2 })]
  const early = new Map()
  const list = await mount('/resources/articles', strip, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem(), { ...metricItem({ name: 'drafts', label: 'Drafts' }), data: chartData() }] }, delay: 80 }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }, { settle: 300, before: (window) => recordSlots(window, early) })
  assert.deepEqual([...early.values()], ['metric:articles:awaiting:1:1', 'metric:articles:drafts:2:2'])
  assert.ok(list.$('[data-slot="metric:articles:drafts"] svg.ts-chart'), 'the strip landed')
  assert.deepEqual(slotsNow(list), [...early.values()])
})

test('a sum partition that turns from a donut into bars keeps its slot', async () => {
  const donut = chartData({ chart: 'donut', x: { type: 'category' }, categories: ['Paid', 'Refunded'], series: [{ key: 'total', label: 'Total', values: [5, 2], tone: null }], total: 7 })
  const bars = chartData({ chart: 'bar', horizontal: true, x: { type: 'category' }, categories: ['Paid', 'Refunded'], series: [{ key: 'total', label: 'Total', values: [5, -2], tone: null }], total: 3 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart', { ranges: ['30d', '90d'], range: '30d' })])
  const app = await mount('/', schema, (method, path) => {
    if (path.includes('range=90d')) return { body: { data: widgetItem('mix', bars, { range: '90d', ranges: ['30d', '90d'] }) } }
    if (path.startsWith('/widgets/mix')) return { body: { data: widgetItem('mix', donut, { range: '30d', ranges: ['30d', '90d'] }) } }
    return incidental(method, path)
  })
  const slot = () => app.$('[data-slot="mix"]')
  const before = [slot().dataset.span, slot().dataset.rows, slot().firstElementChild.className]
  assert.match(slot().textContent, /Total/, 'the donut has its total in the centre')
  const select = slot().querySelector('select')
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, '90d')
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(150)
  assert.deepEqual([slot().dataset.span, slot().dataset.rows, slot().firstElementChild.className], before)
})

test('a 10 ms reply on a dashboard slot shows no placeholder, stale look, or progress bar', async () => {
  const schema = withDashboard(m10Manifest(), [dashboardItem(), widgetSlot('quick', 'value')])
  const app = await mount('/', schema, (method, path) => {
    if (path === AWAITING) return { body: { data: metricItem() }, delay: 10 }
    if (path.startsWith('/widgets/quick')) return { body: { data: widgetItem('quick', valueCard(5)) }, delay: 10 }
    return incidental(method, path)
  }, { settle: 0 })
  await mainReady(app)
  const seen = await sample(150, 5, () => Boolean(app.$('[data-pending="shown"], [data-stale], [data-progress]')))
  assert.ok(!seen.includes(true), 'nothing flashed')
  assert.match(app.$('[data-slot="quick"]').textContent, /5/)
})

test('a record placeholder from Deleted reserves the built-ins\' slots, not Edit', async () => {
  const app = await mount('/resources/articles/records/1?trashed=1', withTrash(m9Manifest()), (method, path) =>
    path.startsWith('/resources/articles/records/1?') ? { body: { data: article(), labels: {}, version: 'v1', actions: { '@restore': null, '@force_delete': null }, trashed: true }, delay: 400 } : incidental(method, path),
  { settle: 0 })
  for (let waited = 0; !app.$('[data-record-actions] .skeleton') && waited < 300; waited += 5) await sleep(5)
  assert.equal(app.$$('[data-record-actions] .skeleton').length, 2, 'Restore and Delete permanently')
  await sleep(500)
  assert.equal(app.$$('[data-record-actions] button').length, 2, 'the same number of buttons lands')
})

test('the header\'s primary slot holds the primary link; the others are in "⋯"; the slot keeps its box without a link', async () => {
  let links = { 1: { '@shop': m17Shop, '@audit_trail': m17Orders } }
  const app = await mount('/resources/articles/records/1', m17LinkSchema(), (method, path) =>
    path === '/resources/articles/records/1' ? { body: { data: { id: 1, title: 'A' }, version: 'v1', links, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const primary = app.$('[data-record-actions] [data-primary-link]')
  assert.equal(primary.tagName, 'A')
  assert.equal(primary.textContent, 'View in shop')
  assert.equal(primary.getAttribute('target'), '_blank')
  await app.click(app.$('[data-record-actions] button[aria-label="More"]'))
  assert.deepEqual(app.$$('[role=menu] a[role=menuitem]').map((anchor) => anchor.textContent), ['Audit trail'])

  links = {}
  const second = await mount('/resources/articles/records/1', m17LinkSchema(), (method, path) =>
    path === '/resources/articles/records/1' ? { body: { data: { id: 1, title: 'A' }, version: 'v1', links, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const empty = second.$('[data-record-actions] [data-primary-link]')
  assert.equal(empty.tagName, 'SPAN', 'the slot keeps its box when the link is None')
  assert.match(empty.className, /h-8 w-20/)
})

test('buttonSlots reserves the primary slot for a primary record link', async () => {
  const app = await mount('/resources/articles/records/1', m17LinkSchema(), () => ({ body: { data: { id: 1, title: 'A' }, version: 'v1', labels: {}, actions: RECORD_ACTIONS }, delay: 2000 }), { settle: 150 })
  assert.equal(app.$$('[data-record-actions] .skeleton').length, 3, 'primary, Edit and "⋯"')
})

test('the record widget strip renders before the field cards, its slots from the manifest [trim-2]', async () => {
  const app = await mount('/resources/articles/records/1', m17WidgetSchema(), m17WidgetApi(() => ({ body: m17Widget() })))
  const strip = app.$('[aria-label="Record widgets"]')
  assert.ok(strip)
  assert.equal(strip.querySelector('[data-slot=sales]').dataset.span, '2')
  const firstCard = app.$$('main dl')[0]
  assert.ok(strip.compareDocumentPosition(firstCard) & app.dom.window.Node.DOCUMENT_POSITION_FOLLOWING, 'the strip comes first')
  assert.deepEqual(app.calls.filter((call) => call.path.includes('/widgets/')).map((call) => call.path), ['/resources/articles/records/1/widgets/sales'])
})

/** Captures `console[level]` while `run` runs. */
async function m32Console(level, run) {
  const original = console[level]
  const seen = []
  console[level] = (...args) => seen.push(args)
  try {
    await run()
  } finally {
    console[level] = original
  }
  return seen
}

const ADA = { human: { 'user:1': 'Ada' }, agent: {}, service: {} }
test('a widget element replaces the body once defined, keeps the chrome, and gets its properties before it connects', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-tile', cache_secs: 60 })])
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(42), { actors: ADA }) } } : incidental(method, path)), { bootstrap: m32Boot(['ext-tile']) })
  const slot = () => app.$('[data-slot="w"]')
  assert.match(slot().textContent, /42/, 'the built-in body while undefined')
  assert.ok(slot().querySelector('[data-backroom-seam]') === null, 'no container while the fallback shows')
  m32Define(app.dom.window, 'ext-tile', M32_WIDGET_PROPS)
  await m32Until(() => slot().querySelector('ext-tile'))
  const el = slot().querySelector('ext-tile')
  assert.ok(el, 'the element is mounted')
  assert.doesNotMatch(slot().textContent, /42/, 'the body is replaced')
  assert.ok(slot().querySelector('[data-refresh]'), 'the chrome stays')
  assert.match(slot().textContent, /w/, 'the title stays')
  assert.equal(el.parentElement.getAttribute('data-backroom-seam'), '')
  assert.ok(el.parentElement.parentElement.className.includes('min-h-8'), 'a value body takes the element\'s height')
  assert.deepEqual(Object.keys(el.atConnect).sort(), [...M32_WIDGET_PROPS].sort(), 'every property is set before it connects')
  assert.deepEqual(el.atConnect.data, valueCard(42))
  assert.equal(el.atConnect.shape, 'value')
  assert.equal(el.atConnect.loading, false)
  assert.equal(el.atConnect.error, null)
  assert.deepEqual(el.atConnect.meta, { actors: ADA, records: undefined, computedAt: '2026-12-03T10:00:00Z', localized: false })
  assert.deepEqual(el.atConnect.context, { panel: 'main', widgetId: 'w', resource: null, recordId: null, pageId: null, locale: 'en', theme: 'light' })
  assert.equal(el.atConnect.host.abi, 1)
  assert.ok(Object.isFrozen(el.atConnect.host), 'the host is frozen')
  assert.equal('upload' in el.atConnect.host, false, 'row 23: a widget host has no upload')
  assert.deepEqual([...el.attributes].map((attribute) => attribute.name), ['data-backroom-element'], 'no property became an attribute')
})

const M32_SHEET = '/vendor/backroom/ext/main/ext/a.css?id=h1'

/**
 * A dashboard with widget `w` shown by `ext-styled`, defined before the bundle, in a window that
 * preloads stylesheets: a constructable `CSSStyleSheet` stand-in records its base URL and text.
 * `sheet(path)` answers the stylesheet's request, and `wait` is the stylesheet wait in ms.
 */
async function m32Styled(sheet, { wait } = {}) {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-styled', cache_secs: 60 })])
  return mount('/', schema, (method, path) => (path.includes('/ext/main/ext/') ? sheet(path) : path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(42)) } } : incidental(method, path)), {
    bootstrap: m32Boot(['ext-styled']),
    settle: 0,
    before: (window) => {
      window.__backroomPreloadStylesheets = true
      if (wait !== undefined) window.__backroomStylesheetWaitMs = wait
      window.CSSStyleSheet = class {
        constructor(init) { this.baseURL = init?.baseURL }
        replace(text) {
          this.text = text
          return Promise.resolve(this)
        }
      }
      m32Define(window, 'ext-styled', M32_WIDGET_PROPS)
    },
  })
}

const m32Css = (body, extra = {}) => ({ body, headers: { 'Content-Type': 'text/css; charset=utf-8' }, ...extra })

test('extension stylesheets: a defined element waits for its stylesheets, then gets them built for adoption, fetched once', async () => {
  const app = await m32Styled(() => m32Css(':host { display: block }', { delay: 400 }))
  const slot = () => app.$('[data-slot="w"]')
  await m32Until(() => slot()?.textContent.includes('42'))
  assert.match(slot().textContent, /42/, 'the built-in body while the stylesheet loads')
  assert.ok(slot().querySelector('ext-styled') === null, 'not mounted before its stylesheet')
  await m32Until(() => slot().querySelector('ext-styled'))
  const el = slot().querySelector('ext-styled')
  assert.ok(el, 'mounted once the stylesheet arrived')
  const host = el.atConnect.host
  assert.equal(host.adoptedStyleSheets.length, 1)
  assert.ok(Object.isFrozen(host.adoptedStyleSheets), 'frozen')
  assert.equal(host.adoptedStyleSheets[0].text, ':host { display: block }')
  assert.equal(host.adoptedStyleSheets[0].baseURL, `http://localhost${M32_SHEET}`, 'its urls resolve against the stylesheet')
  assert.deepEqual([...host.stylesheets], [M32_SHEET], 'the URLs stay')
  assert.equal(app.calls.filter((call) => call.path.includes('/ext/main/ext/')).length, 1, 'one request, at boot')
})

test('extension stylesheets: a failed, non-CSS or @import stylesheet mounts the element with nothing to adopt', async () => {
  for (const reply of [m32Css('nope', { status: 404 }), { body: '<html>', headers: { 'Content-Type': 'text/html' } }, m32Css('@import "b.css";')]) {
    const app = await m32Styled(() => reply)
    await m32Until(() => app.$('[data-slot="w"] ext-styled'))
    const el = app.$('[data-slot="w"] ext-styled')
    assert.ok(el, `mounted after ${JSON.stringify(reply.body)}`)
    assert.equal(el.atConnect.host.adoptedStyleSheets.length, 0, 'the element links them itself')
    assert.deepEqual([...el.atConnect.host.stylesheets], [M32_SHEET])
  }
})

test('extension stylesheets: a slow stylesheet holds the element only for the wait', async () => {
  const app = await m32Styled(() => m32Css('p {}', { delay: 1500 }), { wait: 100 })
  await m32Until(() => app.$('[data-slot="w"] ext-styled'), 1000)
  const el = app.$('[data-slot="w"] ext-styled')
  assert.ok(el, 'mounted after the wait, before the stylesheet')
  assert.equal(el.atConnect.host.adoptedStyleSheets.length, 0)
})

test('extension stylesheets: without preloading (jsdom, an older browser) nothing is fetched and the element mounts at once', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-plain', cache_secs: 60 })])
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(42)) } } : incidental(method, path)), {
    bootstrap: m32Boot(['ext-plain']),
    before: (window) => m32Define(window, 'ext-plain', M32_WIDGET_PROPS),
  })
  const el = app.$('[data-slot="w"] ext-plain')
  assert.ok(el, 'mounted')
  assert.equal(el.atConnect.host.adoptedStyleSheets.length, 0)
  assert.ok(Object.isFrozen(el.atConnect.host.adoptedStyleSheets))
  assert.equal(app.calls.filter((call) => call.path.includes('/ext/')).length, 0, 'no stylesheet request')
})

test('an element defined before the bundle mounts at once; an update sets only what changed; unmount removes it', async () => {
  let tile
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-early', cache_secs: 60 })])
  let value = 42
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(value), { computed_at: `2026-12-03T10:00:0${value - 42}Z` }) } } : incidental(method, path)), {
    bootstrap: m32Boot(['ext-early']),
    before: (window) => { tile = m32Define(window, 'ext-early', M32_WIDGET_PROPS) },
  })
  const el = app.$('[data-slot="w"] ext-early')
  assert.ok(el instanceof tile, 'mounted without a fallback frame')
  el.sets.length = 0
  value = 43
  app.$('[data-slot="w"] [data-refresh]').click()
  await m32Until(() => el.values.data?.value === 43)
  assert.equal(el.values.data.value, 43)
  assert.ok(!el.sets.includes('host') && !el.sets.includes('context') && !el.sets.includes('shape'), `only changed properties are set: ${el.sets}`)
  assert.ok(el.sets.includes('data') && el.sets.includes('meta'))
  go(app, 'Audit')
  await sleep(250)
  assert.equal(el.isConnected, false, 'unmount removes the element')
})

test('a widget element isn\'t mounted while pending, failed or revoked, and sees a failed refresh as `error`', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('slow', 'value', { element: 'ext-d10' }), widgetSlot('bad', 'value', { element: 'ext-d10' }), widgetSlot('gone', 'value', { element: 'ext-d10' }), widgetSlot('ok', 'value', { element: 'ext-d10', cache_secs: 60 })])
  let failing = false
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/slow')) return { body: { data: widgetItem('slow', valueCard(1)) }, delay: 1200 }
    if (path.startsWith('/widgets/bad')) return { status: 500, body: { data: widgetItem('bad', undefined, { error: { code: 'internal', message: 'Broken.', trace_id: 't-2' } }) } }
    if (path.startsWith('/widgets/gone')) return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path.startsWith('/widgets/ok')) return failing ? { status: 500, body: { error: { code: 'internal', message: 'Down.', trace_id: 't-1' } } } : { body: { data: widgetItem('ok', valueCard(5)) } }
    return incidental(method, path)
  }, { bootstrap: m32Boot(['ext-d10']), before: (window) => m32Define(window, 'ext-d10', M32_WIDGET_PROPS) })
  assert.ok(app.$('[data-slot="slow"] ext-d10') === null, 'pending')
  assert.ok(app.$('[data-slot="bad"] ext-d10') === null, 'failed')
  assert.match(app.$('[data-slot="bad"]').textContent, /Broken\./)
  assert.ok(app.$('[data-slot="gone"] ext-d10') === null, 'revoked')
  const ok = app.$('[data-slot="ok"] ext-d10')
  assert.ok(ok)
  failing = true
  app.$('[data-slot="ok"] [data-refresh]').click()
  await m32Until(() => ok.values.error)
  assert.deepEqual(ok.values.error, { message: 'Down.', trace_id: 't-1' }, 'the failed refresh, while the last data shows')
  assert.equal(ok.values.data.value, 5)
  assert.ok(ok.isConnected)
  await m32Until(() => app.$('[data-slot="slow"] ext-d10'))
  assert.ok(app.$('[data-slot="slow"] ext-d10'), 'mounted once the data arrives')
})

test('chart, table and key-value bodies are replaced and their chrome kept; a stats card ignores an element', async () => {
  const chart = chartData()
  const table = { kind: 'table', columns: [{ key: 'n', label: 'N', cell: { type: 'text' } }], rows: [['one']], export_csv: true, empty_text: null }
  const pairs = { kind: 'key_value', entries: [{ label: 'Key', value: 'val', format: null, tone: null }] }
  const schema = withDashboard(m10Manifest(), [
    widgetSlot('c', 'chart', { element: 'ext-shape' }),
    widgetSlot('t', 'table', { element: 'ext-shape' }),
    widgetSlot('k', 'key_value', { element: 'ext-shape' }),
    widgetSlot('s', 'stats', { element: 'ext-shape', stats: 1 }),
  ])
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/c')) return { body: { data: widgetItem('c', chart) } }
    if (path.startsWith('/widgets/t')) return { body: { data: widgetItem('t', table) } }
    if (path.startsWith('/widgets/k')) return { body: { data: widgetItem('k', pairs) } }
    if (path.startsWith('/widgets/s')) return { body: { data: widgetItem('s', { kind: 'stats', stats: [{ title: 'One', card: card(9) }] }) } }
    return incidental(method, path)
  }, { bootstrap: m32Boot(['ext-shape']), before: (window) => m32Define(window, 'ext-shape', M32_WIDGET_PROPS) })
  const shapes = ['c', 't', 'k'].map((id) => app.$(`[data-slot="${id}"] ext-shape`)?.values.shape)
  assert.deepEqual(shapes, ['chart', 'table', 'key_value'])
  assert.ok(app.$('[data-slot="c"] button[aria-pressed]'), 'the chart keeps its table toggle')
  assert.ok(app.$('[data-slot="t"] a[download]'), 'the table keeps its CSV link')
  assert.doesNotMatch(app.$('[data-slot="t"]').textContent, /one/, 'the rows are replaced')
  assert.doesNotMatch(app.$('[data-slot="k"]').textContent, /val/, 'the pairs are replaced')
  assert.ok(app.$('[data-slot="s"] ext-shape') === null, 'a stats card keeps its cells')
  assert.match(app.$('[data-slot="s"]').textContent, /9/)
})

test('a tag that never gets defined keeps the built-in UI and warns once after the wait', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('a', 'value', { element: 'ext-never' }), widgetSlot('b', 'value', { element: 'ext-never' })])
  const warnings = await m32Console('warn', async () => {
    const app = await mount('/', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: { data: widgetItem(path.slice(9, 10), valueCard(7)) } }), {
      bootstrap: m32Boot(['ext-never']),
      before: (window) => { window.__backroomUndefinedWarnMs = 100 },
    })
    await sleep(300)
    assert.match(app.$('[data-slot="a"]').textContent, /7/)
  })
  const ours = warnings.filter(([text]) => String(text).includes('ext-never'))
  assert.equal(ours.length, 1, 'one warning for the tag')
  assert.equal(ours[0][0], "backroom: element `ext-never` isn't defined; showing the built-in UI")
})

test('a form field and an action input whose tag never gets defined warn once too', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { element: 'ext-never-field' })]
  const formWarnings = await m32Console('warn', async () => {
    const app = await mount('/resources/articles/new', manifest({ fields }), undefined, { bootstrap: m32Boot(['ext-never-field']), before: (window) => { window.__backroomUndefinedWarnMs = 100 } })
    await sleep(300)
    assert.ok(app.fieldInput('title'), 'the built-in input stays')
  })
  assert.deepEqual(formWarnings.filter(([text]) => String(text).includes('ext-never')).map(([text]) => text), ["backroom: element `ext-never-field` isn't defined; showing the built-in UI"])

  const action = m29Import()
  action.input_schema.properties.file['x-admin'].element = 'ext-never-input'
  const inputWarnings = await m32Console('warn', async () => {
    const app = await mount('/resources/articles', withAction(m10Manifest(), action), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }), { bootstrap: m32Boot(['ext-never-input']), before: (window) => { window.__backroomUndefinedWarnMs = 100 } })
    await m29OpenImport(app)
    await sleep(300)
  })
  assert.deepEqual(inputWarnings.filter(([text]) => String(text).includes('ext-never')).map(([text]) => text), ["backroom: element `ext-never-input` isn't defined; showing the built-in UI"])
})

/** Articles with a `title` field on element `ext-x`, and a dashboard widget on element `ext-y`; neither is defined. */
function m32WarnApp() {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { element: 'ext-x' })]
  const schema = withDashboard(manifest({ fields }), [widgetSlot('w', 'value', { element: 'ext-y' })])
  return mount('/resources/articles/new', schema, (method, path) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(7)) } } : incidental(method, path)), {
    bootstrap: m32Boot(['ext-x', 'ext-y']),
    before: (window) => { window.__backroomUndefinedWarnMs = 300 },
    settle: 0,
  })
}
const m32Warned = (warnings, tag) => warnings.filter(([text]) => String(text).includes(`\`${tag}\``)).length

test('a tag whose seams all left before the wait never warns, though another tag\'s seam is mounted', async () => {
  const warnings = await m32Console('warn', async () => {
    const app = await m32WarnApp()
    await m32Until(() => app.fieldInput('title'))
    await sleep(100)
    popTo(app, '/')
    await m32Until(() => app.$('[data-slot="w"]'))
    await sleep(500)
  })
  assert.equal(m32Warned(warnings, 'ext-x'), 0, 'its form left after 100 ms')
  assert.equal(m32Warned(warnings, 'ext-y'), 1, 'the dashboard\'s own tag')
})

test('a tag whose seam came back warns after the wait, counted from its return', async () => {
  const so = []
  const warnings = await m32Console('warn', async () => {
    const record = console.warn
    console.warn = (...args) => { so.push(args); record(...args) }
    const app = await m32WarnApp()
    await m32Until(() => app.fieldInput('title'))
    await sleep(100)
    popTo(app, '/resources/articles')
    await sleep(400)
    popTo(app, '/resources/articles/new')
    await m32Until(() => app.fieldInput('title'))
    await sleep(150)
    assert.equal(m32Warned(so, 'ext-x'), 0, 'not before the wait from its return')
    await sleep(350)
  })
  assert.equal(m32Warned(warnings, 'ext-x'), 1, 'once, after the wait')
})

test('a form field hidden by visible_when or on an inactive tab is no seam for the undefined-tag warning', async () => {
  const schema = tabbed()
  const fields = schema.resources[0].fields
  const gift = fields.find((one) => one['x-admin'].name === 'gift_message')
  gift['x-admin'].element = 'ext-hid'
  fields.push(field('note', { type: ['string', 'null'] }, { tab: 'more', element: 'ext-tab' }))
  const so = []
  const warnings = await m32Console('warn', async () => {
    const recorder = console.warn
    console.warn = (...args) => { so.push(args); recorder(...args) }
    const app = await mount('/resources/articles/new', schema, undefined, { bootstrap: m32Boot(['ext-hid', 'ext-tab']), before: (window) => { window.__backroomUndefinedWarnMs = 200 } })
    await sleep(450)
    assert.equal(m32Warned(so, 'ext-hid') + m32Warned(so, 'ext-tab'), 0, 'nothing of either is on screen')
    await app.click(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('More')))
    await sleep(450)
  })
  assert.equal(m32Warned(warnings, 'ext-tab'), 1, 'its tab shown: it warns after the wait')
  assert.equal(m32Warned(warnings, 'ext-hid'), 0, 'still hidden')
})

test('a form whose shown tags change keeps a tag\'s wait running', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { element: 'ext-stay' }),
    field('gift', { type: 'boolean' }),
    field('gift_message', { type: ['string', 'null'] }, { element: 'ext-more', visible_when: { op: 'eq', col: 'gift', val: true } }),
  ]
  const so = []
  await m32Console('warn', async () => {
    const recorder = console.warn
    console.warn = (...args) => { so.push(args); recorder(...args) }
    const app = await mount('/resources/articles/new', manifest({ fields }), undefined, { bootstrap: m32Boot(['ext-stay', 'ext-more']), before: (window) => { window.__backroomUndefinedWarnMs = 600 }, settle: 0 })
    await m32Until(() => app.fieldInput('title'))
    const shown = Date.now()
    await sleep(200)
    // The shown tags change (`ext-more` appears); `ext-stay` was shown all along.
    await app.click(app.fieldInput('gift'))
    await m32Until(() => app.fieldInput('gift_message'))
    const changed = Date.now()
    assert.ok(changed - shown < 500, 'the change came well inside the wait')
    await sleep(shown + 700 - Date.now())
    assert.equal(m32Warned(so, 'ext-stay'), 1, 'warned 600 ms after it first showed, not after the change')
    assert.equal(m32Warned(so, 'ext-more'), changed + 600 > Date.now() ? 0 : 1, 'its own wait started at the change')
    await sleep(changed + 700 - Date.now())
  })
  assert.equal(m32Warned(so, 'ext-stay'), 1, 'once')
  assert.equal(m32Warned(so, 'ext-more'), 1)
})

test('a setter that throws on a later update falls back in every mount, logged once', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('a', 'value', { element: 'ext-later', cache_secs: 60 }), widgetSlot('b', 'value', { element: 'ext-later' })])
  let value = 11
  let app
  const errors = await m32Console('error', async () => {
    app = await mount('/', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: { data: widgetItem(path.slice(9, 10), valueCard(path.includes('/a') ? value : 22)) } }), {
      bootstrap: m32Boot(['ext-later']),
      before: (window) => m32Define(window, 'ext-later', M32_WIDGET_PROPS, { set(el, name) { if (name === 'data' && el.sets.includes('data')) throw new Error('later') } }),
    })
    await m32Until(() => app.$$('ext-later').length === 2)
    value = 12
    app.$('[data-slot="a"] [data-refresh]').click()
    await m32Until(() => app.$$('ext-later').length === 0)
    await sleep(50)
  })
  assert.equal(app.$$('ext-later').length, 0, 'every mount fell back')
  assert.match(app.$('[data-slot="a"]').textContent, /12/, 'the built-in body, with the new data')
  assert.match(app.$('[data-slot="b"]').textContent, /22/)
  const ours = errors.filter(([text]) => String(text).includes('ext-later'))
  assert.equal(ours.length, 1, 'logged once')
  assert.equal(ours[0][1]?.message, 'later')
})

for (const [where, hooks] of [
  ['constructor', { construct() { throw new Error('boom') } }],
  ['connectedCallback', { connect() { throw new Error('boom') } }],
  ['property setter', { set(_, name) { if (name === 'data') throw new Error('boom') } }],
]) {
  test(`an element whose ${where} throws falls back there and in every later mount, logged once`, async () => {
    const schema = withDashboard(m10Manifest(), [widgetSlot('a', 'value', { element: 'ext-throws' }), widgetSlot('b', 'value', { element: 'ext-throws' })])
    let app
    const errors = await m32Console('error', async () => {
      app = await mount('/', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: { data: widgetItem(path.slice(9, 10), valueCard(path.includes('/a') ? 11 : 22)) } }), { bootstrap: m32Boot(['ext-throws']) })
      m32Define(app.dom.window, 'ext-throws', M32_WIDGET_PROPS, hooks)
      await sleep(200)
    })
    assert.match(app.$('[data-slot="a"]').textContent, /11/, 'the built-in body')
    assert.match(app.$('[data-slot="b"]').textContent, /22/, 'every mount falls back')
    assert.equal(app.$$('ext-throws').length, 0, 'no element stays')
    const ours = errors.filter(([text]) => String(text).includes('ext-throws'))
    assert.equal(ours.length, 1, `logged once: ${errors.map(([text]) => text)}`)
    assert.equal(ours[0][1]?.message, 'boom', 'with the error')
  })
}

/** A dashboard with one value widget whose element is defined at mount: `{ app, el, host }`. */
async function m32HostApp(api = () => undefined, { bootstrap = {}, before, path = '/' } = {}) {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-host' })])
  const app = await mount(path, schema, (method, asked, body) => {
    if (asked.startsWith('/widgets/w')) return { body: { data: widgetItem('w', valueCard(1)) } }
    return api(method, asked, body) ?? (asked.startsWith('/audit') ? { body: auditPage([]) } : incidental(method, asked))
  }, { bootstrap: { ...m32Boot(['ext-host']), ...bootstrap }, before: (window) => { m32Define(window, 'ext-host', M32_WIDGET_PROPS); before?.(window) } })
  await m32Until(() => app.$('ext-host'))
  const el = app.$('ext-host')
  return { app, el, host: el.values.host }
}

/** A mounted app whose manifest has no element seam; `__backroomExtensions` (the page's hooks) with tag `tag` declared. */
async function m32Hooks(tag) {
  const app = await mount('/resources/articles/new', manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] }), undefined, { bootstrap: m32Boot([tag]) })
  return { app, ext: app.dom.window.__backroomExtensions }
}

test('extendHost refuses a core name, a name twice, and a call after the first host', async () => {
  const { app, ext } = await m32Hooks('ext-hook')
  assert.throws(() => ext.extendHost('api', () => 1), /core host member/)
  assert.throws(() => ext.extendHost('runAction', () => 1), /core host member/)
  ext.extendHost('geo', (scope) => `geo:${scope.tag}`)
  assert.throws(() => ext.extendHost('geo', () => 2), /added twice/)
  m32Define(app.dom.window, 'ext-hook', ['host'])
  const box = app.dom.window.document.createElement('div')
  app.dom.window.document.body.append(box)
  const mounted = ext.render(box, { tag: 'ext-hook', props: {}, context: {}, fallback: null })
  await m32Until(() => box.querySelector('ext-hook'))
  assert.equal(box.querySelector('ext-hook').values.host.geo, 'geo:ext-hook', 'built per host')
  assert.throws(() => ext.extendHost('late', () => 3), /after the first host/)
  mounted.unmount()
})

test('onIdentityReset listeners read the new identity, run past a throwing one, and unsubscribe', async () => {
  const { app, ext } = await m32Hooks('ext-hook')
  const cache = app.dom.window.__backroomCache
  const before = cache.cacheIdentity()
  const seen = []
  ext.onIdentityReset(() => seen.push(['first', cache.cacheIdentity()]))
  ext.onIdentityReset(() => { throw new Error('listener') })
  ext.onIdentityReset(() => seen.push(['third']))
  const off = ext.onIdentityReset(() => seen.push(['gone']))
  off()
  let thrown = null
  const errors = await m32Console('error', async () => {
    try {
      cache.setRevision('"other"')
    } catch (error) {
      thrown = error.message
    }
    await sleep(20)
  })
  assert.equal(thrown, null, 'a throwing listener never reaches the caller')
  assert.deepEqual(seen.map(([name]) => name), ['first', 'third'], 'in order, past the throwing one, not the unsubscribed one')
  assert.notEqual(seen[0][1], before, 'the identity is already new')
  assert.equal(errors.filter(([error]) => error?.message === 'listener').length, 1, 'the throw is logged')
})

test('onElement gets the element and then null, also when it breaks; fallback null shows nothing', async () => {
  const { app, ext } = await m32Hooks('ext-hook')
  const box = app.dom.window.document.createElement('div')
  app.dom.window.document.body.append(box)
  const calls = []
  const props = (data) => ({ tag: 'ext-hook', props: { data }, context: {}, fallback: null, onElement: (el) => calls.push(el) })
  const mounted = ext.render(box, props(1))
  assert.equal(box.childNodes.length, 0, 'fallback null: nothing while undefined')
  m32Define(app.dom.window, 'ext-hook', ['data', 'host'], { set(_, name, value) { if (name === 'data' && value === 3) throw new Error('later') } })
  await m32Until(() => box.querySelector('ext-hook'))
  const el = box.querySelector('ext-hook')
  assert.equal(calls.length, 1)
  assert.ok(calls[0] === el, 'the element, once connected')
  mounted.unmount()
  assert.equal(calls.length, 2)
  assert.ok(calls[1] === null, 'null before it is removed')

  const again = ext.render(box, props(2))
  await m32Until(() => box.querySelector('ext-hook'))
  const second = box.querySelector('ext-hook')
  const errors = await m32Console('error', async () => {
    again.update(props(3))
    await sleep(20)
  })
  assert.equal(errors.length, 1, 'the break is logged')
  assert.equal(calls.length, 4)
  assert.ok(calls[2] === second, 'connected again')
  assert.ok(calls.at(-1) === null, 'null when it breaks')
  assert.ok(box.querySelector('ext-hook') === null)
  assert.equal(box.childNodes.length, 0, 'fallback null after the break')
  again.unmount()
})

test('an extension element whose fields hide the DOM methods (remove, removeEventListener, setAttribute, focus) mounts, refocuses and unmounts cleanly', async () => {
  const { app, ext } = await m32Hooks('ext-shadowed')
  const window = app.dom.window
  m32Define(window, 'ext-shadowed', ['data', 'host'], {
    construct(el) {
      // The demo image field's `this.remove = button`, and its siblings: data, not functions.
      el.remove = {}
      el.focus = 'not a method'
      el.removeEventListener = null
      el.setAttribute = 7
    },
  })
  const box = window.document.createElement('div')
  window.document.body.append(box)
  const seen = []
  const errors = await m32Console('error', async () => {
    const mounted = ext.render(box, { tag: 'ext-shadowed', props: { data: 1 }, context: {}, fallback: null, events: { ping: () => seen.push('ping') }, refocus: () => true })
    await m32Until(() => box.querySelector('ext-shadowed'))
    const el = box.querySelector('ext-shadowed')
    assert.ok(el !== null, 'mounted, not marked broken')
    assert.ok(el.hasAttribute('data-backroom-element'), 'marked through the prototype')
    el.dispatchEvent(new window.Event('ping'))
    assert.deepEqual(seen, ['ping'], 'its listener is attached')
    mounted.unmount()
    assert.ok(box.querySelector('ext-shadowed') === null, 'removed on unmount')
    el.dispatchEvent(new window.Event('ping'))
    assert.deepEqual(seen, ['ping'], 'its listener is detached')
  })
  // Strings only: a failing assertion over logged objects that hold DOM nodes inspects the whole window.
  assert.equal(errors.map((args) => args.map(String).join(' ')).join('\n'), '', 'nothing thrown or logged')
})

/**
 * The demo's own modules on the kit, in one window the shard keeps (a module defines its tags once
 * per process, so every demo test shares the window that loaded them), with the kit's harness.
 */
let demo = null
async function demoWindow() {
  demo ??= (async () => {
    const testing = await import(testUrl('../test-dist/kit/v1/testing.js').href)
    const { window } = testing.setupDom(JSDOM, { url: 'http://localhost/admin/' })
    await import(testUrl('../../examples/demo-app/extensions/demo/demo.js').href)
    await import(testUrl('../../examples/demo-app/extensions/guide/guide.js').href)
    return { window, ...testing }
  })()
  const loaded = await demo
  // An app mounted since has installed its own window's globals: the demo's elements use these.
  for (const name of ['window', 'document', 'navigator', 'HTMLElement', 'Element', 'customElements', 'CustomEvent', 'Event', 'Node', 'ShadowRoot', 'MutationObserver', 'getComputedStyle', 'AbortController', 'AbortSignal', 'CSSStyleSheet', 'requestAnimationFrame', 'cancelAnimationFrame', 'sessionStorage', 'localStorage', 'innerWidth', 'innerHeight']) {
    Object.defineProperty(globalThis, name, { value: name === 'window' ? loaded.window : loaded.window[name], configurable: true, writable: true })
  }
  return loaded
}

/** Every tag the demo's two extensions define. */
const DEMO_TAGS = { field: ['demo-stock', 'demo-swatch', 'demo-image', 'demo-reason'], widget: ['demo-status-strip'], page: ['demo-workbench'], shell: ['guide-tour', 'guide-inbox'], none: ['guide-launcher'] }

test('the demo\'s modules import the kit URL, and none imports the old util.js or shell.js', () => {
  const root = testUrl('../../examples/demo-app/extensions/')
  // `catalog/` holds a bundler's output, not source: its one check is that the kit is its only import.
  const files = readdirSync(root, { recursive: true }).filter((name) => String(name).endsWith('.js') && !String(name).startsWith('catalog/'))
  const bundle = readFileSync(new URL('catalog/product-sheet.js', root), 'utf8')
  assert.deepEqual([...new Set(bundle.match(/\bfrom\s*["'][^"']+["']|\bimport\s*["'][^"']+["']|\bimport\s*\(/g))], ['from"/vendor/backroom/kit/v1/kit.js"'], 'the kit URL is the bundle\'s only import')
  assert.deepEqual(files.filter((name) => /(^|\/)(util|shell)\.js$/.test(String(name))), [], 'deleted')
  for (const name of files) {
    const source = readFileSync(new URL(String(name), root), 'utf8')
    assert.doesNotMatch(source, /from '\.\/(util|shell)\.js'/, `${name} imports the old helpers`)
    assert.doesNotMatch(source, /customElements\.define\(|extends HTMLElement/, `${name} defines through the kit`)
    if (/defineElement\(/.test(source)) assert.match(source, /from '\/vendor\/backroom\/kit\/v1\/kit\.js'/, `${name} imports the kit's URL`)
  }
})

test('the demo\'s extensions type-check against the kit\'s and their resources\' declarations', () => {
  const config = testUrl('../test-dist/demo-jsconfig.json')
  writeFileSync(config, JSON.stringify({
    extends: '../../examples/demo-app/extensions/jsconfig.json',
    compilerOptions: { paths: { '/vendor/backroom/kit/v1/kit.js': ['./kit/v1/kit.d.ts'] } },
    include: ['../../examples/demo-app/extensions/*/**/*.js'],
  }))
  const tsc = spawnSync(process.execPath, [testUrl('../node_modules/typescript/bin/tsc').pathname, '-p', config.pathname, '--skipLibCheck', 'false', '--listFiles'], { encoding: 'utf8' })
  assert.equal(tsc.status, 0, tsc.stdout + tsc.stderr)
  const checked = tsc.stdout.split('\n').filter((line) => line.includes('/examples/demo-app/extensions/'))
  for (const name of ['products', 'articles', 'suppliers']) assert.ok(checked.some((line) => line.endsWith(`/_types/main/${name}.d.ts`)), `${name}.d.ts types a demo module`)
  assert.equal(checked.filter((line) => line.includes('/extensions/catalog/')).length, 0, 'the built bundle is not checked as source')
})

/** Each seam's representative properties for a demo element. */
const DEMO_PROPS = {
  field: { value: 3, schema: { type: 'integer' } },
  widget: { data: { kind: 'chart', chart: 'bar', categories: ['Pending'], series: [{ key: 'orders', label: 'Orders', values: [1] }] } },
  page: { page: { id: 'workbench', title: 'Workbench' }, items: {}, sections: {}, actions: [] },
  shell: { route: { path: '/', query: '', view: 'dashboard', resource: null, recordId: null, pageId: null }, actor: { id: 'user:9', name: 'Ada', kind: 'human', roles: [], impersonating: false } },
}

test('every demo element keeps its parts off the element: no own field hides an HTMLElement member', async () => {
  const { window, mount, fakeHost } = await demoWindow()
  for (const [seam, tags] of Object.entries(DEMO_TAGS)) {
    for (const tag of tags) {
      const mounted = await mount(tag, { seam: seam === 'none' ? undefined : seam, host: fakeHost({ upload: async () => ({ upload: 'u1' }) }), props: DEMO_PROPS[seam] ?? {}, context: { field: tag } })
      const own = Object.keys(mounted.el).filter((name) => name in window.HTMLElement.prototype)
      assert.deepEqual(own, [], `${tag} hides ${own.join(', ')}`)
      assert.equal(typeof mounted.el.remove, 'function', `${tag}.remove is the DOM's`)
      mounted.unmount()
      assert.equal(mounted.el.isConnected, false)
    }
  }
})

test('the demo\'s display elements: a compact or labelled shipment line, a refund in red, a grouped tracking number; nothing focusable', async () => {
  const { window, mountDisplay } = await demoWindow()
  const value = { stage: 'shipped', placed_on: '2026-12-01', tracking: 'TRK-A1001' }
  const cell = await mountDisplay('demo-shipment', { props: { value }, context: { placement: 'index' } })
  const line = cell.el.shadowRoot.querySelector('.ship-line')
  assert.equal(line.getAttribute('role'), 'img')
  assert.equal(line.getAttribute('aria-label'), 'Shipment: Shipped')
  assert.deepEqual([...line.querySelectorAll('.ship-step')].map((step) => step.dataset.reached), ['true', 'true', 'true'])
  assert.equal(cell.el.shadowRoot.querySelector('.ship-detail').hidden, true, 'compact in a list cell')
  assert.equal(line.textContent, '', 'no step labels in a cell')
  const own = Object.keys(cell.el).filter((name) => name in window.HTMLElement.prototype)
  assert.deepEqual(own, [], `demo-shipment hides ${own.join(', ')}`)
  cell.unmount()

  const detail = await mountDisplay('demo-shipment', { props: { value: { ...value, stage: 'refunded' } }, context: { placement: 'detail', locale: 'ru' } })
  const full = detail.el.shadowRoot
  assert.equal(full.querySelector('.ship-line').dataset.refunded, 'true')
  assert.equal(full.querySelector('.ship-line').getAttribute('aria-label'), 'Доставка: Возвращён', 'labelled in the context\'s locale')
  assert.match(full.querySelector('.ship-line').textContent, /Оформлен/)
  assert.equal(full.querySelector('.ship-detail').textContent, 'Трек-номер TRK-A1001')
  assert.equal(full.querySelectorAll('a, button, input, [tabindex]').length, 0, 'nothing focusable')
  await detail.set({ value: null })
  assert.equal(full.querySelector('.ship-line').getAttribute('aria-label'), 'Доставка: —')
  await detail.set({ schema: { type: ['object', 'null'], 'x-admin': { hints: { empty_label: 'не оформлен' } } } })
  assert.equal(full.querySelector('.ship-line').getAttribute('aria-label'), 'Доставка: не оформлен', 'the field\'s word for nothing')
  detail.unmount()

  const tracking = await mountDisplay('demo-tracking', { props: { value: 'TRK-A10012345' } })
  assert.equal(tracking.el.shadowRoot.querySelector('.track-number').textContent, 'TRK-A100 1234 5')
  assert.equal(tracking.el.shadowRoot.querySelector('.track-carrier').textContent, 'Demo Post')
  await tracking.set({ value: 'XY1234' })
  assert.equal(tracking.el.shadowRoot.querySelector('.track-carrier').hidden, true, 'an unknown carrier has no tag')
  assert.ok(!tracking.el.shadowRoot.querySelector('.track-number').hasAttribute('data-empty'))
  await tracking.set({ value: null })
  assert.equal(tracking.el.shadowRoot.querySelector('.track-number').textContent, '—')
  // Empty, it reads as the page's other empty values: muted, in the text font, not the number's mono.
  assert.ok(tracking.el.shadowRoot.querySelector('.track-number').hasAttribute('data-empty'))
  assert.match(readFileSync(testUrl('../../examples/demo-app/extensions/demo/tracking.js'), 'utf8'), /\.track-number\[data-empty\] \{ font-family: inherit; color: var\(--muted-foreground\); opacity: 0\.6; \}/)
  await tracking.set({ schema: { type: ['string', 'null'], 'x-admin': { hints: { empty_label: 'Not shipped' } } } })
  assert.equal(tracking.el.shadowRoot.querySelector('.track-number').textContent, 'Not shipped')
  tracking.unmount()
})

test('the demo\'s display elements keep their styles to themselves: no class they use is styled by the stylesheet every demo element shares', () => {
  const demo = (name) => readFileSync(testUrl(`../../examples/demo-app/extensions/demo/${name}`), 'utf8')
  const shared = new Set([...demo('demo.css').matchAll(/\.([a-zA-Z][\w-]*)/g)].map((match) => match[1]))
  for (const name of ['shipment.js', 'tracking.js']) {
    const source = demo(name)
    const used = [...source.matchAll(/class: '([^']+)'/g)].flatMap((match) => match[1].split(/\s+/))
    assert.ok(used.length > 2, `${name} names its classes`)
    assert.deepEqual(used.filter((name) => shared.has(name)), [], `${name} shares no class with demo.css`)
    assert.match(source, /styles: STYLES/, `${name} brings its own styles`)
  }
})

test('the demo stock stepper steps and sends its value; the image field uploads through host.upload', async () => {
  const { mount, fakeHost, settle } = await demoWindow()
  const stock = await mount('demo-stock', { seam: 'field', props: { value: 4, schema: { type: 'integer' } }, context: { field: 'stock' } })
  const [less, more] = [...stock.el.shadowRoot.querySelectorAll('button')]
  more.click()
  less.click()
  assert.deepEqual(stock.events('backroom-change').map((event) => event.detail.value), [5, 3])
  assert.match(stock.el.shadowRoot.textContent, /4 of 500/)
  const num = stock.el.shadowRoot.querySelector('input[type=number]')
  assert.equal(num.step, '1', 'step=1 enforces whole numbers')
  num.value = '3.5'
  num.dispatchEvent(new Event('input'))
  assert.equal(num.getAttribute('aria-invalid'), 'true', 'fractional input marks invalid')
  assert.equal(stock.events('backroom-change').length, 2, 'fractional input does not emit a silent truncated integer')
  stock.unmount()

  const host = fakeHost({ upload: async (file) => ({ upload: 'upl_1', name: file.name }) })
  const image = await mount('demo-image', { seam: 'field', host, props: { value: null } })
  const input = image.el.shadowRoot.querySelector('input[type=file]')
  const file = new File(['x'], 'mug.png', { type: 'image/png' })
  Object.defineProperty(input, 'files', { value: [file], configurable: true })
  input.dispatchEvent(new Event('change'))
  await settle()
  assert.deepEqual(image.events('backroom-change').map((event) => event.detail.value), [{ upload: 'upl_1' }])
  // Without `upload` (the record page's host), it only shows the value.
  const shown = await mount('demo-image', { seam: 'field', props: { value: { name: 'mug.png' }, readOnly: true } })
  assert.ok(shown.el.shadowRoot.querySelector('button').hidden, 'no choose button')
  image.unmount()
  shown.unmount()
})

test('the demo workbench shows its strip from the order-status-strip feed and never prints null', async () => {
  const { mount, fakeHost, settle } = await demoWindow()
  const host = fakeHost({ api: (path) => (path.startsWith('/resources/orders/count') ? { total: 3 } : { data: [] }) })
  const mounted = await mount('demo-workbench', {
    seam: 'page',
    host,
    context: { pageId: 'workbench' },
    props: {
      page: { id: 'workbench' },
      tabs: { activeId: null, items: [], select() {} },
      filters: { values: {}, set() {}, reset() {} },
      items: { 'order-status-strip': { item: { id: 'order-status-strip' }, data: { kind: 'chart', categories: ['Pending', 'Paid', 'Shipped', 'Refunded'], series: [{ key: 'orders', label: 'Orders', values: [2, 3, 0, 1] }] }, loading: false, stale: false, error: null, revoked: false } },
      sections: { shop: { data: { shop_name: 'Mugs', currency: 'USD', maintenance: false }, notice: null, editable: true, saving: false, revoked: false, save: async () => null } },
      actions: [],
    },
  })
  await settle()
  const el = mounted.el
  const strip = el.shadowRoot.querySelector('demo-status-strip')
  assert.equal(strip.shadowRoot.querySelectorAll('.segment').length, 4, 'the strip has its segments')
  assert.match(strip.shadowRoot.querySelector('.strip').getAttribute('aria-label'), /Pending: 2/, 'and its counts')
  assert.match(el.shadowRoot.textContent, /Mugs/)
  assert.match(el.shadowRoot.textContent, /Pending: 3/, 'the count, through host.api and the kit\'s paths')
  assert.deepEqual(host.calls.map((call) => call.path), ['/resources/orders/count?filter[status][eq]=pending'])
  assert.doesNotMatch(el.shadowRoot.textContent, /null/, 'no notice prints nothing')
  strip.shadowRoot.querySelector('button[data-status=paid]').click()
  assert.deepEqual(host.navigations, ['/resources/orders?filter[status][eq]=paid'])
  mounted.unmount()
})

test('host.api refuses paths off apiBase, odd methods and the session routes, without a request', async () => {
  const { app, host } = await m32HostApp()
  const before = app.calls.length
  for (const [path, init] of [
    ['//evil.example/x'], ['https://x'], ['resources'], ['/../schema'], ['/%2e%2e/x'], ['\\\\x'], ['/resources/../tokens'],
    ['/x', { method: 'TRACE' }],
    ['/impersonation', { method: 'POST' }], ['/impersonation', { method: 'DELETE' }], ['/oauth/authorize', { method: 'POST' }],
    ['/tokens', { method: 'POST' }], ['/tokens/1', { method: 'DELETE' }], ['/locale', { method: 'POST' }], ['/tokens/'], ['/%74okens'],
    // `URL` drops controls and keeps empty segments a proxy may merge.
    ['/a/..//tokens'], ['/\t/impersonation'], ['/a/..//locale'], ['/oauth//authorize'], ['/%2F%2Ftokens'], ['/x\n'],
    ['/Tokens'], ['/tokens%2F'], ['/oauth%2Fauthorize'], ['/%2E%2E/v2/tokens'], ['/impersonation/.'],
    // Encoded slashes and dot segments a decoding, normalizing proxy resolves.
    ['/x%2F..%2Ftokens', { method: 'POST' }], ['/x%2f..%2flocale'], ['/..%2Ftokens'], ['/..%2Flocale'], ['/resources//articles'], ['/a/%2e%2e/tokens'], ['/x%5C..%5Ctokens'], ['/.%2Fimpersonation'],
    // `..` out of `apiBase`, and what a decoding proxy ends the path at.
    ['/..%2Fv2%2Ftokens', { method: 'POST' }], ['/..%2Fv2/locale', { method: 'POST' }], ['/..%2F..%2F..%2Flogin'], ['/..%2F..'],
    ['/tokens%3Fx'], ['/tokens%23x'], ['/tokens%00'], ['/tokens;x'], ['/x/..;/tokens'], ['/x%3F/..%2F..%2F..%2Flogin'],
  ]) assert.equal(await m32Refusal(host.api(path, init)), 'HostError:invalid_path', `${path} ${init?.method ?? 'GET'}`)
  assert.equal(app.calls.length, before, 'nothing was fetched')
  // Ordinary ids: an encoded URL (`%2F%2F`), a query with `//`, an encoded `%`, a `;`.
  for (const path of [`/resources/links/records/${encodeURIComponent('https://x')}`, '/resources/a/records/b?c=//d', '/resources/x%25', '/resources/a;b']) {
    assert.equal(await m32Refusal(host.api(path)), 'resolved', path)
    assert.ok(app.calls.some((call) => call.path === path), `${path} was fetched as is`)
  }
})

test('host.api never follows a redirect, and a GET 403 is the element\'s: no denial, no cache change', async () => {
  const { app, host } = await m32HostApp((method, path) => (path.startsWith('/resources/articles/records/9') ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : undefined))
  const cache = app.dom.window.__backroomCache
  const identity = cache.cacheIdentity()
  const kept = cache.dump()
  assert.match(kept, /"value"/, 'the widget\'s data is cached')
  const widgetReads = () => app.calls.filter((call) => call.path.startsWith('/widgets/w')).length
  const reads = widgetReads()
  const response = await host.api('/resources/articles/records/9?with=x')
  assert.equal(response.status, 403, 'the Response is returned')
  assert.deepEqual(await response.json(), { error: { code: 'forbidden', message: 'No.' } }, 'its body unread')
  const sent = app.signals.find((call) => call.path === '/resources/articles/records/9?with=x')
  assert.equal(sent.redirect, 'error', 'a redirect rejects')
  await sleep(150)
  assert.equal(widgetReads(), reads, 'no mounted read restarts')
  assert.equal(cache.cacheIdentity(), identity)
  // The identity doesn't change on a denial; the cached data would.
  assert.equal(cache.dump(), kept, 'the cache kept its data')
  assert.ok(app.$('ext-host')?.isConnected, 'the element stays')
  const headers = app.headers.find((call) => call.path === '/resources/articles/records/9?with=x').headers
  assert.equal(headers.Accept, 'application/json')
})

test('host.api keeps the identity and CSRF headers, takes the caller\'s Accept, and runs the write path on a 2xx write', async () => {
  const { app, host } = await m32HostApp((method, path) => (method === 'PATCH' && path === '/resources/articles/records/1' ? { body: { data: { id: 1 }, version: 'v1', links: {} } } : undefined), {
    bootstrap: { identity: 'id-1' },
    before: (window) => { window.document.cookie = 'XSRF-TOKEN=tok' },
  })
  let written = 0
  app.dom.window.addEventListener('backroom:written', () => written++)
  const response = await host.api('/resources/articles/records/1', { method: 'patch', body: '{"title":"x"}', headers: { 'x-backroom-identity': 'forged', 'X-XSRF-TOKEN': 'forged', accept: 'text/csv' } })
  assert.equal(response.status, 200)
  const sent = app.headers.find((call) => call.method === 'PATCH').headers
  assert.equal(sent['X-Backroom-Identity'], 'id-1')
  assert.equal(sent['X-XSRF-TOKEN'], 'tok')
  assert.equal(sent['x-backroom-identity'], undefined, 'the caller\'s copy is dropped')
  assert.equal(sent.Accept, 'text/csv')
  assert.equal(sent['Content-Type'], 'application/json')
  assert.deepEqual(app.writes().at(-1), { method: 'PATCH', path: '/resources/articles/records/1', body: { title: 'x' } })
  assert.equal(written, 1, 'WRITTEN')
})

test('host.api treats every CRUD dry run as a read: no toast, no re-check, no WRITTEN; a record named dry-run stays a write', async () => {
  const readOnly = { status: 403, body: { error: { code: 'forbidden', key: 'impersonation.read_only', params: {}, message: 'Read-only.' } } }
  const invalid = { status: 422, body: { error: { code: 'validation_failed', key: 'error.validation_failed', params: {}, message: 'Invalid.', fields: { title: ['Too short.'] } } } }
  let refuse = true
  let reply = null
  const { app, host } = await m32HostApp((method, path) => {
    if (path === '/resources/articles/records/1') return recordReply()
    if (path.endsWith('dry-run') && method !== 'GET') return reply ?? (refuse ? readOnly : { body: { status: 'dry_run', op: method === 'POST' ? 'create' : method === 'PATCH' ? 'update' : 'delete', changes: [], changes_hidden: 0, confirmation: false } })
    return undefined
  })
  const cache = app.dom.window.__backroomCache
  await cache.load(['record', 'articles', '1', ''], '/resources/articles/records/1')
  cache.mount(['record', 'articles', '1', ''], '/resources/articles/records/1')
  const recordReads = () => app.calls.filter((call) => call.path === '/resources/articles/records/1').length
  let [toasts, written] = [0, 0]
  app.dom.window.addEventListener('backroom:read-only-refused', () => toasts++)
  app.dom.window.addEventListener('backroom:written', () => written++)
  const dryRuns = [['post', '/resources/articles/dry-run'], ['patch', '/resources/articles/records/1/dry-run'], ['delete', '/resources/articles/records/1/dry-run']]
  const reads = recordReads()
  for (const [method, path] of dryRuns) assert.equal((await host.api(path, { method, body: method === 'delete' ? undefined : '{"title":"x"}' })).status, 403, path)
  refuse = false
  for (const [method, path] of dryRuns) assert.equal((await host.api(path, { method, body: method === 'delete' ? undefined : '{"title":"x"}' })).status, 200, path)
  reply = invalid
  for (const [method, path] of dryRuns) assert.equal((await host.api(path, { method, body: method === 'delete' ? undefined : '{"title":"x"}' })).status, 422, path)
  reply = null
  await sleep(150)
  assert.equal(toasts, 0, 'no read-only toast')
  assert.equal(written, 0, 'no WRITTEN')
  assert.equal(recordReads(), reads, 'no re-check of the resource')
  refuse = true
  assert.equal((await host.api('/resources/articles/records/dry-run', { method: 'patch', body: '{"title":"x"}' })).status, 403)
  await sleep(150)
  assert.equal(toasts, 1, 'an update of record dry-run is a write: its refusal is announced')
  assert.ok(recordReads() > reads, 'and re-checks the resource')
  // An identity change still follows, dry run or not.
  reply = { status: 409, body: { error: { code: 'identity_changed', message: 'Changed.' } } }
  assert.equal((await host.api('/resources/articles/dry-run', { method: 'post', body: '{}' })).status, 409)
  assert.equal(app.dom.window.__backroomReloads, 1, 'the page starts over')
})

test('a mounted host has its extended members (landmark, headerSlot); extendHost still refuses core names', async () => {
  const { app, host } = await m32HostApp()
  assert.ok('landmark' in host && typeof host.landmark === 'function', 'landmark')
  assert.ok('headerSlot' in host && typeof host.headerSlot === 'function', 'headerSlot')
  assert.ok(Object.isFrozen(host))
  for (const name of ['abi', 'api', 'runAction', 'openRecordModal', 'upload', 'adoptedStyleSheets']) assert.throws(() => app.dom.window.__backroomExtensions.extendHost(name, () => 1), /core host member/, name)
})

test('host.api answered 401 signs out; 409 identity_changed follows the identity', async () => {
  const { app, host } = await m32HostApp((method, path) => {
    if (path === '/gone') return { status: 409, body: { error: { code: 'identity_changed', message: 'Changed.' } } }
    if (path === '/out') return { status: 401, body: { error: { code: 'unauthenticated', message: 'Out.' } } }
    return undefined
  })
  assert.equal((await host.api('/gone')).status, 409)
  assert.equal(app.dom.window.__backroomReloads, 1, 'the page starts over')
  assert.equal((await host.api('/out')).status, 401)
  await sleep(50)
  assert.match(app.$('#root').textContent, /session/i, 'signed out')
})

test('host.api aborts when its element unmounts', async () => {
  const { app, host } = await m32HostApp((_, path) => (path.startsWith('/slow') ? { body: { data: {} }, delay: 5000, __unchecked: true /* an extension's own path, not a backroom route */ } : undefined))
  void host.api('/slow/3').catch(() => {})
  await sleep(20)
  go(app, 'Audit')
  await sleep(250)
  assert.equal(app.signals.find((call) => call.path === '/slow/3').signal.aborted, true)
})

test("host.api also aborts with the caller's own signal", async () => {
  const { app, host } = await m32HostApp((_, path) => (path.startsWith('/slow') ? { body: { data: {} }, delay: 5000, __unchecked: true /* an extension's own path, not a backroom route */ } : undefined))
  const controller = new AbortController()
  void host.api('/slow/4', { signal: controller.signal }).catch(() => {})
  await sleep(20)
  const sent = app.signals.find((call) => call.path === '/slow/4').signal
  assert.equal(sent.aborted, false)
  controller.abort()
  assert.equal(sent.aborted, true)
})

test('navigate stays under webPath and asks an unsaved form first; toast is text; nonce and stylesheets come from the page', async () => {
  const { app, host } = await m32HostApp(undefined, {
    before: (window) => {
      const script = window.document.createElement('script')
      script.setAttribute('nonce', 'n0nce')
      window.document.head.append(script)
    },
  })
  for (const path of ['//x', 'https://x', '/\t/x', '/../../x', 'x', '/a\\b']) assert.throws(() => host.navigate(path), (error) => error.name === 'HostError' && error.code === 'invalid_path', path)
  host.navigate('/audit?x=1#top')
  await sleep(250)
  assert.equal(app.dom.window.location.pathname + app.dom.window.location.search + app.dom.window.location.hash, '/admin/audit?x=1#top')
  assert.equal(host.nonce, 'n0nce')
  assert.deepEqual([...host.stylesheets], ['/vendor/backroom/ext/main/ext/a.css?id=h1'])
  assert.ok(Object.isFrozen(host.stylesheets))
  host.toast({ message: `  <b>bold</b>${'x'.repeat(400)}`, tone: 'positive' })
  await sleep(50)
  const toast = app.$$('[role=status]').find((node) => node.textContent.includes('<b>bold</b>'))
  assert.ok(toast, 'shown as text')
  assert.ok(toast.querySelector('b') === null, 'never as HTML')
  assert.equal(toast.querySelector('p').textContent.length, 300, 'capped')
})

/** Dispatches `backroom-change` with `value` on `el`, as an element does. */
async function m32Change(app, el, value) {
  el.dispatchEvent(new app.dom.window.CustomEvent('backroom-change', { detail: { value } }))
  await sleep(40)
}

test('a form field upgrades in place, keeps its value, and backroom-change sets it, dirties the form and drives a condition', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { required: true, element: 'ext-title' }),
    field('kind', { type: 'string', enum: ['plain', 'fancy'] }, { required: true }),
    field('subtitle', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'kind', val: 'fancy' } }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }), { bootstrap: m32Boot(['ext-title']) })
  await app.type(app.fieldInput('title'), 'typed')
  await choose(app, app.fieldInput('kind'), '0')
  m32Define(app.dom.window, 'ext-title', M32_FIELD_PROPS)
  await m32Until(() => app.$('ext-title'))
  const el = app.$('ext-title')
  assert.equal(el.atConnect.value, 'typed', 'the typed value carries over')
  assert.equal(el.atConnect.required, true)
  assert.equal(el.atConnect.readOnly, false)
  assert.equal(el.atConnect.disabled, false)
  assert.equal(el.atConnect.invalid, false)
  assert.equal(el.atConnect.labels, null)
  assert.equal(el.atConnect.schema['x-admin'].element, 'ext-title')
  assert.deepEqual(el.atConnect.context, { panel: 'main', resource: 'articles', action: null, recordId: null, field: 'title', mode: 'create', locale: 'en', theme: 'light' })
  const wrapper = el.closest('[data-field="title"]')
  assert.equal(wrapper.tagName, 'DIV', 'never a <label>')
  assert.equal(wrapper.getAttribute('role'), 'group')
  assert.equal(app.dom.window.document.getElementById(wrapper.getAttribute('aria-labelledby'))?.textContent, 'title *')
  await m32Change(app, el, 'Changed')
  assert.equal(el.values.value, 'Changed', 'the form passes its new value back')
  assert.match(app.$('form').textContent, /Unsaved changes \(2\)/, 'dirty')
  await app.submit()
  assert.deepEqual(app.writes(), [{ method: 'POST', path: '/resources/articles', body: { title: 'Changed', kind: 'plain' } }])
})

test('an element\'s backroom-change drives a visible_when dependent', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('kind', { type: 'string', enum: ['plain', 'fancy'] }, { required: true, element: 'ext-kind' }),
    field('subtitle', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'kind', val: 'fancy' } }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }), { bootstrap: m32Boot(['ext-kind']), before: (window) => m32Define(window, 'ext-kind', M32_FIELD_PROPS) })
  assert.ok(app.fieldInput('subtitle') === undefined, 'hidden')
  assert.doesNotMatch(app.$('form').textContent, /Unsaved changes/)
  await m32Change(app, app.$('ext-kind'), 'fancy')
  assert.ok(app.fieldInput('subtitle'), 'the condition follows the element\'s value')
  assert.match(app.$('form').textContent, /Unsaved changes \(1\)/, 'the change dirties the form')
})

test('readOnly under readonly_when, required under required_when, invalid after a 422', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('status', { type: 'string', enum: ['draft', 'shipped'] }),
    field('note', { type: ['string', 'null'] }, { element: 'ext-note', readonly_when: { op: 'eq', col: 'status', val: 'shipped' } }),
    field('tracking', { type: ['string', 'null'] }, { element: 'ext-note', required_when: { op: 'eq', col: 'status', val: 'shipped' } }),
  ]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method) =>
    method === 'GET'
      ? { body: { data: { id: 1, status: 'draft', note: 'n', tracking: null }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
      : { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { tracking: ['Give one.'] } } } },
  { bootstrap: m32Boot(['ext-note']), before: (window) => m32Define(window, 'ext-note', M32_FIELD_PROPS) })
  const note = () => app.$('[data-field="note"] ext-note')
  const tracking = () => app.$('[data-field="tracking"] ext-note')
  assert.equal(note().values.readOnly, false)
  assert.equal(tracking().values.required, false)
  assert.equal(note().values.context.mode, 'edit')
  assert.equal(note().values.context.recordId, '1')
  await choose(app, app.fieldInput('status'), '1')
  assert.equal(tracking().values.required, true, 'required while required_when holds on the draft')
  await m32Change(app, tracking(), 'T-1')
  await app.submit()
  await sleep(100)
  assert.equal(tracking().values.invalid, true, 'the server\'s error')
  assert.equal(note().values.invalid, false)
})

test('the record page\'s detail value is read-only; the peek sheet keeps the built-in value', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { element: 'ext-detail' })]
  const app = await mount('/resources/articles/records/5', manifest({ fields }), () => ({ body: { data: { id: 5, title: 'Hello' }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }), {
    bootstrap: m32Boot(['ext-detail']),
    before: (window) => m32Define(window, 'ext-detail', M32_FIELD_PROPS),
  })
  const el = app.$('dd ext-detail')
  assert.ok(el, 'the detail <dd> mounts the element')
  assert.equal(el.atConnect.value, 'Hello')
  assert.equal(el.atConnect.readOnly, true)
  assert.deepEqual(el.atConnect.context, { panel: 'main', resource: 'articles', action: null, recordId: '5', field: 'title', mode: 'detail', locale: 'en', theme: 'light' })
})

test('a raw-JSON field\'s typed draft moves into the value on upgrade; an unparseable one keeps the fallback', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('meta', { type: ['object', 'null'] }, { raw_json: true, element: 'ext-json' }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }), { bootstrap: m32Boot(['ext-json']) })
  await app.type(app.fieldInput('title'), 'x')
  await app.type(app.fieldInput('meta'), '{"a":')
  m32Define(app.dom.window, 'ext-json', M32_FIELD_PROPS)
  await sleep(100)
  assert.ok(app.$('ext-json') === null, 'an unparseable draft keeps the fallback')
  assert.equal(app.fieldInput('meta').value, '{"a":', 'nothing typed is lost')
  // A submit refused on the draft shows its parse error; the upgrade clears it.
  await app.submit()
  assert.ok(app.$('[data-field="meta"] .text-critical'), 'the draft\'s error')
  await app.type(app.fieldInput('meta'), '{"a":1}')
  await m32Until(() => app.$('ext-json'))
  const el = app.$('ext-json')
  assert.deepEqual(el.values.value, { a: 1 }, 'the parsed draft')
  assert.equal(el.values.invalid, false, 'the draft\'s error went with it')
  assert.ok(app.$('[data-field="meta"] span.text-critical.block') === null, 'no stale message')
  await m32Change(app, el, { b: 2 })
  await app.submit()
  assert.deepEqual(app.writes(), [{ method: 'POST', path: '/resources/articles', body: { title: 'x', meta: { b: 2 } } }], 'the element\'s value, not the draft')
})

test('an element defined while a form is mounted keeps one hook order', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('a', { type: 'string' }, { element: 'ext-hook' }), field('b', { type: 'string' })]
  const errors = await m32Console('error', async () => {
    const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }), { bootstrap: m32Boot(['ext-hook']) })
    m32Define(app.dom.window, 'ext-hook', M32_FIELD_PROPS)
    await m32Until(() => app.$('ext-hook'))
    assert.ok(app.$('ext-hook'))
    await app.type(app.fieldInput('b'), 'still')
    assert.equal(app.fieldInput('b').value, 'still')
  })
  assert.equal(errors.filter(([text]) => /hook/i.test(String(text))).length, 0, `no hook-order error: ${errors.map(([text]) => text)}`)
})

/** A standalone action whose `note` input is element `tag`, opened from the index's "More" menu. */
async function m32ActionModal(tag, { before } = {}) {
  const action = actionEntry({ name: 'note_it', label: 'Note it', side_effect: 'mutating', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: { note: { type: 'string', title: 'Note', 'x-admin': { element: tag } }, extra: { type: 'string', title: 'Extra' } } } })
  const app = await mount('/resources/articles', withAction(m10Manifest(), action), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }), { bootstrap: m32Boot([tag]), before })
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Note it'))
  await sleep(50)
  return app
}

/** An element with two inputs in an open shadow root (`shadow`), or in its light DOM. */
function m32Inputs(window, tag, shadow) {
  m32Define(window, tag, M32_FIELD_PROPS, {
    connect(el) {
      if (el.firstChild || el.shadowRoot) return
      const root = shadow ? el.attachShadow({ mode: 'open' }) : el
      for (const name of ['first', 'second']) {
        const input = window.document.createElement('input')
        input.name = name
        root.append(input)
      }
    },
  })
}

test('a fallback the person left for the page never pulls focus back into its element', async () => {
  const app = await m32ActionModal('ext-late')
  const fallback = app.fieldInput('Note')
  assert.ok(app.dom.window.document.activeElement === fallback)
  fallback.blur()
  await sleep(20)
  assert.ok(app.dom.window.document.activeElement === app.dom.window.document.body, 'focus left for the page')
  m32Inputs(app.dom.window, 'ext-late', true)
  await m32Until(() => app.$('[role=dialog] ext-late'))
  const host = app.$('[role=dialog] ext-late')
  assert.ok(host.shadowRoot.activeElement === null, 'not pulled into the element')
})

test('a 422 on an element field focuses into the element', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }), field('note', { type: ['string', 'null'] }, { element: 'ext-focus' })]
  const app = await mount('/resources/articles/new', manifest({ fields }), () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { note: ['Give one.'] } } } }), {
    bootstrap: m32Boot(['ext-focus']),
    before: (window) => m32Inputs(window, 'ext-focus', true),
  })
  await m32Until(() => app.$('ext-focus'))
  await app.type(app.fieldInput('title'), 'x')
  await app.submit()
  await sleep(100)
  const host = app.$('ext-focus')
  assert.ok(host.shadowRoot.activeElement === host.shadowRoot.querySelector('input[name=first]'), 'focus went into the element')
})

test('a field element first in a dialog gets focus through its open shadow root, or its light-DOM control', async () => {
  const shadowed = await m32ActionModal('ext-shadow', { before: (window) => m32Inputs(window, 'ext-shadow', true) })
  const host = shadowed.$('[role=dialog] ext-shadow')
  assert.ok(host, 'the element')
  assert.ok(shadowed.dom.window.document.activeElement === host, 'the document sees its host')
  assert.ok(host.shadowRoot.activeElement === host.shadowRoot.querySelector('input[name=first]'), 'its first inner control has focus')

  const light = await m32ActionModal('ext-light', { before: (window) => m32Inputs(window, 'ext-light', false) })
  assert.ok(light.dom.window.document.activeElement === light.$('[role=dialog] ext-light input[name=first]'), 'its first light-DOM control')
})

test('the Tab trap wraps only from the real first and last stops, through open shadow roots', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const { document } = app.dom.window
  const { trapTarget, tabStops } = app.dom.window.__backroomFocus
  const panel = document.createElement('div')
  const head = document.createElement('button')
  const host = document.createElement('div')
  host.setAttribute('data-backroom-element', '')
  const root = host.attachShadow({ mode: 'open' })
  const [inner1, inner2] = [document.createElement('input'), document.createElement('input')]
  root.append(inner1, inner2)
  panel.append(head, host)
  document.body.append(panel)
  const stops = tabStops(panel)
  assert.ok(stops.length === 3 && stops[0] === head && stops[1] === inner1 && stops[2] === inner2, 'the shadow controls take the host\'s place')
  assert.ok(trapTarget(panel, inner1, false) === null, 'Tab from the element\'s first control moves on')
  assert.ok(trapTarget(panel, inner2, false) === head, 'Tab from the real last stop wraps to the head')
  assert.ok(trapTarget(panel, inner2, true) === null, 'Shift+Tab from the last inner control moves back')
  assert.ok(trapTarget(panel, head, true) === inner2, 'Shift+Tab from the head wraps to the real last stop')
  assert.ok(trapTarget(panel, document.body, false) === head, 'from outside: the head')
  // A closed root: the host is one stop.
  const closed = document.createElement('div')
  closed.setAttribute('data-backroom-element', '')
  closed.attachShadow({ mode: 'closed' })
  panel.append(closed)
  assert.ok(tabStops(panel).at(-1) === closed)
  assert.ok(trapTarget(panel, closed, false) === head)
  // A disabled light control doesn't take the closed host's place.
  const off = document.createElement('button')
  off.disabled = true
  closed.append(off)
  assert.ok(tabStops(panel).at(-1) === closed, 'still one stop, the host')
})

test('a Tab that wraps to a stop that takes no focus passes on to the next stop in its direction', async () => {
  const app = await m32ActionModal('ext-unset')
  const { document, KeyboardEvent } = app.dom.window
  const { tabStops, deepActiveElement } = app.dom.window.__backroomFocus
  const dialog = app.$('[role=dialog]')
  for (const stop of tabStops(dialog)) stop.disabled = true
  // A closed root whose host takes no focus (no tabindex, no delegatesFocus): one stop that refuses it.
  const shut = () => {
    const host = document.createElement('div')
    host.setAttribute('data-backroom-element', '')
    host.attachShadow({ mode: 'closed' })
    return host
  }
  const [a, b] = ['a', 'b'].map((name) => Object.assign(document.createElement('button'), { textContent: name }))
  const tail = shut()
  dialog.append(a, b, tail)
  assert.ok(tabStops(dialog).length === 3 && tabStops(dialog)[2] === tail)
  const press = (shiftKey) => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true }))
  a.focus()
  press(true)
  assert.ok(deepActiveElement() === b, 'Shift+Tab from the head: past the tail that refuses, to the stop before it')
  // Forwards: a head that refuses passes on to the next stop.
  tail.remove()
  const head = shut()
  dialog.prepend(head)
  assert.ok(tabStops(dialog)[0] === head)
  b.focus()
  press(false)
  assert.ok(deepActiveElement() === a, 'Tab from the tail: past the head that refuses, to the stop after it')
})

test('a dialog\'s first control that takes no focus passes it to the next stop, as Tab does', async () => {
  // The action's field element: a closed root whose host takes no focus.
  const app = await m32ActionModal('ext-shut', { before: (window) => m32Define(window, 'ext-shut', M32_FIELD_PROPS, { connect(el) { if (!el.dataset.built) { el.dataset.built = '1'; el.attachShadow({ mode: 'closed' }) } } }) })
  const { deepActiveElement } = app.dom.window.__backroomFocus
  assert.ok(app.$('[role=dialog] ext-shut'), 'the element')
  assert.ok(deepActiveElement() === app.fieldInput('Extra'), 'the next control, not the panel')
})

test('a Tab wrap to a plain control whose focus() lands nowhere passes on too', async () => {
  const app = await m32ActionModal('ext-unset')
  const { document, KeyboardEvent } = app.dom.window
  const { tabStops, deepActiveElement } = app.dom.window.__backroomFocus
  const dialog = app.$('[role=dialog]')
  for (const stop of tabStops(dialog)) stop.disabled = true
  const [a, b, c] = ['a', 'b', 'c'].map((name) => Object.assign(document.createElement('button'), { textContent: name }))
  dialog.append(a, b, c)
  // As inside `display: none`: focus() does nothing.
  a.focus = () => {}
  c.focus()
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }))
  assert.ok(deepActiveElement() === b, 'past the head that took no focus')
})

test('focusInto skips a nested element whose open root holds no control, as the Tab order does', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const { document } = app.dom.window
  const { focusInto, deepActiveElement } = app.dom.window.__backroomFocus
  const host = document.createElement('div')
  const root = host.attachShadow({ mode: 'open' })
  // A focusable custom element whose own open root is empty: not a tab stop, so not the first control.
  const nested = document.createElement('x-empty')
  nested.tabIndex = 0
  nested.attachShadow({ mode: 'open' })
  const input = document.createElement('input')
  root.append(nested, input)
  document.body.append(host)
  assert.equal(focusInto(host), true)
  assert.ok(deepActiveElement() === input, 'the first real control')
})

test('a module defined while the dialog is open moves focus from the focused fallback into the element', async () => {
  const app = await m32ActionModal('ext-late')
  const fallback = app.fieldInput('Note')
  assert.ok(app.dom.window.document.activeElement === fallback, 'the fallback has focus')
  m32Inputs(app.dom.window, 'ext-late', true)
  await m32Until(() => app.$('[role=dialog] ext-late'))
  const host = app.$('[role=dialog] ext-late')
  assert.ok(host.shadowRoot.activeElement === host.shadowRoot.querySelector('input[name=first]'), 'focus moved into the element')
})

/** Request paths under `prefix`, without their query. */
const m32Reads = (app, prefix) => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith(prefix)).map((call) => call.path.split('?')[0])

test('a page element keeps the header and filter bar, replaces the body, and gets the feeds of the shared sections and the active tab', async () => {
  const app = await mount('/pages/ops', m32PageSchema(), m32PageApi(), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page')?.values.items?.late?.data && app.$('ext-page')?.values.sections?.settings?.data)
  const el = app.$('ext-page')
  assert.equal(app.$('h1').textContent, 'Operations', 'the header stays')
  assert.ok(app.button('Import feed'), 'with its actions')
  assert.ok(app.$('[data-slot=health]') === null, 'the standard body is replaced')
  assert.ok(app.$('[role=tablist]') === null)
  assert.equal(el.atConnect.page.id, 'ops')
  assert.equal('upload' in el.atConnect.host, false, 'row 23: a page host has no upload')
  assert.deepEqual(el.atConnect.context, { panel: 'main', pageId: 'ops', locale: 'en', theme: 'light' })
  assert.deepEqual(el.values.tabs.activeId, 'orders')
  assert.deepEqual(el.values.tabs.items, [{ id: 'orders', label: 'Orders' }, { id: 'links', label: 'Links' }])
  assert.deepEqual(Object.keys(el.values.items).sort(), ['health', 'late'], 'the shared board and the active tab')
  assert.equal(el.values.items.late.data.value, 3)
  assert.equal(el.values.items.late.revoked, false)
  assert.deepEqual(Object.keys(el.values.sections), ['settings'])
  const settings = el.values.sections.settings
  assert.deepEqual(settings.data, { shop_name: 'Mugs', note: '' })
  assert.equal(settings.version, 's1')
  assert.equal(settings.editable, true)
  assert.deepEqual(el.values.actions, [
    { resource: 'articles', action: 'import_feed', label: 'Import feed', side_effect: 'read_only', place: 'header', section: null },
    { resource: 'page.ops', action: 'check', label: 'Check', side_effect: 'mutating', place: 'group', section: 'tools' },
    { resource: 'page.ops', action: 'note', label: 'Note', side_effect: 'mutating', place: 'inline', section: 'quick' },
  ], 'header, group and inline entries, each once')

  // `tabs.select` changes `?tab=`, and the feeds follow.
  el.values.tabs.select('links')
  await m32Until(() => el.values.items.broken)
  assert.equal(app.dom.window.location.search, '?tab=links')
  assert.deepEqual(Object.keys(el.values.items).sort(), ['broken', 'health'])

  // `items[id].refresh` reads the item again, fresh.
  const before = m32Reads(app, '/pages/ops/items/health').length
  el.values.items.health.refresh()
  await m32Until(() => m32Reads(app, '/pages/ops/items/health').length > before)
  assert.ok(app.calls.some((call) => call.path.startsWith('/pages/ops/items/health') && call.path.includes('fresh=1')))
})

test('before the element is defined the standard body runs alone; once live, only the feeds read', async () => {
  const app = await mount('/pages/ops', m32PageSchema(), m32PageApi(), { bootstrap: m32Boot(['ext-page']) })
  assert.ok(app.$('[data-slot=health]'), 'the standard body')
  assert.deepEqual(m32Reads(app, '/pages/ops/').sort(), ['/pages/ops/items/health', '/pages/ops/items/late', '/pages/ops/sections/settings'], 'one read each')
  m32Define(app.dom.window, 'ext-page', M32_PAGE_PROPS)
  await m32Until(() => app.$('ext-page')?.values.items?.late)
  await sleep(100)
  const reads = m32Reads(app, '/pages/ops/')
  for (const path of ['/pages/ops/items/health', '/pages/ops/items/late', '/pages/ops/sections/settings']) assert.ok(reads.filter((read) => read === path).length <= 2, `${path}: ${reads}`)
  assert.ok(app.$('[data-slot=health]') === null, 'the standard body is gone')
})

test('filters.set and reset change the URL; the element\'s filters follow', async () => {
  const filter = { name: 'period', label: 'Period', kind: 'select', multiple: false, options: [{ value: 'day', label: 'Day' }, { value: 'week', label: 'Week' }], default: 'day' }
  const app = await mount('/pages/ops', m32PageSchema({ filters: [filter], tabs: undefined }), m32PageApi(), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page'))
  const el = app.$('ext-page')
  assert.deepEqual({ ...el.values.filters.values }, {}, 'a default is implicit')
  el.values.filters.set('period', 'week')
  await m32Until(() => el.values.filters.values.period === 'week')
  assert.equal(decodeURIComponent(app.dom.window.location.search), '?filter[period]=week')
  el.values.filters.reset()
  await m32Until(() => el.values.filters.values.period === undefined)
  assert.equal(app.dom.window.location.search, '', 'reset drops the URL filters')
})

test('sections[id].save sends the version and resolves the reply; a conflict reloads with a notice and resolves null; a 404 revokes', async () => {
  let reply = () => ({ body: m17Saved({ data: { shop_name: 'Cups', note: '' }, version: 's2' }) })
  let latest = m17Settings()
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), m32PageApi({ patch: () => reply(), section: () => ({ body: latest }) }), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page')?.values.sections?.settings?.data)
  const el = app.$('ext-page')
  const saved = await el.values.sections.settings.save({ shop_name: 'Cups' })
  assert.equal(saved.version, 's2', 'the reply')
  assert.deepEqual(app.writes().at(-1), { method: 'PATCH', path: '/pages/ops/sections/settings', body: { shop_name: 'Cups' } })
  assert.equal(app.preconditions.at(-1), '"s1"', 'with the version it read')
  await m32Until(() => el.values.sections.settings.version === 's2')
  assert.equal(el.values.sections.settings.data.shop_name, 'Cups')

  reply = () => ({ status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } })
  latest = m17Settings({ data: { shop_name: 'Bowls', note: '' }, version: 's3' })
  assert.equal(await el.values.sections.settings.save({ shop_name: 'Plates' }), null, 'a conflict resolves null')
  await m32Until(() => el.values.sections.settings.notice)
  assert.ok(el.values.sections.settings.notice, 'with a notice')
  assert.equal(el.values.sections.settings.version, 's3', 'reloaded')

  reply = () => ({ status: 404, body: { error: { code: 'not_found', message: 'Gone.' } } })
  assert.equal(await el.values.sections.settings.save({ shop_name: 'Mugs' }), null)
  await m32Until(() => el.values.sections.settings.revoked)
  assert.equal(el.values.sections.settings.revoked, true, 'revoked')
})

test('a page element\'s section follows a re-read, so its next save sends the version it shows', async () => {
  let latest = m17Settings()
  let delay = 0
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), m32PageApi({ patch: () => ({ body: m17Saved({ data: { shop_name: 'Cups', note: '' }, version: 's3' }), delay }), section: () => ({ body: latest }) }), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page')?.values.sections?.settings?.data)
  const el = app.$('ext-page')
  assert.equal(el.values.sections.settings.version, 's1')
  latest = m17Settings({ data: { shop_name: 'Bowls', note: '' }, version: 's2' })
  app.dom.window.__backroomCache.afterWrite('settings')
  await m32Until(() => el.values.sections.settings.version === 's2')
  assert.equal(el.values.sections.settings.data.shop_name, 'Bowls', 'the re-read data')
  const saved = await el.values.sections.settings.save({ shop_name: 'Cups' })
  assert.equal(app.preconditions.at(-1), '"s2"', 'the version it shows')
  assert.equal(saved?.version, 's3', 'resolves the reply, no conflict')

  // A re-read that lands while a save is in flight waits: the feed keeps what the save started from.
  await m32Until(() => el.values.sections.settings.version === 's3')
  delay = 600
  const saving = el.values.sections.settings.save({ shop_name: 'Jugs' })
  await m32Until(() => el.values.sections.settings.saving)
  latest = m17Settings({ data: { shop_name: 'Vases', note: '' }, version: 's4' })
  app.dom.window.__backroomCache.afterWrite('settings')
  await sleep(300)
  assert.equal(el.values.sections.settings.saving, true)
  assert.equal(el.values.sections.settings.version, 's3', 'not while saving')
  await saving
})

test('a section read that began before the save\'s reply was stored never rolls the feed back', async () => {
  // A read that began before the save is dropped by the save's own refresh (its epoch); the refresh
  // itself begins before the reply is stored, so a lagging answer (a replica, a cache) lands late.
  let latest = m17Settings()
  let lagging = false
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), m32PageApi({
    patch: () => {
      latest = m17Settings({ data: { shop_name: 'Cups', note: '' }, version: 'p1' })
      lagging = true
      return { body: { ...latest, abilities: { update: true } } }
    },
    section: () => {
      if (!lagging) return { body: latest }
      lagging = false
      return { body: m17Settings(), delay: 300 }
    },
  }), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page')?.values.sections?.settings?.data)
  const el = app.$('ext-page')
  assert.equal(el.values.sections.settings.version, 's1')
  const saved = await el.values.sections.settings.save({ shop_name: 'Cups' })
  assert.equal(saved?.version, 'p1')
  assert.equal(lagging, false, 'the save\'s refresh is in flight')
  await sleep(450)
  assert.equal(el.values.sections.settings.version, 'p1', 'the reply\'s version, after the late read landed')
  assert.equal(el.values.sections.settings.data.shop_name, 'Cups')
  await el.values.sections.settings.save({ shop_name: 'Jugs' })
  assert.equal(app.preconditions.at(-1), '"p1"', 'the next save sends the reply\'s version')
})

test('before its tag is defined, a page element mounts no feed source beside the standard body', async () => {
  // The cache's mounted readers, per key, once the standard body has its data.
  const readers = async (schema, options) => {
    const app = await mount('/pages/ops', schema, m32PageApi(), options)
    await m32Until(() => app.$('main')?.textContent.includes('Mugs'))
    await sleep(50)
    return { app, readers: app.dom.window.__backroomCache.readers() }
  }
  const plain = await readers(m32PageSchema({ tabs: undefined, element: undefined }))
  assert.ok(Object.keys(plain.readers).some((k) => k.startsWith('item')) && Object.keys(plain.readers).some((k) => k.startsWith('section')), 'the standard body reads its items and section')
  teardown()
  const waiting = await readers(m32PageSchema({ tabs: undefined }), { bootstrap: m32Boot(['ext-page']) })
  assert.deepEqual(waiting.readers, plain.readers, 'the same readers as the page without an element')
  // Defined now: the element's sources take over from the standard body.
  m32Define(waiting.app.dom.window, 'ext-page', M32_PAGE_PROPS)
  await m32Until(() => waiting.app.$('ext-page')?.values.sections?.settings?.data)
})

test('a page element connects with its feeds, and a section load that failed without a reply is a network_error', async () => {
  let offline = true
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), m32PageApi({ section: () => {
    if (offline) throw new TypeError('offline')
    return { body: m17Settings() }
  } }), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page'))
  const el = app.$('ext-page')
  assert.deepEqual(Object.keys(el.atConnect.items), ['health'], 'the items at connect')
  assert.deepEqual(Object.keys(el.atConnect.sections), ['settings'], 'the sections at connect')
  await m32Until(() => el.values.sections.settings.error)
  assert.deepEqual(el.values.sections.settings.error, { code: 'network_error', message: 'offline' })
  assert.equal(el.values.sections.settings.loading, false)
  offline = false
})

test('a page element\'s item feed shows a failed refresh as its error, with the last data', async () => {
  let failing = false
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), (method, path, body) => {
    if (failing && path.startsWith('/pages/ops/items/health')) return { status: 500, body: { error: { code: 'internal', message: 'Down.', trace_id: 't-9' } } }
    return m32PageApi()(method, path, body)
  }, { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page')?.values.items?.health?.data)
  const el = app.$('ext-page')
  assert.equal(el.values.items.health.error, null)
  failing = true
  el.values.items.health.refresh()
  await m32Until(() => el.values.items.health.error)
  assert.deepEqual(el.values.items.health.error, { message: 'Down.', trace_id: 't-9' })
  assert.ok(el.values.items.health.data, 'the last data stays')
})

test('a list widget element and a record widget element get their resource and record in `context`', async () => {
  const list = m10Manifest()
  list.resources[0].list_widgets = [listWidget('shown', 'Shown', false, { element: 'ext-tile' })]
  const app = await mount('/resources/articles', list, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/list-widgets/shown')) return { body: listWidgetItem('shown', 'Shown', 4) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }, { bootstrap: m32Boot(['ext-tile']), before: (window) => m32Define(window, 'ext-tile', M32_WIDGET_PROPS) })
  await m32Until(() => app.$('[data-slot="list:articles:shown"] ext-tile'))
  const tile = app.$('[data-slot="list:articles:shown"] ext-tile')
  assert.deepEqual(tile.atConnect.context, { panel: 'main', widgetId: 'shown', resource: 'articles', recordId: null, pageId: null, locale: 'en', theme: 'light' })
  assert.equal(tile.atConnect.data.value, 4)

  const record = m17WidgetSchema()
  record.resources[0].record_widgets[0].element = 'ext-tile'
  const other = await mount('/resources/articles/records/1', record, m17WidgetApi(() => ({ body: m17Widget() })), { bootstrap: m32Boot(['ext-tile']), before: (window) => m32Define(window, 'ext-tile', M32_WIDGET_PROPS) })
  await m32Until(() => other.$('[data-slot=sales] ext-tile'))
  const strip = other.$('[data-slot=sales] ext-tile')
  assert.deepEqual(strip.atConnect.context, { panel: 'main', widgetId: 'sales', resource: 'articles', recordId: '1', pageId: null, locale: 'en', theme: 'light' })
  assert.equal(strip.atConnect.data.value, 12)
})

test('runAction opens the action modal and resolves the outcome; a secret never reaches the extension', async () => {
  const { app, host } = await m32ModalApp((method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/publish') return { body: completed({ message: 'Published.', result: { published: 2 } }) }
    if (method === 'POST' && path === '/resources/articles/actions/rotate') return { body: completed({ message: 'Rotated.', reveal: { label: 'Key', value: 'sk_live_secret' } }) }
    return undefined
  })
  const run = m32Watch(host.runAction({ resource: 'articles', action: 'publish', ids: [1, '2'] }))
  await m32Until(() => m32Dialog(app))
  assert.match(m32Dialog(app).textContent, /Publish these articles\?/)
  assert.match(m32Dialog(app).textContent, /2 articles/)
  assert.equal(app.writes().length, 0, 'nothing runs before a click')
  await app.click(m32DialogButton(app, 'Publish'))
  await m32Until(() => run.state !== 'pending')
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/articles/actions/publish', body: { target_ids: ['1', '2'], input: {} } })
  assert.deepEqual(run.value, completed({ message: 'Published.', result: { published: 2 } }))
  await m32Until(() => !m32Dialog(app))
  assert.ok(m32Dialog(app) === null, 'a toast says the rest')

  const rotate = m32Watch(host.runAction({ resource: 'articles', action: 'rotate', ids: ['1'] }))
  await m32Until(() => m32DialogButton(app, 'Rotate key'))
  await app.click(m32DialogButton(app, 'Rotate key'))
  await m32Until(() => rotate.state !== 'pending')
  assert.equal(rotate.value.status, 'completed')
  assert.equal('reveal' in rotate.value, false, 'no reveal')
  assert.doesNotMatch(JSON.stringify(rotate.value), /sk_live_secret/)
  assert.match(m32Dialog(app).textContent, /sk_live_secret/, 'the modal shows the secret itself')
})

test('runAction refuses an unknown action, one while a modal is open, and closes on unmount, resolving null', async () => {
  const { app, host } = await m32ModalApp()
  for (const opts of [{ resource: 'articles', action: 'nope' }, { resource: 'ghosts', action: 'publish' }, { resource: 'articles' }, null]) {
    assert.equal(await m32Refusal(host.runAction(opts)), 'HostError:unavailable', JSON.stringify(opts))
  }
  assert.ok(m32Dialog(app) === null, 'nothing opened')
  const first = m32Watch(host.runAction({ resource: 'articles', action: 'publish', ids: ['1'] }))
  await m32Until(() => m32Dialog(app))
  assert.equal(await m32RefusalSoon(host.runAction({ resource: 'articles', action: 'purge', ids: ['1'] })), 'HostError:busy', 'a second while open')
  assert.equal(await m32RefusalSoon(host.openRecordModal({ mode: 'create', resource: 'comments' })), 'HostError:busy', 'the slot is shared')
  assert.equal(await m32RefusalSoon(host.openRecordModal({ mode: 'peek', resource: 'articles', id: '1' })), 'HostError:busy')
  // The calling element unmounts (its dashboard is left): the modal closes, and the call resolves null.
  popTo(app, '/resources/articles')
  await m32Until(() => first.state !== 'pending')
  assert.deepEqual(first, { state: 'resolved', value: null })
  assert.ok(m32Dialog(app) === null, 'the modal closed')
  assert.equal(app.writes().length, 0)
})

test('runAction defaults win over the action\'s prefill on the same key', async () => {
  const schema = m32ModalSchema()
  schema.resources[0].actions.push(actionEntry({
    name: 'refund', label: 'Refund', side_effect: 'mutating', target: 'records', placement: ['detail'], prefill: true,
    input_schema: { type: 'object', properties: { amount: { type: 'integer', title: 'Amount' }, reason: { type: ['string', 'null'], title: 'Reason' } }, required: ['amount'] },
  }))
  const { app, host } = await m32ModalApp((method, path) => {
    if (path === '/resources/articles/actions/refund/prefill/1') return { body: { data: { amount: 6, reason: 'late' } } }
    if (method === 'POST' && path === '/resources/articles/actions/refund') return { body: completed({ message: 'Refunded.' }) }
    return undefined
  }, { schema })
  const run = m32Watch(host.runAction({ resource: 'articles', action: 'refund', ids: ['1'], defaults: { reason: 'goodwill' } }))
  await m32Until(() => app.fieldInput('Amount'))
  assert.equal(app.fieldInput('Amount').value, '6', 'the prefill fills what the defaults leave out')
  assert.equal(app.fieldInput('Reason').value, 'goodwill', 'the defaults win on the same key')
  await app.click(m32DialogButton(app, 'Run refund'))
  await m32Until(() => run.state !== 'pending')
  assert.deepEqual(app.writes().at(-1).body, { target_ids: ['1'], input: { amount: 6, reason: 'goodwill' } })
})

test('a host-opened one-click action waits for a click; a failed request then close resolves null', async () => {
  let fail = true
  const { app, host } = await m32ModalApp((method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/import_feed') return fail ? { status: 500, body: { error: { code: 'server_error', message: 'Feed down.' } } } : { body: completed({ message: 'Imported.' }) }
    return undefined
  })
  const run = m32Watch(host.runAction({ resource: 'articles', action: 'import_feed' }))
  await m32Until(() => m32Dialog(app))
  await sleep(150)
  assert.equal(app.writes().length, 0, 'never auto-run')
  await app.click(m32DialogButton(app, 'Import feed'))
  await m32Until(() => /Feed down/.test(m32Dialog(app).textContent))
  assert.equal(run.state, 'pending', 'a failure resolves nothing')
  await app.click(m32DialogButton(app, 'Cancel'))
  await m32Until(() => run.state !== 'pending')
  assert.deepEqual(run, { state: 'resolved', value: null }, 'null, not the failure')

  fail = false
  const again = m32Watch(host.runAction({ resource: 'articles', action: 'import_feed' }))
  await m32Until(() => m32DialogButton(app, 'Import feed'))
  await app.click(m32DialogButton(app, 'Import feed'))
  await m32Until(() => again.state !== 'pending')
  assert.equal(again.value.message, 'Imported.')
})

test('a manifest reload that drops the action, and an identity reset, close the modal with null', async () => {
  let schema = m32ModalSchema()
  const { app, host } = await m32ModalApp(undefined, { schema: () => schema })
  const run = m32Watch(host.runAction({ resource: 'articles', action: 'publish', ids: ['1'] }))
  await m32Until(() => m32Dialog(app))
  schema = m32ModalSchema()
  schema.resources[0].actions = schema.resources[0].actions.filter((action) => action.name !== 'publish')
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await m32Until(() => run.state !== 'pending')
  assert.deepEqual(run, { state: 'resolved', value: null })
  assert.ok(m32Dialog(app) === null)
})

test('a run whose extension went with a denied read still says that it ran', async () => {
  const { app, host } = await m32ModalApp((method, path) => {
    if (method === 'POST') return { delay: 250, body: completed({ message: 'Published.' }) }
    if (path.includes('/records/2')) return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    return undefined
  })
  const run = m32Watch(host.runAction({ resource: 'articles', action: 'publish', ids: ['1'] }))
  await m32Until(() => m32DialogButton(app, 'Publish'))
  m32DialogButton(app, 'Publish').click()
  await m32Until(() => app.writes().length)
  await app.dom.window.__backroomCache.load(['record', 'articles', '2'], '/resources/articles/records/2').catch(() => {})
  await m32Until(() => run.state !== 'pending')
  assert.deepEqual(run, { state: 'resolved', value: null }, 'the element is gone with the page it was on')
  await m32Until(() => toastTexts(app).length)
  assert.deepEqual(toastTexts(app), ['Published.'])
})

test('a page element hears how its run ended, though another read was denied meanwhile', async () => {
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), (method, path, body) => {
    if (method === 'POST') return { delay: 250, body: completed({ message: 'Published.' }) }
    if (path.includes('/records/2')) return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    return m32PageApi()(method, path, body)
  }, { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page'))
  const run = m32Watch(app.$('ext-page').values.host.runAction({ resource: 'page.ops', action: 'check', defaults: { note: 'first' } }))
  await m32Until(() => m32Dialog(app)?.querySelector('form'))
  m32Dialog(app).querySelector('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => app.writes().length)
  await app.dom.window.__backroomCache.load(['record', 'articles', '2'], '/resources/articles/records/2').catch(() => {})
  await m32Until(() => run.state !== 'pending')
  assert.equal(run.value?.message, 'Published.')
})

test('a record created from an extension while the panel changed says so', async () => {
  const { app, host } = await m32ModalApp((method, path, body) => (method === 'POST' && path === '/resources/comments' ? { delay: 200, status: 201, body: { data: { id: 7, text: body.text, article_id: null }, version: 'v1', links: {} } } : undefined))
  const created = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments', defaults: { text: 'Hello' } }))
  await m32Until(() => dialogForm(app))
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => app.writes().length)
  app.dom.window.__backroomCache.setRevision('"other"')
  await m32Until(() => toastTexts(app).length)
  assert.match(toastTexts(app).join(), /Comment created/)
  assert.deepEqual(created, { state: 'resolved', value: null }, 'the extension hears nothing of a record read under the old rights')
})

test('an identity reset closes an extension-opened dialog with null, though its element stays mounted', async () => {
  const schema = m32PageSchema({ tabs: undefined })
  schema.resources.push(...m32ModalSchema().resources.filter((resource) => resource.slug === 'comments'))
  const app = await mount('/pages/ops', schema, m32PageApi(), { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page'))
  const el = app.$('ext-page')
  const create = m32Watch(el.values.host.openRecordModal({ mode: 'create', resource: 'comments' }))
  await m32Until(() => dialogForm(app))
  app.dom.window.__backroomCache.setRevision('"other"')
  await m32Until(() => create.state !== 'pending')
  assert.ok(el.isConnected, 'the element kept its mount')
  assert.deepEqual(create, { state: 'resolved', value: null })
  await m32Until(() => m32Dialog(app) === null)
  assert.ok(m32Dialog(app) === null)
})

test('a page element runs a page.<id> action from its page entry; the page\'s items refresh, and typed input survives a re-render', async () => {
  const app = await mount('/pages/ops', () => m32PageSchema(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/page.ops/actions/check') return { body: completed({ message: 'Checked.' }) }
    return m32PageApi()(method, path, body)
  }, { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page')?.values.items?.late)
  const el = app.$('ext-page')
  const run = m32Watch(el.values.host.runAction({ resource: 'page.ops', action: 'check', defaults: { note: 'first' } }))
  await m32Until(() => m32Dialog(app)?.querySelector('form'))
  const note = () => m32Dialog(app).querySelector('form textarea, form input')
  assert.equal(note().value, 'first', 'defaults fill the form')
  await app.type(note(), 'typed')
  // A manifest reload re-renders the modal's host with a new manifest.
  const schemas = app.calls.filter((call) => call.path === '/schema').length
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await m32Until(() => app.calls.filter((call) => call.path === '/schema').length > schemas)
  await sleep(100)
  assert.equal(note().value, 'typed', 'the reset rule: the same defaults object on every render')
  const reads = m32Reads(app, '/pages/ops/items/health').length
  m32Dialog(app).querySelector('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => run.state !== 'pending')
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/page.ops/actions/check', body: { target_ids: [], input: { note: 'typed' } } })
  assert.equal(run.value.message, 'Checked.')
  await m32Until(() => m32Reads(app, '/pages/ops/items/health').length > reads)
  assert.ok(m32Reads(app, '/pages/ops/items/health').length > reads, 'the calling page\'s items refresh')
  // The entry is the named action's, not the first one the page lists for its resource.
  await m32Until(() => !m32Dialog(app))
  void el.values.host.runAction({ resource: 'page.ops', action: 'note' }).catch(() => {})
  await m32Until(() => m32Dialog(app))
  assert.equal(m32Dialog(app).querySelector('h2').textContent, 'Note')
})

test('openRecordModal create overlays its defaults on the create form and resolves { id, label }', async () => {
  let reply = (body) => ({ status: 201, body: { data: { id: 7, text: body.text, article_id: null }, version: 'v1', links: {} } })
  const { app, host } = await m32ModalApp((method, path, body) => (method === 'POST' && path === '/resources/comments' ? reply(body) : undefined))
  const created = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments', defaults: { text: 'Hello', id: 99, bogus: 1 } }))
  await m32Until(() => dialogForm(app))
  assert.match(m32Dialog(app).textContent, /New comment/)
  const text = () => dialogForm(app).querySelector('input')
  assert.equal(text().value, 'Hello')
  // A 422 keeps what the person typed (drift minor 1).
  const real = reply
  reply = () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { text: ['Too short.'] } } } })
  await app.type(text(), 'Hello there')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => /Too short/.test(m32Dialog(app).textContent))
  assert.equal(text().value, 'Hello there', 'kept after a 422')
  assert.equal(created.state, 'pending')
  reply = real
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => created.state !== 'pending')
  assert.deepEqual(app.writes().at(-1).body, { text: 'Hello there' }, 'only the form\'s own writable fields')
  assert.deepEqual(created.value, { id: '7', label: 'Hello there' })
  assert.ok(m32Dialog(app) === null, 'closed')

  // Without a title, the label is the id.
  reply = () => ({ status: 201, body: { data: { id: 8, text: '', article_id: null }, version: 'v1', links: {} } })
  const untitled = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments', defaults: { text: 'x' } }))
  await m32Until(() => dialogForm(app))
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => untitled.state !== 'pending')
  assert.deepEqual(untitled.value, { id: '8', label: '8' })

  // Created but unreadable resolves null, with a toast.
  reply = () => ({ status: 201, body: { saved: true, id: null, data: null } })
  const hidden = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments', defaults: { text: 'y' } }))
  await m32Until(() => dialogForm(app))
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => hidden.state !== 'pending')
  assert.deepEqual(hidden, { state: 'resolved', value: null })
  await m32Until(() => app.$$('[data-toast], [role=status]').some((node) => /can.t see|can’t see|hidden|not allowed to see/i.test(node.textContent)))

  // Closing without saving resolves null.
  const closed = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments' }))
  await m32Until(() => dialogForm(app))
  await app.click(m32DialogButton(app, 'Cancel'))
  await m32Until(() => closed.state !== 'pending')
  assert.deepEqual(closed, { state: 'resolved', value: null })
})

test('a create dialog sends one create per submit burst and retries a lost reply under the same Idempotency-Key', async () => {
  const schema = m32ModalSchema()
  schema.resources.find((resource) => resource.slug === 'comments').create_idempotency = true
  let reply = () => ({ status: 201, body: { data: { id: 7, text: 'Hi', article_id: null }, version: 'v1', links: {} }, delay: 200 })
  const { app, host } = await m32ModalApp((method, path) => (method === 'POST' && path === '/resources/comments' ? reply() : undefined), { schema })
  const posts = () => app.headers.filter((call) => call.method === 'POST' && call.path === '/resources/comments')
  const submit = () => dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  const first = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments', defaults: { text: 'Hi' } }))
  await m32Until(() => dialogForm(app))
  // Two submits in one tick, before React re-renders the busy state.
  submit()
  submit()
  await m32Until(() => first.state !== 'pending')
  assert.equal(posts().length, 1, 'one create for the burst')
  assert.deepEqual(first.value, { id: '7', label: 'Hi' })

  let lost = true
  reply = () => {
    if (lost) throw new TypeError('Failed to fetch')
    return { status: 201, body: { saved: true, id: null, data: null } }
  }
  const second = m32Watch(host.openRecordModal({ mode: 'create', resource: 'comments', defaults: { text: 'Hi' } }))
  await m32Until(() => dialogForm(app))
  submit()
  await m32Until(() => posts().length === 2)
  await sleep(50)
  lost = false
  submit()
  await m32Until(() => second.state !== 'pending')
  assert.deepEqual(second, { state: 'resolved', value: null }, 'saved, but not readable')
  const keys = posts().map((call) => call.headers['Idempotency-Key'])
  assert.ok(keys[1] && keys[1] === keys[2], 'the retry after a lost reply reuses the key')
  assert.notEqual(keys[1], keys[0], 'another dialog is another create')
})

test('openRecordModal refuses what the viewer can\'t create or open; peek opens the sheet and resolves null when it closes', async () => {
  const schema = m32ModalSchema()
  schema.resources[1].abilities = { ...schema.resources[1].abilities, create: false, update: true, delete: true, get: false }
  const { app, host } = await m32ModalApp((method, path) => (path === '/resources/articles/records/1' ? { body: { data: article({ id: 1, title: 'First' }), version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : undefined), { schema })
  assert.equal(await m32Refusal(host.openRecordModal({ mode: 'create', resource: 'comments' })), 'HostError:unavailable', 'no abilities.create')
  assert.equal(await m32Refusal(host.openRecordModal({ mode: 'peek', resource: 'comments', id: '1' })), 'HostError:unavailable', 'abilities.get false')
  assert.equal(await m32Refusal(host.openRecordModal({ mode: 'peek', resource: 'articles' })), 'HostError:unavailable', 'no id')
  assert.equal(await m32Refusal(host.openRecordModal({ mode: 'edit', resource: 'articles', id: '1' })), 'HostError:unavailable', 'no edit mode')
  assert.equal(await m32Refusal(host.openRecordModal({ mode: 'create', resource: 'ghosts' })), 'HostError:unavailable')
  assert.ok(m32Dialog(app) === null)

  const peek = m32Watch(host.openRecordModal({ mode: 'peek', resource: 'articles', id: '1' }))
  await m32Until(() => app.$('[data-peek-sheet]'))
  assert.match(m32Dialog(app).textContent, /Article 1/, 'the default title')
  assert.match(app.$('[data-peek-sheet]').textContent, /First/)
  assert.equal(await m32RefusalSoon(host.runAction({ resource: 'articles', action: 'publish' })), 'HostError:busy', 'a peek holds the slot')
  await app.click(m32DialogButton(app, 'Close') ?? m32Dialog(app).querySelector('button[aria-label]'))
  await m32Until(() => peek.state !== 'pending')
  assert.deepEqual(peek, { state: 'resolved', value: null })
  // The slot is free again.
  const titled = m32Watch(host.openRecordModal({ mode: 'peek', resource: 'articles', id: '1', title: 'The first' }))
  await m32Until(() => app.$('[data-peek-sheet]'))
  assert.match(m32Dialog(app).textContent, /The first/)
  popTo(app, '/resources/articles')
  await m32Until(() => titled.state !== 'pending')
  assert.deepEqual(titled, { state: 'resolved', value: null }, 'a navigation closes the sheet')
})

test('InlineCreate keeps the typed values after a 422', async () => {
  let invalid = true
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') return invalid ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { name: ['Taken.'] } } } } : { status: 201, body: { data: { id: 9, name: body.name }, version: 'v1' } }
    return incidental(method, path)
  })
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await m32Until(() => /Taken/.test(m32Dialog(app).textContent))
  assert.equal(dialogForm(app).querySelector('input').value, 'Utrecht')
  // A new opening starts a fresh form.
  await app.click(m32DialogButton(app, 'Cancel'))
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  assert.equal(dialogForm(app).querySelector('input').value, '')
})

test('a file field\'s element gets host.upload bound to its field; the form counts it, so submit waits', async () => {
  const schema = m17FileSchema()
  schema.resources[0].fields[1]['x-admin'].element = 'ext-text'
  schema.resources[0].fields[2]['x-admin'].element = 'ext-file'
  let refuse = false
  const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => {
    if (method === 'POST' && path === '/uploads') return refuse ? { status: 413, body: { error: { code: 'too_large', message: 'The file is too large.', key: 'error.upload_too_large', params: {}, trace_id: 't-413' } } } : { status: 201, body: { upload: 'upl_new', name: 'new.png', type: 'image/png', size: 3, expires_at: '2030-01-01T00:00:00Z' }, delay: 300 }
    if (method === 'PATCH') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    return incidental(method, path)
  }, { bootstrap: m32Boot(['ext-text', 'ext-file']), before: (window) => { m32Define(window, 'ext-text', M32_FIELD_PROPS); m32Define(window, 'ext-file', M32_FIELD_PROPS) } })
  await m32Until(() => app.$('ext-file') && app.$('ext-text'))
  const el = app.$('ext-file')
  assert.equal('upload' in app.$('ext-text').values.host, false, 'row 23: a non-file field has none')
  assert.equal(typeof el.values.host.upload, 'function')
  assert.ok(Object.isFrozen(el.values.host))

  refuse = true
  const refused = await el.values.host.upload(new File(['x'], 'big.png', { type: 'image/png' })).then(() => null, (error) => error)
  assert.equal(refused?.status, 413, 'a 413 rejects with the ApiError')
  await sleep(30)
  assert.ok(!app.button('Save changes').disabled, 'and the counter is back')

  refuse = false
  const pending = el.values.host.upload(new File(['xyz'], 'new.png', { type: 'image/png' }))
  await sleep(30)
  const upload = app.calls.filter((call) => call.path === '/uploads').at(-1)
  assert.deepEqual([upload.body.get('resource'), upload.body.get('field'), upload.body.get('file').name], ['articles', 'image', 'new.png'])
  await app.submit()
  assert.equal(app.writes().filter((call) => call.method === 'PATCH').length, 0, 'submit waits for the upload')
  assert.ok(app.button('Save changes').disabled)
  const receipt = await pending
  assert.equal(receipt.upload, 'upl_new')
  await m32Change(app, el, { upload: receipt.upload })
  assert.ok(!app.button('Save changes').disabled)
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes().find((call) => call.method === 'PATCH').body, { image: { upload: 'upl_new' } })
})

test('an action input element gets File values with the request-time upload, and no upload member', async () => {
  const action = m29Import()
  action.input_schema.properties.file['x-admin'].element = 'ext-drop'
  action.input_schema.properties.docs = { ...m29List('@import_prices.docs'), 'x-admin': { element: 'ext-drops' } }
  const uploads = m29Uploads()
  const app = await mount('/resources/articles', withAction(m10Manifest(), action), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const upload = uploads(method, path)
    if (upload) return upload
    if (method === 'POST' && path === '/resources/articles/actions/import_prices') return { body: completed({ message: 'Imported.' }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }, { bootstrap: m32Boot(['ext-drop', 'ext-drops']), before: (window) => { m32Define(window, 'ext-drop', M32_FIELD_PROPS); m32Define(window, 'ext-drops', M32_FIELD_PROPS) } })
  await m29OpenImport(app)
  await m32Until(() => app.$('[role=dialog] ext-drop') && app.$('[role=dialog] ext-drops'))
  const single = app.$('[role=dialog] ext-drop')
  const list = app.$('[role=dialog] ext-drops')
  assert.equal('upload' in single.values.host, false, 'an action input has no upload')
  assert.equal('upload' in list.values.host, false)
  assert.equal(single.values.context.mode, 'action')
  await m32Change(app, single, new File(['abc'], 'prices.csv', { type: 'text/csv' }))
  await m32Change(app, list, [new File(['a'], 'a.csv', { type: 'text/csv' }), new File(['b'], 'b.csv', { type: 'text/csv' })])
  assert.equal(m29UploadCalls(app).length, 0, 'nothing uploads on change')
  await app.click(dialogButton(app, 'Run import prices'))
  await m32Until(() => app.writes().some((call) => call.path === '/resources/articles/actions/import_prices'))
  assert.deepEqual(m29UploadCalls(app).map((call) => [call.body.get('field'), call.body.get('file').name]), [['@import_prices.file', 'prices.csv'], ['@import_prices.docs', 'a.csv'], ['@import_prices.docs', 'b.csv']])
  assert.deepEqual(app.writes().at(-1).body.input, { file: { upload: 'upl_1' }, docs: [{ upload: 'upl_2' }, { upload: 'upl_3' }] })
})

test('host.navigate goes through the router, so an unsaved form asks first', async () => {
  const schema = m9Manifest()
  schema.resources[0].fields[1]['x-admin'].element = 'ext-nav'
  const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/audit') ? { body: auditPage([]) } : recordReply()), { bootstrap: m32Boot(['ext-nav']), before: (window) => m32Define(window, 'ext-nav', M32_FIELD_PROPS) })
  await m32Until(() => app.$('ext-nav'))
  const el = app.$('ext-nav')
  await m32Change(app, el, 'Changed')
  el.values.host.navigate('/audit')
  await sleep(250)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit', 'held')
  assert.match(app.$('[role=dialog]')?.textContent ?? '', /Discard unsaved changes/)
  await app.click(app.button('Discard'))
  await sleep(250)
  assert.equal(app.dom.window.location.pathname, '/admin/audit')
  assert.ok(app.$('ext-nav') === null, 'the form is gone')
})
const m33Marks = (app) => app.dom.window.__backroomLandmarks()
const m33Scope = (app, element) => app.dom.window.__backroomLandmarks().nearestScope(element)?.getAttribute('data-backroom-scope') ?? null
const m33Escape = async (app) => {
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
  await sleep(30)
}
/** A landmark key pattern (`nav:resource:<slug>`) as a regular expression. */
const m33Pattern = (pattern) => new RegExp(`^${pattern.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/<[a-z]+>/g, '\\S+')}$`)
const M33_SCREENS = ['/', '/resources/orders', '/resources/orders/records/1', '/resources/orders/new', '/pages/sales']

/** Each landmark as `key | scope | instance`, in document order. */
function m33Walk(app) {
  const marks = m33Marks(app)
  return {
    targets: marks.targets.map(({ key, scope, instance }) => `${key} | ${scope} | ${instance}`),
    contains: marks.contains.map(({ keys, scope, instance }) => `${keys} | ${scope} | ${instance}`),
  }
}

/** The landmark rules for one screen: patterns, scopes, tokens, and no duplicate `[key, scope]` within an instance. */
function m33Sound(app, where) {
  const marks = m33Marks(app)
  const patterns = marks.patterns.map(m33Pattern)
  const scopes = marks.scopeNames.map(m33Pattern)
  for (const { key } of marks.targets) assert.ok(patterns.some((pattern) => pattern.test(key)), `${where}: ${key} is a public key`)
  for (const scope of marks.scopes) assert.ok(scopes.some((pattern) => pattern.test(scope)), `${where}: scope ${scope}`)
  for (const { keys } of marks.contains) {
    for (const token of keys.split(' ')) assert.ok(token && patterns.some((pattern) => pattern.test(token)), `${where}: contains token ${JSON.stringify(token)}`)
  }
  const seen = new Set()
  for (const { key, scope, instance } of marks.targets) {
    const id = `${key} | ${scope} | ${instance}`
    assert.ok(!seen.has(id), `${where}: ${id} twice`)
    seen.add(id)
  }
}

const M33_FIXTURE = testUrl('./fixtures/landmarks.json')

/**
 * `m33Manifest` with a standalone action that takes an input, for the walk's action dialog, and a
 * page with a record section and a tab that repeats the shared board's widget.
 */
function m33GoldenManifest(panel) {
  const schema = m33Manifest(panel)
  const orders = schema.resources.find((resource) => resource.slug === 'orders')
  orders.actions = [...orders.actions, actionEntry({ name: 'hold', label: 'Hold', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: { reason: { type: 'string', title: 'Reason' } } }, target: 'standalone', placement: ['index'], approval: null })]
  schema.resources.push(resourceEntry({ slug: 'settings', label: 'Setting', plural_label: 'Settings', id_field: 'id', in_navigation: false, capabilities: { create: false, delete: false }, fields: [field('shop_name', { type: 'string' })], actions: [] }))
  const [page] = schema.pages
  const board = page.sections[0]
  page.sections = [board, m17Section()]
  page.tabs = [{ id: 'more', label: 'More', sections: [board] }]
  return schema
}
const m33GoldenApi = () => m33Api((method, path) => (path === '/pages/sales/sections/settings' ? { body: m17Settings() } : null))

test('the golden walk in both layouts equals the fixture, and every landmark is sound', async () => {
  const walk = {}
  for (const navigation of ['sidebar', 'top_bar']) {
    walk[navigation] = {}
    const step = (app, name) => {
      walk[navigation][name] = m33Walk(app)
      m33Sound(app, `${navigation} ${name}`)
    }
    for (const path of M33_SCREENS) {
      const app = await mount(path, m33GoldenManifest({ navigation }), m33GoldenApi(), { before: m33Visible })
      step(app, path)
      if (path === '/resources/orders/records/1') {
        // The record's open "⋯".
        await app.click(app.$$('main button[aria-haspopup=menu]').find((button) => (button.getAttribute('data-backroom-contains') ?? '').includes('impersonate')))
        assert.ok(app.$('[role=menu]'), 'the record\'s "⋯" opens')
        step(app, '/resources/orders/records/1 (⋯ menu)')
        await m33Escape(app)
      }
      if (path === '/pages/sales') {
        // The section's fields are in its scope, and the repeated widget is keyed on its first card only.
        assert.ok(m33One(app, 'field:shop_name').closest('[data-backroom-scope="section:settings"]'), 'the record section\'s field')
        assert.equal(app.$$('[data-slot=health]').length, 2, 'the widget shows twice')
        assert.ok(m33One(app, 'widget:health') === app.$('[data-slot=health]').querySelector('[data-backroom-target]'), 'keyed on the first card')
      }
      if (path === '/') {
        // Each top-bar group's open menu (its items are the `top` instance).
        for (const group of navigation === 'top_bar' ? ['Shop', 'Ops'] : []) {
          await app.click(m31Trigger(app, group))
          assert.ok(app.$('[role=menu]'), `${group} opens`)
          step(app, `/ (${group} menu)`)
          await m33Escape(app)
        }
        // The drawer holds the sidebar's landmarks too, partitioned by instance.
        await app.click(app.$('button[aria-label="Open menu"]'))
        step(app, '/ (drawer)')
      }
      if (path === '/resources/orders') {
        // A portalled row menu's items belong to their row.
        await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
        step(app, '/resources/orders (row menu)')
        await m33Escape(app)
        // The list's "⋯", an action dialog with its field, and a bulk selection.
        await app.click(app.$('main button[aria-label="More"]'))
        assert.ok(app.$('[role=menu]'), 'the "⋯" opens')
        step(app, '/resources/orders (⋯ menu)')
        await app.click(m33One(app, 'action:orders:hold', app.$('[role=menu]')))
        assert.ok(m32Dialog(app)?.getAttribute('data-backroom-scope') === 'dialog', 'the action dialog')
        step(app, '/resources/orders (action dialog)')
        await m33Escape(app)
        await sleep(50)
        assert.ok(m32Dialog(app) === null, 'the dialog closed')
        for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
        await sleep(50)
        step(app, '/resources/orders (bulk selection)')
      }
    }
  }
  if (process.env.M33_RECORD) {
    const { writeFileSync } = await import('node:fs')
    writeFileSync(M33_FIXTURE, `${JSON.stringify(walk, null, 2)}\n`)
  }
  assert.deepEqual(walk, JSON.parse(readFileSync(M33_FIXTURE, 'utf8')))
})

test('the sidebar keys its links and groups; a nav link has no landmark and isn\'t contained', async () => {
  const app = await mount('/', m33Manifest({ navigation: undefined }), m33Api(), { before: m33Visible })
  const aside = app.$('aside')
  for (const key of ['nav:dashboard', 'nav:approvals', 'nav:resource:orders', 'nav:page:sales', 'nav:audit', 'nav:tokens']) assert.equal(m33One(app, key, aside).tagName, 'A', key)
  const shop = m33One(app, 'nav:group:shop', aside)
  assert.equal(shop.getAttribute('data-backroom-contains'), 'nav:resource:orders nav:resource:refunds nav:page:sales', 'in order, links left out')
  assert.ok(m33One(app, 'nav:group:resources', aside))
  assert.equal(m33One(app, 'nav:group:governance', aside).getAttribute('data-backroom-contains'), 'nav:audit nav:tokens')
  const storefront = app.$$('aside a').find((anchor) => anchor.textContent.startsWith('Storefront'))
  assert.ok(storefront.getAttribute('data-backroom-target') === null, 'a nav link is no landmark')
  assert.ok(m33One(app, 'search'))
})

test('the top bar keys its links; a group of two or more is a trigger with its contains; a group of one is the link', async () => {
  const app = await mount('/', m33Manifest(), m33Api(), { before: m33Visible })
  const bar = m31Bar(app)
  const shop = m31Trigger(app, 'Shop')
  assert.equal(shop.getAttribute('data-backroom-target'), 'nav:group:shop')
  assert.equal(shop.getAttribute('data-backroom-contains'), 'nav:resource:orders nav:resource:refunds nav:page:sales')
  await app.click(shop)
  const menu = app.$('[role=menu]')
  assert.equal(shop.getAttribute('aria-controls'), menu.id)
  assert.deepEqual([...menu.querySelectorAll('[data-backroom-target]')].map((item) => item.getAttribute('data-backroom-target')), ['nav:resource:orders', 'nav:resource:refunds', 'nav:page:sales'])
  assert.equal([...menu.querySelectorAll('[role=menuitem]')].filter((item) => !item.hasAttribute('data-backroom-target')).length, 2, 'the two nav links carry none')
  await m33Escape(app)
  // Help holds one nav link: a direct link, no group landmark.
  assert.equal(m33All(app, 'nav:group:help', bar).length, 0)
  assert.ok(m33One(app, 'nav:dashboard', bar))
})

test('the drawer holds the sidebar\'s landmarks; host.landmark finds its instance when the others are hidden', async () => {
  for (const navigation of ['sidebar', 'top_bar']) {
    const app = await mount('/', m33Manifest({ navigation }), m33Api(), { before: m33Visible })
    const landmark = m33Marks(app).landmark
    const first = landmark('nav:resource:orders')
    assert.ok(first, navigation)
    await app.click(app.$('button[aria-label="Open menu"]'))
    const drawer = app.$('div.fixed > aside')
    assert.ok(drawer, `${navigation}: the drawer`)
    for (const key of ['nav:dashboard', 'nav:resource:orders', 'nav:group:shop', 'nav:audit']) assert.ok(m33One(app, key, drawer), `${navigation}: ${key} in the drawer`)
    // Below `lg` the desktop instance is hidden: host.landmark skips it.
    const desktop = navigation === 'sidebar' ? app.$$('aside').find((aside) => !drawer.contains(aside) && aside !== drawer) : m31Bar(app)
    desktop.style.display = 'none'
    assert.ok(landmark('nav:resource:orders') === m33One(app, 'nav:resource:orders', drawer), `${navigation}: the drawer's instance`)
    assert.ok(m33Marks(app).targets.some(({ key, instance }) => key === 'nav:resource:orders' && instance === 'drawer'))
  }
})

test('a translated catalog leaves every landmark as in English', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Shop: 'Магазин', Ops: 'Операции', Orders: 'Заказы' } }
  const walks = []
  for (const bootstrap of [{}, ruBootstrap]) {
    const sets = {}
    for (const navigation of ['sidebar', 'top_bar']) {
      const app = await mount('/', m33Manifest({ navigation }), m33Api((_, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : null)), { bootstrap, before: m33Visible })
      sets[navigation] = m33Walk(app)
      if (bootstrap.locale) assert.ok(app.dom.window.document.body.textContent.includes('Магазин'), 'translated')
    }
    walks.push(sets)
  }
  assert.deepEqual(walks[1], walks[0])
})

test('the list keys New, its filters, its rows, a row menu and the bulk bar', async () => {
  const app = await mount('/resources/orders', m33Manifest(), m33Api(), { before: m33Visible })
  const main = app.$('main')
  assert.equal(main.getAttribute('data-backroom-scope'), 'main')
  assert.equal(m33One(app, 'create').textContent.trim(), 'New order')
  const filters = m33One(app, 'filters')
  assert.ok(filters.querySelector('button'), 'one element holding the filter buttons')
  assert.equal(m33Scope(app, filters), 'main')
  const rows = app.$$('tbody tr')
  assert.deepEqual(rows.map((row) => row.getAttribute('data-backroom-scope')), ['row:1', 'row:2', 'row:3'])
  const trigger = rows[0].querySelector('button[aria-label="Open row menu"]')
  const listed = trigger.getAttribute('data-backroom-contains').split(' ')
  assert.ok(listed.includes('impersonate') && listed.includes('action:orders:publish') && listed.includes('action:orders:feature'), listed.join(' '))
  assert.ok(!rows[1].querySelector('button[aria-label="Open row menu"]').getAttribute('data-backroom-contains').includes('impersonate'), 'only an impersonatable row')
  await app.click(trigger)
  const menu = app.$('[role=menu]')
  assert.equal(trigger.getAttribute('aria-controls'), menu.id)
  const publish = m33One(app, 'action:orders:publish', menu)
  assert.equal(m33Scope(app, publish), 'row:1', 'a portalled item is in its trigger\'s row')
  assert.equal(m33Scope(app, m33One(app, 'impersonate', menu)), 'row:1')
  await m33Escape(app)
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  for (const key of ['action:orders:publish', 'action:orders:purge']) assert.equal(m33Scope(app, m33One(app, key, main)), 'main', key)
})

test('the record keys its primary action, its "⋯" and its detail values', async () => {
  const app = await mount('/resources/orders/records/1', m33Manifest(), m33Api(), { before: m33Visible })
  const primary = m33One(app, 'action:orders:publish')
  assert.equal(primary.tagName, 'BUTTON')
  assert.equal(m33Scope(app, primary), 'main')
  const more = app.$$('main button[aria-haspopup=menu]').find((button) => (button.getAttribute('data-backroom-contains') ?? '').includes('impersonate'))
  assert.ok(more, 'the "⋯" lists impersonate')
  assert.ok(more.getAttribute('data-backroom-contains').split(' ').includes('action:orders:feature'))
  await app.click(more)
  assert.ok(m33One(app, 'impersonate', app.$('[role=menu]')))
  await m33Escape(app)
  for (const name of ['title', 'status']) {
    const value = m33One(app, `field:${name}`)
    assert.ok(value.querySelector('dt') && value.querySelector('dd'), `${name}: the dt/dd group`)
  }
})

test('a create form keys each field wrapper once in main', async () => {
  const app = await mount('/resources/orders/new', m33Manifest(), m33Api(), { before: m33Visible })
  for (const name of ['title', 'body', 'status']) {
    const wrapper = m33One(app, `field:${name}`)
    assert.equal(wrapper.getAttribute('data-field'), name)
    assert.equal(m33Scope(app, wrapper), 'main')
  }
})

test('an action dialog is a scope; host.landmark finds its field there and not the record\'s', async () => {
  const schema = m33Manifest()
  const orders = schema.resources.find((resource) => resource.slug === 'orders')
  orders.fields.push(field('reason', { type: ['string', 'null'] }, { kind: 'string' }))
  orders.actions.push(actionEntry({ name: 'hold', label: 'Hold', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: { reason: { type: 'string', title: 'Reason' } } }, target: 'records', placement: ['detail'], approval: null }))
  const hold = { body: record(article(), { can_impersonate: true, actions: { ...RECORD_ACTIONS, hold: null } }) }
  const app = await mount('/resources/orders/records/1', schema, m33Api((method, path) => (path === '/resources/orders/records/1' ? hold : null)), { before: m33Visible })
  const landmark = m33Marks(app).landmark
  const onRecord = m33One(app, 'field:reason')
  assert.ok(landmark('field:reason') === onRecord)
  assert.ok(landmark('field:reason', 'dialog') === null, 'no dialog yet')
  await app.click(app.$$('main button[aria-haspopup=menu]').find((button) => (button.getAttribute('data-backroom-contains') ?? '').includes('action:orders:hold')))
  await app.click(m33One(app, 'action:orders:hold', app.$('[role=menu]')))
  const dialog = app.$('[role=dialog]')
  assert.equal(dialog.getAttribute('data-backroom-scope'), 'dialog')
  const input = landmark('field:reason', 'dialog')
  assert.ok(input && dialog.contains(input), 'the dialog\'s field')
  assert.ok(input !== onRecord)
})

test('page sections scope their fields, owners key their actions, and a repeated widget is keyed once', async () => {
  const schema = m17PageSchema([], { actions: [] })
  const approve = (slug) => (actionEntry({ name: 'approve', label: `Approve ${slug}`, description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'standalone', placement: ['index'], approval: null }))
  for (const slug of ['orders', 'refunds']) schema.resources.push(resourceEntry({ ...schema.resources[0], slug, label: slug, plural_label: slug, group: null, actions: [approve(slug)] }))
  schema.resources.push({ ...schema.resources.find((resource) => resource.slug === 'settings'), slug: 'billing' })
  const board = { kind: 'board', columns: 4, flow: 'dense', poll: null, items: [m27Slot('late', 'value')] }
  schema.pages[0] = {
    ...schema.pages[0],
    actions: ['orders', 'refunds'].map((slug) => headerAction(slug, approve(slug), { resource_label: slug, resource_plural_label: slug })),
    sections: [board, m17Section(), m17Section({ section: 'billing', title: 'Billing', resource: 'billing' })],
    tabs: [{ id: 'orders', label: 'Orders', sections: [board] }],
  }
  const app = await mount('/pages/ops', schema, (method, path) => {
    if (path.startsWith('/pages/ops/sections/')) return { body: m17Settings() }
    return m27TabApi(method, path)
  }, { before: m33Visible })
  const sections = app.$$('[data-backroom-scope^="section:"]')
  assert.deepEqual(sections.map((section) => section.getAttribute('data-backroom-scope')), ['section:settings', 'section:billing'])
  for (const section of sections) assert.ok(m33One(app, 'field:note', section), section.getAttribute('data-backroom-scope'))
  const landmark = m33Marks(app).landmark
  assert.ok(sections[1].contains(landmark('field:note', 'section:billing')))
  assert.ok(m33One(app, 'action:orders:approve'))
  assert.ok(m33One(app, 'action:refunds:approve'))
  const late = m33One(app, 'widget:late')
  assert.ok(late === app.$('[data-slot=late]').querySelector('[data-backroom-target]'), 'the first card, in the shared board')
  assert.equal(app.$$('[data-slot=late]').length, 2, 'shown twice')
})

test('dashboard widgets are keyed (a stats card too); metric items and governance tiles aren\'t', async () => {
  const schema = withDashboard(m10Manifest(), [
    widgetSlot('sales', 'value'),
    widgetSlot('mix', 'stats', { stats: 2 }),
    dashboardItem({ id: 'revenue', title: 'revenue' }),
    { id: 'gov', kind: 'governance', tile: 'waiting', title: 'Waiting', span: 1, rows: 1, poll: null },
  ], { filters: [{ name: 'region', label: 'Region', kind: 'select', multiple: false, options: [{ value: 'eu', label: 'EU' }], default: null }] })
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/') ? { body: { data: widgetItem(path.split('/')[2].split('?')[0], valueCard(1)) } } : incidental(method, path)), { before: m33Visible })
  assert.ok(m33One(app, 'widget:sales'))
  const mix = m33One(app, 'widget:mix')
  assert.equal(mix.getAttribute('data-shape'), 'stats')
  assert.equal(mix.querySelectorAll('[data-backroom-target]').length, 0, 'not on its cells')
  assert.equal(m33All(app, 'widget:revenue').length, 0, 'a metric item')
  assert.equal(m33All(app, 'widget:gov').length, 0, 'a governance tile')
  assert.ok(m33One(app, 'filters'), 'the board filter bar')
})

test('a live field or widget element leaves the landmark on backroom\'s wrapper and chrome', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { element: 'ext-m33-field' })]
  const app = await mount('/resources/articles/new', manifest({ fields }), undefined, { bootstrap: m32Boot(['ext-m33-field']), before: (window) => { m33Visible(window); m32Define(window, 'ext-m33-field', M32_FIELD_PROPS) } })
  await m32Until(() => app.$('ext-m33-field'))
  const wrapper = m33One(app, 'field:title')
  const el = app.$('ext-m33-field')
  assert.ok(wrapper.contains(el) && wrapper !== el)
  assert.ok(el.getAttribute('data-backroom-target') === null)
  assert.ok(el.closest('[data-backroom-seam]').getAttribute('data-backroom-target') === null)

  const { app: board } = await m32HostApp(undefined, { before: m33Visible })
  const card = m33One(board, 'widget:w')
  assert.ok(card.contains(board.$('ext-host')), 'on the chrome around the element')
  assert.ok(board.$('ext-host').closest('[data-backroom-seam]').getAttribute('data-backroom-target') === null)
})

test('the three landmark attributes are written only through lib/landmarks.ts', async () => {
  const { readdirSync, statSync } = await import('node:fs')
  const root = testUrl('../src/')
  const offenders = []
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = new URL(name, dir)
      if (statSync(path).isDirectory()) walk(new URL(`${name}/`, dir))
      else if (/\.(tsx?|css)$/.test(name) && /data-backroom-(target|contains|scope)\b/.test(readFileSync(path, 'utf8'))) offenders.push(path.pathname.split('/src/')[1])
    }
  }
  walk(root)
  assert.deepEqual(offenders, ['lib/landmarks.ts'])
})

test('the guide\'s landmark table lists exactly the closed set', async () => {
  const app = await mount('/', m33Manifest(), m33Api())
  const guide = readFileSync(testUrl('../../crates/backroom/docs/extensions.md'), 'utf8')
  const table = guide.split('<!-- landmarks -->')[1]
  assert.ok(table, 'the markers')
  const rows = table.split('\n').filter((line) => line.startsWith('| `'))
  const keys = rows.map((line) => /^\| `([^`]+)`/.exec(line)[1])
  const { patterns, scopeNames } = m33Marks(app)
  assert.deepEqual(keys, [...patterns, ...scopeNames])
})

test('host.landmark finds, skips hidden instances, falls back to contains, scopes, and never throws', async () => {
  const app = await mount('/resources/orders', m33Manifest(), m33Api(), { before: m33Visible })
  const { landmark } = m33Marks(app)
  const document = app.dom.window.document
  assert.ok(landmark('create') === m33One(app, 'create'), 'found')
  // A closed menu: the trigger that holds the key.
  const row = app.$$('tbody tr')[0]
  const trigger = row.querySelector('button[aria-label="Open row menu"]')
  assert.ok(landmark('impersonate') === trigger, 'contains fallback')
  assert.ok(landmark('impersonate', 'row:1') === trigger, 'within a scope string')
  // `null` or `undefined` is the whole document.
  assert.ok(landmark('impersonate', null) === trigger, 'within null')
  assert.ok(landmark('create', null) === m33One(app, 'create') && landmark('create', undefined) === m33One(app, 'create'), 'within null or undefined')
  assert.ok(landmark('impersonate', row) === trigger, 'within an element')
  assert.ok(landmark('impersonate', 'row:2') === null, 'not in another row')
  assert.ok(landmark('create', 'row:99') === null, 'a scope that matches nothing')
  assert.ok(landmark('nope') === null)
  assert.ok(landmark('a"b\']c') === null, 'a key with quotes')
  assert.ok(landmark('impersonate', 'main') === null, 'nested scopes are skipped, for contains too')
  // An element root without the attribute is its own nearest scope.
  const toolbar = m33One(app, 'filters').parentElement
  assert.ok(landmark('filters', toolbar) === m33One(app, 'filters'))
  assert.ok(landmark('action:orders:publish', toolbar) === null)
  // An open menu's item, through `aria-controls`: in its row, not in `main`.
  await app.click(trigger)
  const item = m33One(app, 'impersonate', app.$('[role=menu]'))
  assert.ok(landmark('impersonate', 'row:1') === item, 'the open item wins over the trigger')
  assert.ok(landmark('impersonate', 'main') === null)
  await m33Escape(app)
  // A hidden instance is skipped, and so is one under `visibility: hidden`.
  m33One(app, 'create').hidden = true
  assert.ok(landmark('create') === null)
  m33One(app, 'create').hidden = false
  app.$('main').style.visibility = 'hidden'
  assert.ok(landmark('create') === null, 'visibility: hidden')
  app.$('main').style.visibility = ''
  assert.ok(landmark('create') === m33One(app, 'create'))
  // Without checkVisibility: a box, and the computed visibility (it inherits).
  const check = app.dom.window.Element.prototype.checkVisibility
  const rects = app.dom.window.Element.prototype.getClientRects
  delete app.dom.window.Element.prototype.checkVisibility
  app.dom.window.Element.prototype.getClientRects = function getClientRects() { return [{}] }
  try {
    assert.ok(landmark('create') === m33One(app, 'create'), 'the fallback finds it')
    app.$('main').style.visibility = 'hidden'
    assert.ok(landmark('create') === null, 'the fallback reads the computed visibility')
  } finally {
    app.$('main').style.visibility = ''
    app.dom.window.Element.prototype.checkVisibility = check
    app.dom.window.Element.prototype.getClientRects = rects
  }
  // An empty key is no landmark, though a menu's items without one leave gaps.
  assert.ok(landmark('') === null && landmark(' ') === null, 'empty keys')
  // A landmark-looking attribute inside an open shadow root isn't returned.
  const holder = document.createElement('div')
  app.$('main').append(holder)
  holder.attachShadow({ mode: 'open' }).innerHTML = '<button data-backroom-target="search-inside"></button><button data-backroom-target="create"></button>'
  assert.ok(landmark('search-inside') === null)
  assert.ok(landmark('create') === m33One(app, 'create'))
  holder.remove()
})
const m33Made = (app, tag) => app.dom.window.__m33Made.filter((el) => el.localName === tag)
/** A manifest the test can change: the next `/schema` read answers it with `etag`. */
function m33Served(schema, etag = '"v1"') {
  const served = { schema, etag }
  served.reply = () => ({ __reply: { status: 200, body: served.schema, headers: { etag: served.etag } } })
  return served
}
/** Reloads the manifest the way a revocation does (`revoke` → `/schema`), and waits for it. */
async function m33Reload(app, identity = 'item:nothing') {
  const before = app.calls.filter((call) => call.path === '/schema').length
  app.dom.window.__backroomCache.revoke(identity)
  await m32Until(() => app.calls.filter((call) => call.path === '/schema').length > before)
  await sleep(120)
}

test('the shell element mounts once inside #root after the shell; navigating sets only route', async () => {
  const app = await m33ShellApp('/')
  const el = app.$('ext-tour')
  const box = app.$('[data-backroom-shell]')
  assert.ok(app.$('#root').contains(box) && box.contains(el))
  assert.ok(app.$('main').compareDocumentPosition(box) & app.dom.window.Node.DOCUMENT_POSITION_FOLLOWING, 'after the shell')
  for (const name of M33_SHELL_PROPS) assert.ok(el.atConnect[name], `${name} at connect`)
  assert.deepEqual(el.atConnect.route, { path: '/', query: '', view: 'dashboard', resource: null, recordId: null, pageId: null })
  assert.deepEqual(el.atConnect.actor, { id: 'user:1', name: 'user:1', kind: 'human', roles: ['admin'], impersonating: false })
  assert.equal(el.atConnect.context.navStyle, 'top_bar')
  assert.equal(el.atConnect.context.panel, 'main')
  assert.equal('upload' in el.atConnect.host, false, 'no upload on an action input element')
  el.sets.length = 0
  await app.click(m31Trigger(app, 'Shop'))
  await app.click(m33One(app, 'nav:resource:orders', app.$('[role=menu]')))
  await m32Until(() => el.values.route.view === 'list')
  assert.deepEqual(el.sets, ['route'], 'only route')
  assert.deepEqual(el.values.route, { path: '/resources/orders', query: '', view: 'list', resource: 'orders', recordId: null, pageId: null })
  assert.ok(app.$('ext-tour') === el, 'never remounted')
  assert.equal(m33Made(app, 'ext-tour').length, 1)
  assert.ok(m33Marks(app).landmark('create'), 'the new page\'s landmarks are there with the new route')
})

test('the shell element is inert with the page while a dialog is open', async () => {
  const app = await m33ShellApp('/resources/orders')
  const el = app.$('ext-tour')
  const inert = (node) => {
    for (let at = node; at; at = at.parentElement) if (at.inert || at.hasAttribute('inert')) return true
    return false
  }
  const hidden = (node) => {
    for (let at = node; at; at = at.parentElement) if (at.getAttribute('aria-hidden') === 'true') return true
    return false
  }
  assert.equal(inert(el), false)
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(m33One(app, 'action:orders:publish', app.$('[role=menu]')))
  assert.ok(app.$('[role=dialog]'))
  const control = app.$('main button')
  assert.equal(inert(el), true, 'inert with #root')
  assert.equal(inert(el), inert(control), 'as a control in main')
  assert.equal(hidden(el), hidden(control))
  await m33Escape(app)
  await sleep(50)
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(inert(el), false)
  assert.equal(inert(control), false)
})

test('a deny elsewhere neither remounts nor aborts nor sends an event', async () => {
  const app = await m33ShellApp('/', { api: (method, path) => (path.startsWith('/slow') ? { body: { data: {} }, delay: 5000, __unchecked: true /* an extension's own path, not a backroom route */ } : path.startsWith('/denied') ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : null) })
  const el = app.$('ext-tour')
  void el.values.host.api('/slow/1').catch(() => {})
  await sleep(20)
  const cache = app.dom.window.__backroomCache
  const generation = cache.currentGeneration()
  await cache.load(['denied'], '/denied').catch(() => {})
  await sleep(50)
  assert.ok(app.calls.some((call) => call.path === '/denied'), 'the denied read ran')
  assert.notEqual(cache.currentGeneration(), generation, 'the deny moved the generation')
  assert.ok(app.$('ext-tour') === el && el.isConnected)
  assert.equal(app.signals.find((call) => call.path === '/slow/1').signal.aborted, false)
  assert.equal(el.events.length, 0)
})

test('a revision change remounts once with the new props; a layout switch changes navStyle; a dropped tag unmounts', async () => {
  const served = m33Served(m33WithShell(m33Manifest({ navigation: undefined }), ['ext-tour', 'ext-inbox']))
  const app = await m33ShellApp('/', { tags: ['ext-tour', 'ext-inbox'], schema: () => served.reply(), api: (method, path) => (path.startsWith('/slow') ? { body: { data: {} }, delay: 5000, __unchecked: true /* an extension's own path, not a backroom route */ } : null) })
  const first = app.$('ext-tour')
  assert.equal(first.atConnect.context.navStyle, 'sidebar')
  void first.values.host.api('/slow/1').catch(() => {})
  await sleep(20)
  // A role change: a new revision, the same layout.
  served.schema = { ...served.schema, actor: { ...served.schema.actor, roles: ['admin', 'ops'] } }
  served.etag = '"v2"'
  await m33Reload(app)
  assert.equal(m33Made(app, 'ext-tour').length, 2, 'one remount')
  const second = app.$('ext-tour')
  assert.ok(second !== first && !first.isConnected)
  assert.deepEqual(second.atConnect.actor.roles, ['admin', 'ops'], 'the new manifest at connect')
  assert.equal(app.signals.find((call) => call.path === '/slow/1').signal.aborted, true, 'the old request aborted')
  // A layout switch arrives as a revision too.
  served.schema = { ...served.schema, panel: { ...served.schema.panel, navigation: 'top_bar' } }
  served.etag = '"v3"'
  await m33Reload(app)
  assert.equal(m33Made(app, 'ext-tour').length, 3)
  assert.equal(app.$('ext-tour').atConnect.context.navStyle, 'top_bar')
  // The new manifest drops a tag.
  const inboxes = m33Made(app, 'ext-inbox').length
  const inbox = app.$('ext-inbox')
  inbox.connects = 0
  served.schema = { ...served.schema, panel: { ...served.schema.panel, shell_elements: ['ext-tour'] } }
  served.etag = '"v4"'
  await m33Reload(app)
  assert.ok(app.$('ext-inbox') === null && !inbox.isConnected, 'unmounted')
  assert.equal(m33Made(app, 'ext-inbox').length, inboxes, 'never constructed under the new revision')
  assert.equal(m33Made(app, 'ext-tour').length, 4, 'the other remounts')
})

test('revocations batch per microtask checkpoint into one non-bubbling event; none on forgetAll or an identity reset', async () => {
  const app = await m33ShellApp('/', { tags: ['ext-tour', 'ext-inbox'] })
  const cache = app.dom.window.__backroomCache
  const tour = app.$('ext-tour')
  const inbox = app.$('ext-inbox')
  const bubbled = []
  app.dom.window.document.addEventListener('backroom-revoked', (event) => bubbled.push(event))
  cache.revoke('record:orders:1', { revalidate: false })
  cache.revoke('record:orders:2', { revalidate: false })
  cache.revoke('record:orders:1', { revalidate: false })
  await sleep(0)
  cache.revoke('run:7', { revalidate: false })
  await sleep(20)
  for (const el of [tour, inbox]) {
    assert.deepEqual(el.events.map((event) => event.detail.identities), [['record:orders:1', 'record:orders:2'], ['run:7']], el.localName)
    assert.equal(el.events[0].bubbles, false)
  }
  assert.equal(bubbled.length, 0, 'not bubbling')
  cache.forgetAll()
  await sleep(20)
  assert.equal(tour.events.length, 2, 'none on forgetAll')
})

test('a record that answers 404 while /schema answers 304 sends backroom-revoked, with no remount', async () => {
  let gone = false
  const served = m33Served(m33WithShell(m33Manifest(), ['ext-tour']))
  const app = await m33ShellApp('/resources/orders/records/1', {
    schema: (headers) => (headers['If-None-Match'] === served.etag ? { __reply: { status: 304, headers: { etag: served.etag } } } : served.reply()),
    api: (method, path) => (gone && path.startsWith('/resources/orders/records/1') ? { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } } : null),
  })
  const el = app.$('ext-tour')
  gone = true
  await app.dom.window.__backroomCache.invalidate({ kind: 'record' }).catch(() => {})
  await m32Until(() => el.events.length > 0)
  assert.deepEqual(el.events.map((event) => event.detail.identities), [['record:orders:1']])
  await sleep(150)
  assert.ok(app.$('ext-tour') === el, 'no remount')
  assert.equal(m33Made(app, 'ext-tour').length, 1)
})

test('a manifest reload that drops a dashboard item remounts once and sends no event', async () => {
  const served = m33Served(m33WithShell(m33Manifest(), ['ext-tour']))
  const app = await m33ShellApp('/', { schema: () => served.reply() })
  const first = app.$('ext-tour')
  served.schema = { ...served.schema, dashboard: { ...served.schema.dashboard, items: served.schema.dashboard.items.filter((item) => item.id !== 'sales') } }
  served.etag = '"v2"'
  await m33Reload(app, 'record:orders:9')
  const second = app.$('ext-tour')
  assert.equal(m33Made(app, 'ext-tour').length, 2, 'one remount')
  assert.ok(second !== first)
  // The revocation that asked for the reload is its own; the dropped item's isn't sent.
  assert.deepEqual(first.events.map((event) => event.detail.identities), [['record:orders:9']])
  assert.equal(second.events.length, 0)
  assert.ok(app.dom.window.__backroomCache.isRevoked('item:sales'), 'the item was revoked')
})

test('a theme change updates context by a property set, with no remount', async () => {
  const app = await m33ShellApp('/')
  const el = app.$('ext-tour')
  const theme = el.values.context.theme
  el.sets.length = 0
  await app.click(app.$('button[aria-label="Toggle theme"]'))
  await m32Until(() => el.values.context.theme !== theme)
  assert.notEqual(el.values.context.theme, theme)
  assert.deepEqual(el.sets, ['context'])
  assert.equal(m33Made(app, 'ext-tour').length, 1)
})

test('route reads the committed path through route(): every view, not_found, and a page with its query', async () => {
  const view = (path, view, { resource = null, recordId = null, pageId = null, query = '' } = {}) => ({ path, query, view, resource, recordId, pageId })
  // No tokens page for this actor: `/tokens` is not found.
  const tokenless = m33Manifest()
  tokenless.actor = { ...tokenless.actor, is_admin: false, can_manage_tokens: false, personal_tokens: null }
  for (const [path, route, schema] of [
    ['/', view('/', 'dashboard')],
    ['/resources/orders', view('/resources/orders', 'list', { resource: 'orders' })],
    ['/resources/orders/records/1', view('/resources/orders/records/1', 'record', { resource: 'orders', recordId: '1' })],
    ['/resources/nope', view('/resources/nope', 'not_found')],
    ['/resources/orders/new', view('/resources/orders/new', 'create', { resource: 'orders' })],
    ['/resources/orders/records/1/edit', view('/resources/orders/records/1/edit', 'edit', { resource: 'orders', recordId: '1' })],
    ['/pages/sales?tab=t', view('/pages/sales', 'page', { pageId: 'sales', query: '?tab=t' })],
    ['/pages/nope', view('/pages/nope', 'not_found')],
    ['/approvals', view('/approvals', 'approvals')],
    ['/approvals/9', view('/approvals/9', 'approvals')],
    ['/runs', view('/runs', 'runs')],
    ['/audit', view('/audit', 'audit')],
    ['/tokens', view('/tokens', 'tokens')],
    ['/tokens', view('/tokens', 'not_found'), m33WithShell(tokenless, ['ext-tour'])],
  ]) {
    const app = await m33ShellApp(path, { schema })
    assert.ok(app.$('ext-tour'), `${path}: ${app.$('#root').textContent.slice(0, 200)}`)
    assert.deepEqual(app.$('ext-tour').atConnect.route, route, path)
  }
})

test('a never-defined tag renders nothing and warns once; a throwing constructor is broken for the document', async () => {
  const warnings = await m32Console('warn', async () => {
    const app = await m33ShellApp('/', { defined: [], before: (window) => { window.__backroomUndefinedWarnMs = 100 } })
    assert.equal(app.$('[data-backroom-shell]').children.length, 0)
    await sleep(250)
    assert.ok(app.$('main'), 'the shell unaffected')
  })
  assert.equal(warnings.filter((args) => String(args[0]).includes('ext-tour')).length, 1)

  const served = m33Served(m33WithShell(m33Manifest(), ['ext-tour']))
  const errors = await m32Console('error', async () => {
    const app = await m33ShellApp('/', { schema: () => served.reply(), hooks: { construct() { throw new Error('boom') } } })
    await sleep(50)
    assert.ok(app.$('ext-tour') === null)
    served.schema = { ...served.schema, actor: { ...served.schema.actor, roles: ['ops'] } }
    served.etag = '"v2"'
    await m33Reload(app)
    assert.ok(app.$('ext-tour') === null, 'still nothing after the remount')
    assert.ok(app.$('main'))
  })
  assert.equal(errors.filter((args) => String(args.join(' ')).includes('ext-tour')).length, 1, 'logged once')
})

test('runAction from the first connectedCallback opens against the manifest; the first host has landmark', async () => {
  const app = await m33ShellApp('/', {
    hooks: { connect(el) { el.early ??= m32Watch(el.host.runAction({ resource: 'orders', action: 'publish', ids: [1] })) } },
  })
  const el = app.$('ext-tour')
  await m32Until(() => m32Dialog(app))
  assert.match(m32Dialog(app).textContent, /Publish/)
  assert.equal(el.early.state, 'pending')
  await app.click(m32DialogButton(app, 'Cancel'))
  await m32Until(() => el.early.state !== 'pending')
  assert.ok(el.early.value === null)
  assert.ok('landmark' in el.values.host, 'the first host has landmark')
  assert.ok(el.values.host.landmark('create') === null && el.values.host.landmark('nav:dashboard'))
  assert.throws(() => app.dom.window.__backroomExtensions.extendHost('landmark', () => 1), /added twice|after the first host/)
})

test('a live page element leaves the header actions and filters, and no body landmarks', async () => {
  const schema = m32PageSchema({ tabs: undefined, filters: [{ name: 'region', label: 'Region', kind: 'select', multiple: false, options: [{ value: 'eu', label: 'EU' }], default: null }] })
  const app = await mount('/pages/ops', schema, m32PageApi(), { bootstrap: m32Boot(['ext-page']), before: (window) => { m33Visible(window); m32Define(window, 'ext-page', M32_PAGE_PROPS) } })
  await m32Until(() => app.$('ext-page'))
  await m32Until(() => m33All(app, 'action:articles:import_feed').length)
  assert.ok(m33One(app, 'action:articles:import_feed'), 'the header action')
  assert.ok(m33One(app, 'filters'))
  assert.equal(app.$$('[data-backroom-scope^="section:"]').length, 0)
  const keys = m33Marks(app).targets.map(({ key }) => key)
  assert.ok(!keys.some((key) => key.startsWith('field:') || key.startsWith('widget:') || key.startsWith('action:page.')), keys.join(' '))
})

test('runAction from a click makes the element inert until the dialog closes, then focus returns inside its shadow root', async () => {
  const app = await m33ShellApp('/', {
    hooks: {
      connect(el) {
        if (el.shadowRoot) return
        const root = el.attachShadow({ mode: 'open' })
        root.innerHTML = '<button>Run</button>'
        root.querySelector('button').addEventListener('click', () => { el.run = m32Watch(el.host.runAction({ resource: 'orders', action: 'publish', ids: [1] })) })
      },
    },
  })
  const el = app.$('ext-tour')
  const button = el.shadowRoot.querySelector('button')
  button.focus()
  button.click()
  await m32Until(() => m32Dialog(app))
  assert.ok(el.closest('[inert]') || app.$('#root').inert, 'inert while open')
  await app.click(m32DialogButton(app, 'Cancel'))
  await m32Until(() => el.run.state !== 'pending')
  await sleep(50)
  assert.ok(el.run.value === null)
  assert.ok(el.closest('[inert]') === null, 'live again')
  assert.ok(app.$('#root').inert === false, '#root is live again')
  assert.ok(el.shadowRoot.activeElement === button, 'focus is back on the clicked control')
})

test('an unavailable, failed or loading section\'s sizer form writes no landmarks', async () => {
  for (const [what, section] of [
    ['404', () => ({ status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } })],
    ['500', () => ({ status: 500, body: { error: { code: 'internal', message: 'Down.' } } })],
  ]) {
    const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ section }), { before: m33Visible })
    await m32Until(() => app.$('[data-section=settings] [data-sizer] [data-field=note]'))
    assert.ok(app.$('[data-section=settings] [data-sizer] [data-field=note]'), `${what}: the sizer form is there`)
    assert.equal(m33All(app, 'field:note').length, 0, `${what}: no field landmark in the document`)
    assert.ok(m33Marks(app).landmark('field:note', 'section:settings') === null, what)
    assert.ok(m33Marks(app).landmark('field:note') === null, what)
  }
  const loading = await mount('/pages/ops', m17PageSchema([m17Section()]), (method, path) => ({ ...m17PageApi()(method, path), delay: 600 }), { settle: 0, before: m33Visible })
  await m32Until(() => loading.$('[data-section=settings] [data-sizer] [data-field=note]'))
  assert.ok(loading.$('[data-section=settings] [data-sizer] [data-field=note]'), 'loading: the sizer form is there')
  assert.equal(m33All(loading, 'field:note').length, 0, 'loading: no field landmark')
  // The loaded form is the landmark (and its reply lands before the test returns).
  await m32Until(() => m33All(loading, 'field:note').length, 2000)
  assert.ok(m33Marks(loading).landmark('field:note', 'section:settings') === m33One(loading, 'field:note'))
})

test('a revision that adds a shell element mounts it, from none to one and one to two', async () => {
  const served = m33Served(m33WithShell(m33Manifest(), []))
  const app = await m33ShellApp('/', { tags: ['ext-tour', 'ext-inbox'], schema: () => served.reply(), wait: false })
  await sleep(50)
  assert.ok(app.$('[data-backroom-shell]') === null, 'none: no wrapper')
  served.schema = m33WithShell(served.schema, ['ext-tour'])
  served.etag = '"v2"'
  await m33Reload(app)
  await m32Until(() => app.$('ext-tour'))
  assert.ok(app.$('[data-backroom-shell]').contains(app.$('ext-tour')), 'one')
  assert.equal(m33Made(app, 'ext-tour').length, 1)
  assert.ok(app.$('ext-inbox') === null)
  served.schema = m33WithShell(served.schema, ['ext-tour', 'ext-inbox'])
  served.etag = '"v3"'
  await m33Reload(app)
  await m32Until(() => app.$('ext-inbox'))
  assert.deepEqual([...app.$('[data-backroom-shell]').querySelectorAll('[data-backroom-element]')].map((el) => el.localName), ['ext-tour', 'ext-inbox'], 'two, in order')
  assert.equal(m33Made(app, 'ext-tour').length, 2, 'the revision remounts the first')
  assert.equal(m33Made(app, 'ext-inbox').length, 1)
  assert.equal(app.$('ext-inbox').atConnect.route.view, 'dashboard', 'the new one gets its props at connect')
})

test('the SPA mounts at most four shell elements; a fifth in the manifest isn\'t mounted', async () => {
  const tags = ['ext-a', 'ext-b', 'ext-c', 'ext-d', 'ext-e']
  const app = await m33ShellApp('/', { tags })
  await m32Until(() => app.$('ext-d'))
  await sleep(50)
  assert.deepEqual([...app.$('[data-backroom-shell]').querySelectorAll('[data-backroom-element]')].map((el) => el.localName), tags.slice(0, 4))
  assert.ok(app.$('ext-e') === null)
  assert.equal(m33Made(app, 'ext-e').length, 0)
})

test('unmounting between an identity reset and its timer clears the timer', async () => {
  const app = await m33ShellApp('/')
  const started = []
  const cleared = new Set()
  const { setTimeout: set, clearTimeout: clear } = globalThis
  // The bundle's timers are this process's (only the window's globals are copied).
  globalThis.setTimeout = (fn, ms, ...rest) => {
    const timer = set(fn, ms, ...rest)
    if (ms === undefined) started.push(timer)
    return timer
  }
  try {
    app.dom.window.__backroomCache.setRevision('"elsewhere"')
  } finally {
    globalThis.setTimeout = set
  }
  assert.ok(started.length > 0, 'the reset started a timer')
  globalThis.clearTimeout = (timer) => {
    cleared.add(timer)
    return clear(timer)
  }
  try {
    app.dom.window.__backroomUnmount()
  } finally {
    globalThis.clearTimeout = clear
  }
  assert.ok(app.$('ext-tour') === null, 'unmounted')
  assert.ok(started.some((timer) => cleared.has(timer)), 'the reset\'s timer is cleared')
})

test('backroom-revoked goes to the element itself, and each element gets its own list', async () => {
  const app = await m33ShellApp('/', {
    tags: ['ext-tour', 'ext-inbox'],
    hooks: {
      connect(el) {
        // An element that puts a node before itself in its seam's container.
        if (el.localName === 'ext-tour' && !el.previousSibling) el.before(el.ownerDocument.createElement('span'))
      },
    },
  })
  const tour = app.$('ext-tour')
  const inbox = app.$('ext-inbox')
  assert.ok(tour.previousElementSibling?.localName === 'span', 'a sibling before the element')
  // The first listener empties its list; the second still gets every identity.
  tour.addEventListener('backroom-revoked', (event) => { event.detail.identities.length = 0 })
  app.dom.window.__backroomCache.revoke('record:orders:1', { revalidate: false })
  app.dom.window.__backroomCache.revoke('record:orders:2', { revalidate: false })
  await sleep(20)
  assert.equal(tour.events.length, 1, 'the element got it, not the sibling')
  assert.deepEqual(inbox.events.map((event) => event.detail.identities), [['record:orders:1', 'record:orders:2']])
})

test('when the clicked control is gone as the dialog closes, focus returns to the element', async () => {
  const app = await m33ShellApp('/', {
    hooks: {
      connect(el) {
        if (el.shadowRoot) return
        el.tabIndex = -1
        const root = el.attachShadow({ mode: 'open' })
        el.draw = () => {
          root.innerHTML = '<button>Run</button>'
          root.querySelector('button').addEventListener('click', () => { el.run = m32Watch(el.host.runAction({ resource: 'orders', action: 'publish', ids: [1] })) })
        }
        el.draw()
      },
    },
  })
  const el = app.$('ext-tour')
  const button = el.shadowRoot.querySelector('button')
  button.focus()
  button.click()
  await m32Until(() => m32Dialog(app))
  // The element redraws its shadow root while the dialog is open: the clicked control is gone.
  el.draw()
  assert.ok(!button.isConnected)
  await app.click(m32DialogButton(app, 'Cancel'))
  await m32Until(() => el.run.state !== 'pending')
  await sleep(50)
  assert.ok(app.dom.window.document.activeElement === el, 'focus is on the element\'s host')
})

test('the guide\'s GuideTour sample works when route is set before host, and stops watching when removed', async () => {
  const guide = readFileSync(testUrl('../../crates/backroom/docs/extensions.md'), 'utf8')
  const sample = /```js\n(class GuideTour extends HTMLElement \{[\s\S]*?\n\})\n```/.exec(guide)?.[1]
  assert.ok(sample, 'the sample is in the guide')
  const dom = new JSDOM('<!doctype html><html><body><main></main></body></html>', { url: 'http://localhost/admin/' })
  adoptWindow(dom.window)
  const { window } = dom
  const GuideTour = new window.Function('HTMLElement', 'MutationObserver', 'document', 'setTimeout', `${sample}\nreturn GuideTour`)(window.HTMLElement, window.MutationObserver, window.document, setTimeout)
  const pointed = []
  GuideTour.prototype.point = (element) => pointed.push(element)
  window.customElements.define('guide-sample', GuideTour)
  const create = window.document.createElement('button')
  const lookups = []
  const el = window.document.createElement('guide-sample')
  // backroom's order: every property before the element connects; route here comes before host.
  el.route = { path: '/resources/orders', view: 'list', resource: 'orders' }
  el.host = { landmark: (key) => (lookups.push(key), key === 'create' ? (create.isConnected ? create : null) : null) }
  assert.equal(pointed.length, 0, 'nothing before it connects')
  window.document.body.append(el)
  assert.deepEqual(lookups, ['nav:resource:orders', 'create'], 'looked up once connected')
  // The landmark arrives later: the observer points at it.
  window.document.querySelector('main').append(create)
  await sleep(20)
  assert.ok(pointed.length === 1 && pointed[0] === create)
  // Removed while it waits: the observer stops.
  create.remove()
  el.route = { path: '/resources/orders', view: 'list', resource: 'orders' }
  await sleep(0)
  const before = lookups.length
  el.remove()
  window.document.querySelector('main').append(window.document.createElement('p'))
  await sleep(20)
  assert.equal(lookups.length, before, 'no lookups after disconnect')
  // In the other order (host first), nothing is looked up before it connects either.
  const second = window.document.createElement('guide-sample')
  second.host = el.host
  second.route = { path: '/resources/orders', view: 'list', resource: 'orders' }
  assert.equal(lookups.length, before, 'not before it connects')
})

test('the demo guide\'s tour steps through landmarks and ignores keys while inert; its inbox lists revocations', async () => {
  const { window, fakeHost } = await demoWindow()
  const dom = { window }
  const document = window.document
  window.sessionStorage.clear()
  const root = document.createElement('div')
  root.id = 'root'
  root.innerHTML = '<div id="shell"></div>'
  document.body.append(root)
  const targets = { 'nav:dashboard': document.createElement('a'), 'widget:order-status-strip': document.createElement('div'), 'nav:group:orders': document.createElement('button') }
  for (const element of Object.values(targets)) document.body.append(element)
  const hostOptions = { nonce: 'n0nce', stylesheets: ['/vendor/backroom/guide/main/guide/guide.css?id=h1'], landmark: (key) => targets[key] ?? null }
  const host = fakeHost(hostOptions)
  const peeks = host.modals
  const props = (el, extra = {}) => Object.assign(el, {
    host,
    route: { path: '/', query: '', view: 'dashboard', resource: null, recordId: null, pageId: null },
    actor: { id: 'user:1', name: 'Ada', kind: 'human', roles: ['admin'], impersonating: false },
    context: { panel: 'main', navStyle: 'sidebar', locale: 'en', theme: 'light' },
    ...extra,
  })
  const saved = (key = 'guide-tour:main:user:1') => dom.window.sessionStorage.getItem(key)
  const tour = props(document.createElement('guide-tour'))
  document.getElementById('shell').append(tour)
  await sleep(20)
  // Its stylesheets, under the page's nonce.
  const link = tour.shadowRoot.querySelector('link[rel=stylesheet]')
  assert.equal(link?.getAttribute('href'), host.stylesheets[0])
  assert.equal(link?.getAttribute('nonce'), 'n0nce')
  assert.match(readFileSync(testUrl('../../examples/demo-app/extensions/guide/guide.css'), 'utf8'), /:host \{\n {2}display: block;/, ':host is a block')
  const bubble = tour.shadowRoot.querySelector('.bubble')
  assert.ok(bubble.hidden && !bubble.hasAttribute('popover'), 'a hidden fixed box, not a popover')
  tour.shadowRoot.querySelector('.launcher').click()
  await sleep(20)
  // Per panel and person, in this tab.
  assert.equal(saved(), '0')
  assert.ok(dom.window.localStorage.length === 0, 'nothing in localStorage')
  assert.equal(bubble.hidden, false, 'shown')
  assert.match(bubble.textContent, /dashboard/i)
  assert.equal(tour.shadowRoot.querySelector('.ring').hidden, false, 'pointing at nav:dashboard')
  const key = (name, init = {}, at = document) => at.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: name, bubbles: true, composed: true, cancelable: true, ...init }))
  // Inert with the page (a backroom dialog is open): its shortcut does nothing.
  document.getElementById('root').setAttribute('inert', '')
  key('ArrowRight')
  assert.equal(saved(), '0', 'ignored while inert')
  document.getElementById('root').removeAttribute('inert')
  // Typing in a field, or a key something else handled, isn't a shortcut.
  for (const html of ['<input>', '<textarea></textarea>', '<select></select>', '<div contenteditable="true"></div>']) {
    const holder = document.createElement('div')
    holder.innerHTML = html
    document.body.append(holder)
    key('ArrowRight', {}, holder.firstElementChild)
    assert.equal(saved(), '0', `ignored in ${html}`)
    holder.remove()
  }
  const handled = new dom.window.KeyboardEvent('keydown', { key: 'Escape', cancelable: true })
  handled.preventDefault()
  document.dispatchEvent(handled)
  assert.equal(saved(), '0', 'ignored when handled')
  // Not listening while disconnected; listening again once reconnected.
  tour.remove()
  key('ArrowRight')
  assert.equal(saved(), '0', 'not while disconnected')
  document.getElementById('shell').append(tour)
  await sleep(20)
  key('ArrowRight')
  await sleep(20)
  assert.equal(saved(), '1')
  assert.match(bubble.textContent, /status/i, 'the widget step')
  // Another person in this tab starts with no tour open.
  const other = props(document.createElement('guide-tour'), { actor: { id: 'user:2', name: 'Bo', kind: 'human', roles: [], impersonating: false } })
  document.getElementById('shell').append(other)
  await sleep(20)
  assert.ok(other.shadowRoot.querySelector('.bubble').hidden, 'user:2 has no tour open')
  assert.equal(other.shadowRoot.querySelector('.launcher').hidden, false)
  other.remove()
  // An Escape that closes one of backroom's menus is the menu's.
  const menu = document.createElement('div')
  menu.setAttribute('role', 'menu')
  document.body.append(menu)
  key('Escape')
  assert.equal(saved(), '1', 'the tour stays open while a menu is')
  menu.remove()
  key('Escape')
  assert.ok(saved() === null)
  assert.equal(tour.shadowRoot.querySelector('.launcher').hidden, false)
  assert.ok(bubble.hidden, 'the bubble hides')
  tour.remove()

  // The top bar's steps (the portal).
  const portal = props(document.createElement('guide-tour'), { context: { panel: 'portal', navStyle: 'top_bar', locale: 'en', theme: 'light' } })
  document.getElementById('shell').append(portal)
  await sleep(20)
  portal.shadowRoot.querySelector('.launcher').click()
  await sleep(20)
  assert.match(portal.shadowRoot.querySelector('.bubble').textContent, /overview/i)
  key('ArrowRight')
  await sleep(20)
  assert.equal(saved('guide-tour:portal:user:1'), '1')
  assert.match(portal.shadowRoot.querySelector('.bubble').textContent, /orders and refund requests/, 'the group step')
  key('Escape')
  portal.remove()

  const inbox = props(document.createElement('guide-inbox'))
  document.getElementById('shell').append(inbox)
  await sleep(20)
  assert.equal(inbox.shadowRoot.querySelector('.inbox').hidden, true, 'empty: nothing shown')
  inbox.dispatchEvent(new dom.window.CustomEvent('backroom-revoked', { detail: { identities: ['record:orders:42', 'metric:x:y'] } }))
  await sleep(20)
  const items = [...inbox.shadowRoot.querySelectorAll('li')].map((item) => item.textContent)
  assert.equal(items.length, 2)
  assert.match(items[0], /orders 42 was removed/)
  assert.match(items[1], /Something you were looking at is gone/, 'an opaque prefix')
  inbox.shadowRoot.querySelector('button.link').click()
  assert.deepEqual(peeks, [{ mode: 'peek', resource: 'orders', id: '42' }])
  inbox.remove()

  // With backroom's header slot, the launcher is a header control: never floating over the page.
  const slot = document.createElement('span')
  document.body.append(slot)
  const docked = props(document.createElement('guide-tour'), { host: fakeHost({ ...hostOptions, headerSlot: () => slot }) })
  document.getElementById('shell').append(docked)
  await sleep(20)
  assert.ok(docked.shadowRoot.querySelector('.launcher') === null, 'not in its own fixed layer')
  const launcher = slot.firstElementChild?.shadowRoot?.querySelector('.launcher')
  assert.ok(launcher?.classList.contains('docked'), 'in the header slot')
  assert.equal(slot.firstElementChild.shadowRoot.querySelector('link[rel=stylesheet]').getAttribute('nonce'), 'n0nce', 'styled under the nonce')
  assert.equal(launcher.textContent, 'Take the tour', 'named by its label')
  launcher.click()
  await sleep(20)
  assert.equal(docked.shadowRoot.querySelector('.bubble').hidden, false, 'it starts the tour')
  assert.equal(launcher.hidden, false, 'and keeps its place in the header')
  key('Escape')
  // The header re-renders without it (a new layout): the next update docks it again.
  slot.replaceChildren()
  docked.route = { ...docked.route, path: '/resources/orders', view: 'list', resource: 'orders' }
  await sleep(20)
  assert.ok(slot.firstElementChild?.shadowRoot?.querySelector('.launcher'), 'docked again')
  docked.remove()
  assert.equal(slot.childElementCount, 0, 'unmounting takes it out of the header')
  const guide = readFileSync(testUrl('../../examples/demo-app/extensions/guide/guide.css'), 'utf8')
  assert.match(/\.launcher\.docked \{[^}]*\}/.exec(guide)[0], /position: static;/, 'docked, it is laid out with the header')
  root.remove()
  slot.remove()
  for (const element of Object.values(targets)) element.remove()
})

test('the guide\'s docked launcher adopts the host\'s sheets when the window can, with no link', async () => {
  const { window, fakeHost, mount } = await demoWindow()
  // jsdom has no constructable sheets: stand them in for this test only.
  const Sheet = window.CSSStyleSheet
  const had = Object.getOwnPropertyDescriptor(window.ShadowRoot.prototype, 'adoptedStyleSheets')
  window.CSSStyleSheet = class {
    replaceSync(css) {
      this.css = css
    }
  }
  const adopted = new WeakMap()
  Object.defineProperty(window.ShadowRoot.prototype, 'adoptedStyleSheets', { get() { return adopted.get(this) ?? [] }, set(sheets) { adopted.set(this, sheets) }, configurable: true })
  try {
    const slot = window.document.createElement('span')
    window.document.body.append(slot)
    const guide = { css: 'guide.css' }
    const host = fakeHost({ nonce: 'n0nce', stylesheets: ['/guide.css'], adoptedStyleSheets: [guide], headerSlot: () => slot })
    const tour = await mount('guide-tour', { seam: 'shell', host, props: DEMO_PROPS.shell, context: { navStyle: 'sidebar' } })
    const launcher = slot.firstElementChild
    assert.equal(launcher?.localName, 'guide-launcher')
    assert.deepEqual(launcher.shadowRoot.adoptedStyleSheets.map((sheet) => sheet.css), [':host{display:block}', ':host { display: flex; }', 'guide.css'])
    assert.ok(launcher.shadowRoot.querySelector('link, style') === null, 'nothing linked')
    assert.ok(launcher.shadowRoot.querySelector('.launcher.docked') !== null)
    tour.unmount()
    assert.equal(slot.childElementCount, 0, 'unmounting takes it out of the header')
    slot.remove()
  } finally {
    window.CSSStyleSheet = Sheet
    if (had) Object.defineProperty(window.ShadowRoot.prototype, 'adoptedStyleSheets', had)
    else delete window.ShadowRoot.prototype.adoptedStyleSheets
  }
})

test('craft: the pager window is always seven slots once the pages outnumber them', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { pageList } = app.dom.window.__backroomPresentation
  for (let page = 1; page <= 20; page++) {
    const slots = pageList(page, 20)
    assert.equal(slots.length, 7, `page ${page}: ${slots.join(' ')}`)
    assert.ok(slots.includes(page), 'the current page is always a slot')
    assert.equal(slots[0], 1)
    assert.equal(slots[6], 20)
  }
  assert.deepEqual([...pageList(3, 5)], [1, 2, 3, 4, 5], 'few pages: every page, no gaps')
  assert.deepEqual([...pageList(1, 1)], [1])
})
